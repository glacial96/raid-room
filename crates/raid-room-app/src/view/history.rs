//! 元に戻す / やり直し。履歴はプランごとに持ち、アプリを閉じるまで残す（docs/product/ui-design.md）。
//!
//! 操作の前と後のプランを覚え、戻すときはそのまま置き換える。同期でほかの人の変更が入ったら、覚えているすべての操作を、
//! 同期のあとのプランから当て直す（[`raid_room_sheets::apply_step`]）。置き換えても、ほかの人の変更は消えない。

use std::collections::HashMap;
use std::rc::Rc;

use raid_room_core::{Person, Plan, SkillLibrary};
use raid_room_sheets::{Theirs, apply_step};

/// 戻せなかったところがあるときの知らせ（日程と同じ文）
pub(super) const KEPT: &str = "ほかの人が変えたところは、そのままにしました";

/// これより古い変更は忘れる
const LIMIT: usize = 200;

/// 1つの操作の、前と後
struct Step {
    before: Rc<Plan>,
    after: Rc<Plan>,
    /// ほかの人が変えたので、この操作から外したところがある
    blocked: bool,
}

/// 戻した・やり直した結果
pub(super) struct Moved {
    pub(super) plan: Plan,
    /// ほかの人が変えていて、戻せなかったところがある
    pub(super) blocked: bool,
}

pub(super) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// 最後に確定したプラン（次の変更で undo に積む）
    committed: Rc<Plan>,
    /// 開いていないプランの履歴（プランの ID ごと）
    others: HashMap<String, Left>,
}

/// 離れたプランの履歴
struct Left {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// 離れたときのプラン（保存した形）。開き直したときに同じでなければ（ほかのウィンドウで直されたなど）履歴は使わない
    plan: String,
}

