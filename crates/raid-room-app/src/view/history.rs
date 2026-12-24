//! 元に戻す / やり直し。履歴はプランごとに持ち、アプリを閉じるまで残す（docs/product/ui-design.md）。

use std::collections::HashMap;

use raid_room_core::Plan;
use raid_room_store::SyncedState;

/// これより古い変更は忘れる
const LIMIT: usize = 200;

/// シートのどのプランとつながっているか（付属情報の写し）
#[derive(Clone, Default)]
pub(super) struct Link {
    pub(super) sheet_plan: Option<String>,
    pub(super) synced: Option<SyncedState>,
}

/// プランと、そのときのつながりの番号。シートの別のプランを取り込むと、番号が変わる
type Entry = (Plan, u32);

pub(super) struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    /// 今のつながり
    links: Links,
    /// 最後に確定したプラン（次の変更で undo に積む）
    committed: Plan,
    /// 開いていないプランの履歴（プランの ID ごと）
    others: HashMap<String, Left>,
}

/// 離れたプランの履歴
struct Left {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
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
        Self { undo: Vec::new(), redo: Vec::new(), links: Links::default(), committed: plan.clone(), others: HashMap::new() }
    }

    /// 変わったプランを確定する。変わっていなければ何も積まない
    pub(super) fn record(&mut self, plan: &Plan) {
        let prev = std::mem::replace(&mut self.committed, plan.clone());
        if prev.to_json() == plan.to_json() {
            return;
        }
        self.undo.push((prev, self.links.now));
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// シートのプランを初めて取り込み、`plan` に置き換わった。前の内容は別のプランなので、つながりを分けて覚える。
    /// `before` は、取り込む前のつながり
    pub(super) fn join(&mut self, plan: &Plan, before: &Link) {
        self.record(plan);
        self.links.last += 1;
        self.links.go(self.links.last, before);
    }

    /// 今のつながりの番号（同期を待つあいだに変わったかを見分ける）
    pub(super) fn link(&self) -> u32 {
        self.links.now
    }

    /// 1つ前のプラン。`now` はやり直しに積む。つながりの境目を越えたら、前のつながりも返す（`link` は今のつながり）
    pub(super) fn undo(&mut self, now: &Plan, link: &Link) -> Option<(Plan, Option<Link>)> {
        let (prev, to) = self.undo.pop()?;
        self.redo.push((now.clone(), self.links.now));
        self.committed = prev.clone();
        Some((prev, self.links.go(to, link)))
    }

    pub(super) fn redo(&mut self, now: &Plan, link: &Link) -> Option<(Plan, Option<Link>)> {
        let (next, to) = self.redo.pop()?;
        self.undo.push((now.clone(), self.links.now));
        self.committed = next.clone();
        Some((next, self.links.go(to, link)))
    }

    /// 自分の変更ではないもの（同期で取り込んだ、ほかの人の変更）が入って `now` になった。積まずに、記録のすべてにも同じ変更を足す。
    /// 足さないと、元に戻して同期したときに、ほかの人の書いたものを消してしまう。`f` が None を返したものは、そのまま。
    /// 別のつながりのときの記録（シートにつなぐ前の、別のプラン）には足さない
    pub(super) fn rebase(&mut self, now: &Plan, f: impl Fn(&Plan) -> Option<Plan>) {
        let link = self.links.now;
        for (old, _) in self.undo.iter_mut().chain(self.redo.iter_mut()).filter(|e| e.1 == link) {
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
        assert_eq!(h.undo(&titled("b"), &Link::default()).unwrap().0.title, "a");
        assert_eq!(h.redo(&titled("a"), &Link::default()).unwrap().0.title, "b");
        h.undo(&titled("b"), &Link::default());
        h.record(&titled("c"));
        assert!(!h.can_redo(), "新しく変えたら、やり直しは消える");
    }

    #[test]
    fn changes_by_others_are_added_to_every_record() {
        let mut h = History::new(&titled("a"));
        h.record(&titled("b"));
        h.record(&titled("c"));
        h.undo(&titled("c"), &Link::default());
        h.rebase(&titled("b+"), |p| Some(titled(&format!("{}+", p.title))));
        h.record(&titled("b+"));
        assert!(h.can_redo(), "同期の結果は、自分の変更として積まない");
        assert_eq!(h.redo(&titled("b+"), &Link::default()).unwrap().0.title, "c+");
        assert_eq!(h.undo(&titled("c+"), &Link::default()).unwrap().0.title, "b+");
        assert_eq!(h.undo(&titled("b+"), &Link::default()).unwrap().0.title, "a+");
    }

    #[test]
    fn each_plan_keeps_its_own_history() {
        let (a, b, x) = (titled("a"), titled("b"), titled("x"));
        let mut h = History::new(&a);
        h.record(&b);
        h.switch(("1", &b), ("2", &x));
        assert!(!h.can_undo());
        h.switch(("2", &x), ("1", &b));
        assert_eq!(h.undo(&b, &Link::default()).unwrap().0.title, "a");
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
        h.rebase(&titled("直した+"), |p| Some(titled(&format!("{}+", p.title))));
        let (p, link) = h.undo(&titled("直した+"), &sheet("x")).unwrap();
        assert!(p.title == "シート+" && link.is_none());
        let (p, link) = h.undo(&p, &sheet("x")).unwrap();
        assert!(p.title == "b" && link.unwrap().sheet_plan.is_none());
        let (p, link) = h.undo(&p, &Link::default()).unwrap();
        assert!(p.title == "a" && link.is_none());
        let (p, _) = h.redo(&p, &Link::default()).unwrap();
        let (p, link) = h.redo(&p, &Link::default()).unwrap();
        assert!(p.title == "シート+" && link.unwrap().sheet_plan.as_deref() == Some("x"));
    }
}
