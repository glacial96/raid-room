//! 元に戻す / やり直し。履歴はプランごとに持ち、アプリを閉じるまで残す（docs/product/ui-design.md）。

use std::collections::HashMap;

use raid_room_core::Plan;

/// これより古い変更は忘れる
const LIMIT: usize = 200;

pub(super) struct History {
    undo: Vec<Plan>,
    redo: Vec<Plan>,
    /// 最後に確定したプラン（次の変更で undo に積む）
    committed: Plan,
    /// 開いていないプランの履歴（プランの ID ごと）
    others: HashMap<String, Left>,
}

/// 離れたプランの履歴
struct Left {
    undo: Vec<Plan>,
    redo: Vec<Plan>,
    /// 離れたときのプラン（保存した形）。開き直したときに同じでなければ（ほかのウィンドウで直されたなど）履歴は使わない
    plan: String,
}

impl History {
    pub(super) fn new(plan: &Plan) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), committed: plan.clone(), others: HashMap::new() }
    }

    /// 変わったプランを確定する。変わっていなければ何も積まない
    pub(super) fn record(&mut self, plan: &Plan) {
        let prev = std::mem::replace(&mut self.committed, plan.clone());
        if prev.to_json() == plan.to_json() {
            return;
        }
        self.undo.push(prev);
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// 1つ前のプラン。`now` はやり直しに積む
    pub(super) fn undo(&mut self, now: &Plan) -> Option<Plan> {
        let prev = self.undo.pop()?;
        self.redo.push(now.clone());
        self.committed = prev.clone();
        Some(prev)
    }

    pub(super) fn redo(&mut self, now: &Plan) -> Option<Plan> {
        let next = self.redo.pop()?;
        self.undo.push(now.clone());
        self.committed = next.clone();
        Some(next)
    }

    /// 自分の変更ではないもの（同期で取り込んだ、ほかの人の変更）が入って `now` になった。積まずに、記録のすべてにも同じ変更を足す。
    /// 足さないと、元に戻して同期したときに、ほかの人の書いたものを消してしまう。`f` が None を返したものは、そのまま
    pub(super) fn rebase(&mut self, now: &Plan, f: impl Fn(&Plan) -> Option<Plan>) {
        for old in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            if let Some(p) = f(old) {
                *old = p;
            }
        }
        self.committed = now.clone();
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
        self.committed = to.1.clone();
    }

    /// 消したプランの履歴を捨てる
    pub(super) fn forget(&mut self, id: &str) {
        self.others.remove(id);
    }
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

    fn titled(t: &str) -> Plan {
        Plan { title: t.into(), ..Default::default() }
    }

    #[test]
    fn undo_and_redo_follow_the_changes() {
        let mut h = History::new(&titled("a"));
        h.record(&titled("a"));
        assert!(!h.can_undo(), "変わっていなければ積まない");
        h.record(&titled("b"));
        assert_eq!(h.undo(&titled("b")).unwrap().title, "a");
        assert_eq!(h.redo(&titled("a")).unwrap().title, "b");
        h.undo(&titled("b"));
        h.record(&titled("c"));
        assert!(!h.can_redo(), "新しく変えたら、やり直しは消える");
    }

    #[test]
    fn changes_by_others_are_added_to_every_record() {
        let mut h = History::new(&titled("a"));
        h.record(&titled("b"));
        h.record(&titled("c"));
        h.undo(&titled("c"));
        h.rebase(&titled("b+"), |p| Some(titled(&format!("{}+", p.title))));
        h.record(&titled("b+"));
        assert!(h.can_redo(), "同期の結果は、自分の変更として積まない");
        assert_eq!(h.redo(&titled("b+")).unwrap().title, "c+");
        assert_eq!(h.undo(&titled("c+")).unwrap().title, "b+");
        assert_eq!(h.undo(&titled("b+")).unwrap().title, "a+");
    }

    #[test]
    fn each_plan_keeps_its_own_history() {
        let (a, b, x) = (titled("a"), titled("b"), titled("x"));
        let mut h = History::new(&a);
        h.record(&b);
        h.switch(("1", &b), ("2", &x));
        assert!(!h.can_undo());
        h.switch(("2", &x), ("1", &b));
        assert_eq!(h.undo(&b).unwrap().title, "a");
        // 離れているあいだにほかで直されたら、古い履歴で上書きしない
        h.switch(("1", &a), ("2", &x));
        h.switch(("2", &x), ("1", &titled("ほかで直した")));
        assert!(!h.can_undo() && !h.can_redo());
    }
}