impl History {
    pub(super) fn new(plan: &Plan) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), committed: Rc::new(plan.clone()), others: HashMap::new() }
    }

    /// 変わったプランを確定する。変わっていなければ何も積まない
    pub(super) fn record(&mut self, plan: &Plan) {
        let after = Rc::new(plan.clone());
        let before = std::mem::replace(&mut self.committed, after.clone());
        if before.to_json() == plan.to_json() {
            return;
        }
        self.undo.push(Step { before, after, blocked: false });
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// 1つ前の操作を戻す。`now` は今のプラン
    pub(super) fn undo(&mut self, now: &Plan) -> Option<Moved> {
        let mut step = self.undo.pop()?;
        let moved = self.go(&mut step.after, &step.before, step.blocked, now);
        self.redo.push(step);
        Some(moved)
    }

    pub(super) fn redo(&mut self, now: &Plan) -> Option<Moved> {
        let mut step = self.redo.pop()?;
        let moved = self.go(&mut step.before, &step.after, step.blocked, now);
        self.undo.push(step);
        Some(moved)
    }

    /// 操作の片側（`from`）からもう片側（`to`）へ移る。`from` には、戻ってくるときのために今のプランを覚える
    fn go(&mut self, from: &mut Rc<Plan>, to: &Rc<Plan>, blocked: bool, now: &Plan) -> Moved {
        *from = Rc::new(now.clone());
        // ID の番号は戻さない。戻すと、次に足した攻撃が、消えた攻撃と同じ ID になり、そこに書かれたメモが付く
        let plan = Plan { next_id: to.next_id.max(now.next_id), ..Plan::clone(to) };
        self.committed = Rc::new(plan.clone());
        Moved { plan, blocked }
    }

    /// 同期でほかの人の変更が入って `now` になった。操作としては積まず、覚えている操作を `now` から順に当て直す。
    /// `people` は部屋の人
    pub(super) fn synced(&mut self, skills: &SkillLibrary, people: &[Person], now: &Plan) {
        let now = Rc::new(now.clone());
        self.give_ids(people, &now);
        let before = std::mem::replace(&mut self.committed, now.clone());
        let theirs = Theirs::new(&before, &now);
        // 新しい操作から順に。`near` は今に近い側、`far` は遠い側
        let shift = |steps: &mut Vec<Step>, sides: fn(&mut Step) -> (&mut Rc<Plan>, &mut Rc<Plan>)| {
            let mut at = now.clone();
            for step in steps.iter_mut().rev() {
                let (near, far) = sides(step);
                // 当て直せなければ、何も変えない操作にする
                let (plan, lost) = apply_step(skills, near, far, &at, &theirs).unwrap_or_else(|_| (Plan::clone(&at), true));
                *near = std::mem::replace(&mut at, Rc::new(plan));
                *far = at.clone();
                step.blocked |= lost;
            }
            // 同期で同じになり、押しても何も起きなくなった操作は外す
            steps.retain(|s| s.blocked || !same(&s.before, &s.after));
        };
        shift(&mut self.undo, |s| (&mut s.after, &mut s.before));
        shift(&mut self.redo, |s| (&mut s.before, &mut s.after));
    }

    /// `now` で初めて人の ID が付いた枠を、覚えている操作でも同じ人にする
    pub(super) fn give_ids(&mut self, people: &[Person], now: &Plan) {
        let steps = self.undo.iter_mut().chain(&mut self.redo).flat_map(|s| [&mut s.before, &mut s.after]);
        for plan in steps.chain([&mut self.committed]).filter(|p| p.members.iter().any(|m| m.person.is_empty())) {
            Rc::make_mut(plan).give_ids(now, people);
        }
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 別のプランを開く。前のプランの履歴は取っておき、開くプランの履歴があれば続きから使う
    pub(super) fn switch(&mut self, from: (&str, &Plan), to: (&str, &Plan)) {
        let left = Left { undo: std::mem::take(&mut self.undo), redo: std::mem::take(&mut self.redo), plan: saved_form(from.1) };
        self.others.insert(from.0.to_string(), left);
        if let Some(l) = self.others.remove(to.0)
            && l.plan == saved_form(to.1)
        {
            (self.undo, self.redo) = (l.undo, l.redo);
        }
        self.committed = Rc::new(to.1.clone());
    }

    /// 消したプランの履歴を捨てる
    pub(super) fn forget(&mut self, id: &str) {
        self.others.remove(id);
    }
}

/// 中身が同じか（並びと、ID の採番の進み具合は見ない）
fn same(a: &Plan, b: &Plan) -> bool {
    let form = |p: &Plan| saved_form(&Plan { next_id: 0, ..p.clone() });
    form(a) == form(b)
}

/// 保存して読み直したときと同じ形（読むときに時刻順に並ぶ）
fn saved_form(plan: &Plan) -> String {
    let mut plan = plan.clone();
    plan.sort();
    plan.to_json()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skills() -> SkillLibrary {
        SkillLibrary::bundled()
    }

    fn titled(t: &str) -> Plan {
        Plan { title: t.into(), ..Default::default() }
    }

    #[test]
    fn undo_and_redo_follow_the_changes() {
        let mut h = History::new(&titled("a"));
        h.record(&titled("a"));
        assert!(!h.can_undo(), "変わっていなければ積まない");
        h.record(&titled("b"));
        assert_eq!(h.undo(&titled("b")).unwrap().plan.title, "a");
        assert_eq!(h.redo(&titled("a")).unwrap().plan.title, "b");
        h.undo(&titled("b"));
        h.record(&titled("c"));
        assert!(!h.can_redo(), "新しく変えたら、やり直しは消える");
    }

    /// 戻したあとに足したものは、消えたものと違う ID になる。戻しただけでは、操作は積まれない
    #[test]
    fn ids_are_not_used_again_after_an_undo() {
        let mut h = History::new(&titled("a"));
        let mut now = titled("a");
        let gone = now.add_event("消える攻撃", 10.0, raid_room_core::DamageType::Magic);
        h.record(&now);
        now = h.undo(&now).unwrap().plan;
        h.record(&now);
        assert!(!h.can_undo() && h.can_redo());
        assert_ne!(now.add_event("次の攻撃", 10.0, raid_room_core::DamageType::Magic), gone);
    }

    /// 同期でほかの人の変更が入ったら、自分の操作で変えたところだけを戻す
    #[test]
    fn only_my_own_change_is_undone_after_a_sync() {
        let mut h = History::new(&titled("a"));
        h.record(&titled("b"));
        h.record(&titled("c"));
        let mut now = titled("c");
        now.phases.push(raid_room_core::Phase { id: "p".into(), name: "ほかの人".into(), start: 0.0, logged: None });
        h.synced(&skills(), &[], &now);
        assert!(!h.can_redo());
        for want in ["b", "a"] {
            let m = h.undo(&now).unwrap();
            now = m.plan;
            assert!(!m.blocked && now.title == want && now.phases.len() == 1);
        }
        now = h.redo(&now).unwrap().plan;
        assert!(now.title == "b" && now.phases.len() == 1);
    }

    /// 自分の直したものを、そのあとほかの人が直していたら、そのままにして伝える。自分の前の値と同じでも、ほかの人の書いた値
    #[test]
    fn what_others_changed_after_me_is_not_undone() {
        for theirs in ["ほかの人", "b", "a"] {
            let mut h = History::new(&titled("a"));
            h.record(&titled("b"));
            h.record(&titled("c"));
            let now = titled(theirs);
            h.synced(&skills(), &[], &now);
            for _ in 0..2 {
                let m = h.undo(&now).unwrap();
                assert!(m.blocked && m.plan.title == theirs);
            }
            assert!(!h.can_undo());
        }
    }

    /// 1つの操作の一部だけをほかの人が直していたら、残りだけが戻る。戻してやり直しても、ほかの人の直しは残る
    #[test]
    fn undo_and_redo_come_back_to_the_same_plan() {
        let of = |title: &str, phase: &str| {
            let phases = vec![raid_room_core::Phase { id: "p".into(), name: phase.into(), start: 0.0, logged: None }];
            Plan { phases, ..titled(title) }
        };
        let mut h = History::new(&of("a", "x"));
        h.record(&of("b", "y"));
        let now = of("a", "y");
        h.synced(&skills(), &[], &now);
        let m = h.undo(&now).unwrap();
        assert!(m.blocked && m.plan.title == "a" && m.plan.phases[0].name == "x");
        let m = h.redo(&m.plan).unwrap();
        assert!(same(&m.plan, &now));
    }

    #[test]
    fn each_plan_keeps_its_own_history() {
        let (a, b, x) = (titled("a"), titled("b"), titled("x"));
        let mut h = History::new(&a);
        h.record(&b);
        h.switch(("1", &b), ("2", &x));
        assert!(!h.can_undo());
        h.switch(("2", &x), ("1", &b));
        assert_eq!(h.undo(&b).unwrap().plan.title, "a");
        // 離れているあいだにほかで直されたら、古い履歴で上書きしない
        h.switch(("1", &a), ("2", &x));
        h.switch(("2", &x), ("1", &titled("ほかで直した")));
        assert!(!h.can_undo() && !h.can_redo());
    }
}
