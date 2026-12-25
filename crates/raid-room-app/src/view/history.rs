//! 元に戻す / やり直し。履歴はプランごとに持ち、アプリを閉じるまで残す（docs/product/ui-design.md）。
//!
//! 操作の前と後のプランを覚え、戻すときはそのまま置き換える。同期でほかの人の変更が入ったら、覚えているすべての操作を、
//! 同期のあとのプランから当て直す（[`raid_room_sheets::apply_step`]）。置き換えても、ほかの人の変更は消えない。

use std::collections::HashMap;
use std::rc::Rc;

use raid_room_core::{Plan, SkillLibrary};
use raid_room_sheets::{Theirs, apply_step};
use raid_room_store::SyncedState;

/// 戻せなかったところがあるときの知らせ（日程と同じ文）
pub(super) const KEPT: &str = "ほかの人が変えたところは、そのままにしました";

/// これより古い変更は忘れる
const LIMIT: usize = 200;

/// シートのどのプランとつながっているか（付属情報の写し）
#[derive(Clone, Default)]
pub(super) struct Link {
    pub(super) sheet_plan: Option<String>,
    pub(super) synced: Option<SyncedState>,
}

/// プランと、そのときのつながりの番号。シートの別のプランを取り込むと、番号が変わる
struct At {
    plan: Rc<Plan>,
    link: u32,
}

/// 1つの操作の、前と後
struct Step {
    before: At,
    after: At,
    /// ほかの人が変えたので、この操作から外したところがある
    blocked: bool,
}

/// 戻した・やり直した結果
pub(super) struct Moved {
    pub(super) plan: Plan,
    /// つながりの境目を越えたときの、移った先のつながり
    pub(super) link: Option<Link>,
    /// ほかの人が変えていて、戻せなかったところがある
    pub(super) blocked: bool,
}

pub(super) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// 今のつながり
    links: Links,
    /// 最後に確定したプラン（次の変更で undo に積む）
    committed: Rc<Plan>,
    /// 開いていないプランの履歴（プランの ID ごと）
    others: HashMap<String, Left>,
}

/// 離れたプランの履歴
struct Left {
    undo: Vec<Step>,
    redo: Vec<Step>,
    links: Links,
    /// 離れたときのプラン（保存した形）。開き直したときに同じでなければ（ほかのウィンドウで直されたなど）履歴は使わない
    plan: String,
}

/// つながりの番号と、離れているつながりの中身
#[derive(Default)]
struct Links {
    now: u32,
    last: u32,
    away: HashMap<u32, Link>,
}

impl Links {
    /// 別の番号に移る。`link` は今のつながりの中身。移ったら、移った先のつながりを返す
    fn go(&mut self, to: u32, link: &Link) -> Option<Link> {
        (to != self.now).then(|| {
            self.away.insert(self.now, link.clone());
            self.now = to;
            self.away.remove(&to).unwrap_or_default()
        })
    }
}

impl History {
    pub(super) fn new(plan: &Plan) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), links: Links::default(), committed: Rc::new(plan.clone()), others: HashMap::new() }
    }

    /// 変わったプランを確定する。変わっていなければ何も積まない
    pub(super) fn record(&mut self, plan: &Plan) {
        self.push(plan, self.links.now);
    }

    /// `link` は、変わったあとのつながりの番号
    fn push(&mut self, plan: &Plan, link: u32) {
        let after = Rc::new(plan.clone());
        let before = std::mem::replace(&mut self.committed, after.clone());
        if before.to_json() == plan.to_json() {
            return;
        }
        self.undo.push(Step { before: At { plan: before, link: self.links.now }, after: At { plan: after, link }, blocked: false });
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// シートのプランを初めて取り込み、`plan` に置き換わった。前の内容は別のプランなので、つながりを分けて覚える。
    /// `before` は、取り込む前のつながり
    pub(super) fn join(&mut self, plan: &Plan, before: &Link) {
        self.links.last += 1;
        self.push(plan, self.links.last);
        self.links.go(self.links.last, before);
    }

    /// 今のつながりの番号（同期を待つあいだに変わったかを見分ける）
    pub(super) fn link(&self) -> u32 {
        self.links.now
    }

    /// 1つ前の操作を戻す。`now` は今のプラン、`link` は今のつながり
    pub(super) fn undo(&mut self, now: &Plan, link: &Link) -> Option<Moved> {
        let mut step = self.undo.pop()?;
        let moved = self.go(&mut step.after, &step.before, step.blocked, now, link);
        self.redo.push(step);
        Some(moved)
    }

    pub(super) fn redo(&mut self, now: &Plan, link: &Link) -> Option<Moved> {
        let mut step = self.redo.pop()?;
        let moved = self.go(&mut step.before, &step.after, step.blocked, now, link);
        self.undo.push(step);
        Some(moved)
    }

    /// 操作の片側（`from`）からもう片側（`to`）へ移る。`from` には、戻ってくるときのために今のプランを覚える
    fn go(&mut self, from: &mut At, to: &At, blocked: bool, now: &Plan, link: &Link) -> Moved {
        *from = At { plan: Rc::new(now.clone()), link: self.links.now };
        self.committed = to.plan.clone();
        let link = self.links.go(to.link, link);
        // つながりの向こうは別のプランなので、ほかの人の変更は関わらない
        Moved { plan: Plan::clone(&to.plan), blocked: blocked && link.is_none(), link }
    }

    /// 同期でほかの人の変更が入って `now` になった。操作としては積まず、覚えている操作を `now` から順に当て直す。
    /// 別のつながりのときの操作（シートにつなぐ前の、別のプラン）には触らない
    pub(super) fn synced(&mut self, skills: &SkillLibrary, now: &Plan) {
        let now = Rc::new(now.clone());
        let before = std::mem::replace(&mut self.committed, now.clone());
        let theirs = Theirs { before: &before, after: &now };
        let link = self.links.now;
        // 新しい操作から順に。`near` は今に近い側、`far` は遠い側
        let shift = |steps: &mut Vec<Step>, sides: fn(&mut Step) -> (&mut At, &mut At)| {
            let mut at = now.clone();
            for step in steps.iter_mut().rev() {
                let (near, far) = sides(step);
                if near.link != link || far.link != link {
                    break;
                }
                // 当て直せなければ、何も変えない操作にする
                let (plan, lost) = apply_step(skills, &near.plan, &far.plan, &at, theirs).unwrap_or_else(|_| (Plan::clone(&at), true));
                near.plan = std::mem::replace(&mut at, Rc::new(plan));
                far.plan = at.clone();
                step.blocked |= lost;
            }
            // 同期で同じになり、押しても何も起きなくなった操作は外す
            steps.retain(|s| s.blocked || s.before.link != s.after.link || !same(&s.before.plan, &s.after.plan));
        };
        shift(&mut self.undo, |s| (&mut s.after, &mut s.before));
        shift(&mut self.redo, |s| (&mut s.before, &mut s.after));
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 別のプランを開く。前のプランの履歴は取っておき、開くプランの履歴があれば続きから使う
    pub(super) fn switch(&mut self, from: (&str, &Plan), to: (&str, &Plan)) {
        let left = Left {
            undo: std::mem::take(&mut self.undo),
            redo: std::mem::take(&mut self.redo),
            links: std::mem::take(&mut self.links),
            plan: saved_form(from.1),
        };
        self.others.insert(from.0.to_string(), left);
        if let Some(l) = self.others.remove(to.0)
            && l.plan == saved_form(to.1)
        {
            (self.undo, self.redo, self.links) = (l.undo, l.redo, l.links);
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
        assert_eq!(h.undo(&titled("b"), &Link::default()).unwrap().plan.title, "a");
        assert_eq!(h.redo(&titled("a"), &Link::default()).unwrap().plan.title, "b");
        h.undo(&titled("b"), &Link::default());
        h.record(&titled("c"));
        assert!(!h.can_redo(), "新しく変えたら、やり直しは消える");
    }

    /// 同期でほかの人の変更が入ったら、自分の操作で変えたところだけを戻す
    #[test]
    fn only_my_own_change_is_undone_after_a_sync() {
        let mut h = History::new(&titled("a"));
        h.record(&titled("b"));
        h.record(&titled("c"));
        let mut now = titled("c");
        now.phases.push(raid_room_core::Phase { id: "p".into(), name: "ほかの人".into(), start: 0.0 });
        h.synced(&skills(), &now);
        assert!(!h.can_redo());
        for want in ["b", "a"] {
            let m = h.undo(&now, &Link::default()).unwrap();
            now = m.plan;
            assert!(!m.blocked && now.title == want && now.phases.len() == 1);
        }
        now = h.redo(&now, &Link::default()).unwrap().plan;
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
            h.synced(&skills(), &now);
            for _ in 0..2 {
                let m = h.undo(&now, &Link::default()).unwrap();
                assert!(m.blocked && m.plan.title == theirs);
            }
            assert!(!h.can_undo());
        }
    }

    /// 1つの操作の一部だけをほかの人が直していたら、残りだけが戻る。戻してやり直しても、ほかの人の直しは残る
    #[test]
    fn undo_and_redo_come_back_to_the_same_plan() {
        let of = |title: &str, phase: &str| {
            let phases = vec![raid_room_core::Phase { id: "p".into(), name: phase.into(), start: 0.0 }];
            Plan { phases, ..titled(title) }
        };
        let mut h = History::new(&of("a", "x"));
        h.record(&of("b", "y"));
        let now = of("a", "y");
        h.synced(&skills(), &now);
        let m = h.undo(&now, &Link::default()).unwrap();
        assert!(m.blocked && m.plan.title == "a" && m.plan.phases[0].name == "x");
        let m = h.redo(&m.plan, &Link::default()).unwrap();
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
        assert_eq!(h.undo(&b, &Link::default()).unwrap().plan.title, "a");
        // 離れているあいだにほかで直されたら、古い履歴で上書きしない
        h.switch(("1", &a), ("2", &x));
        h.switch(("2", &x), ("1", &titled("ほかで直した")));
        assert!(!h.can_undo() && !h.can_redo());
    }

    /// シートのプランを取り込む前まで戻すと、つながりも戻る。前の記録には、ほかの人の変更を足さない
    #[test]
    fn records_before_joining_a_sheet_stay_apart() {
        let sheet = |p: &str| Link { sheet_plan: Some(p.into()), synced: None };
        let mut h = History::new(&titled("a"));
        h.record(&titled("b"));
        h.join(&titled("シート"), &Link::default());
        h.record(&titled("直した"));
        let mut now = titled("直した");
        now.phases.push(raid_room_core::Phase { id: "p".into(), name: "ほかの人".into(), start: 0.0 });
        h.synced(&skills(), &now);
        let m = h.undo(&now, &sheet("x")).unwrap();
        assert!(m.plan.title == "シート" && m.plan.phases.len() == 1 && m.link.is_none());
        let m = h.undo(&m.plan, &sheet("x")).unwrap();
        assert!(m.plan.title == "b" && m.plan.phases.is_empty() && m.link.unwrap().sheet_plan.is_none());
        let m = h.undo(&m.plan, &Link::default()).unwrap();
        assert!(m.plan.title == "a" && m.link.is_none());
        let m = h.redo(&m.plan, &Link::default()).unwrap();
        let m = h.redo(&m.plan, &Link::default()).unwrap();
        assert!(m.plan.title == "シート" && m.plan.phases.len() == 1);
        assert!(m.link.unwrap().sheet_plan.as_deref() == Some("x"));
        assert_eq!(h.redo(&m.plan, &sheet("x")).unwrap().plan.title, "直した");
    }
}
