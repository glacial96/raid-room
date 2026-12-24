//! 日程の「元に戻す / やり直し」（docs/specs/schedule.md の 7）。部屋ごとに持ち、アプリを閉じるまで残す。
//!
//! 軽減表の履歴（`history.rs`）と違い、前の日程でまるごと置き換えない。日程は同期やほかのウィンドウで変わるので、
//! その操作で変えたところだけを、今の日程に当てる。画面に依存しない。

use std::collections::HashMap;

use raid_room_core::{Schedule, Session};

/// これより古い操作は忘れる
const LIMIT: usize = 100;

/// 1つの操作の、前と後の日程
struct Step {
    before: Schedule,
    after: Schedule,
}

#[derive(Default)]
struct Steps {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

/// 戻した・やり直した結果
pub(super) struct Moved {
    pub(super) schedule: Schedule,
    /// ほかの人が変えていて、戻せなかったところがある
    pub(super) blocked: bool,
}

/// 部屋の ID ごとの履歴
#[derive(Default)]
pub(super) struct ScheduleHistory(HashMap<String, Steps>);

/// `from` を `to` にした変更だけを、今の日程に当てる。そのあとほかの人が変えたところは、今のままにする
fn apply(from: &Schedule, to: &Schedule, now: &Schedule) -> Moved {
    // ほかの人が消した練習日は、中身を戻すために生き返らせない
    let gone = |s: &Session| now.get(&s.id).is_none() && from.get(&s.id).is_some() && to.get(&s.id).is_some();
    // 戻す練習日の ID が今もあるときは、足さない（同期で戻ったか、消したあとに足した日が同じ ID を使っている）
    let there = |s: &Session| from.get(&s.id).is_none() && now.get(&s.id).is_some();
    let rest = |x: &Schedule| Schedule { sessions: x.sessions.iter().filter(|s| !gone(s) && !there(s)).cloned().collect() };
    let (schedule, notes) = raid_room_sheets::rebase_schedule(&rest(from), now, &rest(to));
    let lost = to.sessions.iter().any(|s| {
        let other_day = |n: &Session| (&n.date, &n.start) != (&s.date, &s.start);
        (gone(s) && from.get(&s.id) != Some(s)) || (there(s) && now.get(&s.id).is_some_and(other_day))
    });
    Moved { schedule, blocked: lost || !notes.is_empty() }
}

impl ScheduleHistory {
    /// 操作を1つ積む。変わっていなければ何もしない
    pub(super) fn record(&mut self, room: &str, before: Schedule, after: &Schedule) {
        if before == *after {
            return;
        }
        let steps = self.0.entry(room.to_string()).or_default();
        steps.undo.push(Step { before, after: after.clone() });
        if steps.undo.len() > LIMIT {
            steps.undo.remove(0);
        }
        steps.redo.clear();
    }

    pub(super) fn undo(&mut self, room: &str, now: &Schedule) -> Option<Moved> {
        let steps = self.0.get_mut(room)?;
        let step = steps.undo.pop()?;
        let moved = apply(&step.after, &step.before, now);
        steps.redo.push(step);
        Some(moved)
    }

    pub(super) fn redo(&mut self, room: &str, now: &Schedule) -> Option<Moved> {
        let steps = self.0.get_mut(room)?;
        let step = steps.redo.pop()?;
        let moved = apply(&step.before, &step.after, now);
        steps.undo.push(step);
        Some(moved)
    }

    /// 日程が変わったあとに呼ぶ。同期で消した日が戻ったなど、押しても何も変わらなくなった操作を外す
    pub(super) fn drop_done(&mut self, room: &str, now: &Schedule) {
        let Some(steps) = self.0.get_mut(room) else { return };
        let idle = |from: &Schedule, to: &Schedule| {
            let m = apply(from, to, now);
            m.schedule == *now && !m.blocked
        };
        while steps.undo.last().is_some_and(|s| idle(&s.after, &s.before)) {
            steps.undo.pop();
        }
        while steps.redo.last().is_some_and(|s| idle(&s.before, &s.after)) {
            steps.redo.pop();
        }
    }

    /// メンバーの名前が変わったら、覚えている出欠の名前も変える（戻したときに、前の名前の答えが増えないように）
    pub(super) fn rename_members(&mut self, room: &str, renames: &[(String, String)]) {
        let Some(steps) = self.0.get_mut(room) else { return };
        for s in steps.undo.iter_mut().chain(&mut steps.redo) {
            s.before.rename_members(renames);
            s.after.rename_members(renames);
        }
    }

    pub(super) fn can_undo(&self, room: &str) -> bool {
        self.0.get(room).is_some_and(|s| !s.undo.is_empty())
    }

    pub(super) fn can_redo(&self, room: &str) -> bool {
        self.0.get(room).is_some_and(|s| !s.redo.is_empty())
    }

    /// 次に元に戻すと、戻ってくる練習日（消したものが1つのとき）
    pub(super) fn returning(&self, room: &str) -> Option<&Session> {
        let step = self.0.get(room)?.undo.last()?;
        let mut back = step.before.sessions.iter().filter(|s| step.after.get(&s.id).is_none());
        back.next().filter(|_| back.next().is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::Attend;

    const R: &str = "room";

    fn days() -> (Schedule, String, String) {
        let mut s = Schedule::default();
        let a = s.add("2030-01-08", "21:00", "", "x");
        let b = s.add("2030-01-15", "21:00", "", "x");
        s.set_reply(&a, "MT", Some(Attend::Yes));
        (s, a, b)
    }

    /// 1つ操作して、履歴に積む
    fn act(h: &mut ScheduleHistory, now: &mut Schedule, f: impl FnOnce(&mut Schedule)) {
        let before = now.clone();
        f(now);
        h.record(R, before, now);
    }

    #[test]
    fn several_deleted_days_come_back_one_by_one() {
        let (first, a, b) = days();
        let (mut h, mut now) = (ScheduleHistory::default(), first.clone());
        act(&mut h, &mut now, |s| s.remove(&a));
        act(&mut h, &mut now, |s| s.remove(&b));
        assert_eq!(h.returning(R).unwrap().id, b);
        now = h.undo(R, &now).unwrap().schedule;
        now = h.undo(R, &now).unwrap().schedule;
        assert_eq!(now, first);
        assert!(!h.can_undo(R) && h.undo("ほかの部屋", &now).is_none());
        now = h.redo(R, &now).unwrap().schedule;
        assert!(now.get(&a).is_none() && now.get(&b).is_some());
    }

    #[test]
    fn what_others_did_later_stays() {
        let (mut now, a, b) = days();
        let mut h = ScheduleHistory::default();
        act(&mut h, &mut now, |s| s.set_reply(&a, "MT", Some(Attend::No)));
        // そのあとの同期で: ST が答え、もう1日が消えた
        now.set_reply(&a, "ST", Some(Attend::Yes));
        now.remove(&b);
        let m = h.undo(R, &now).unwrap();
        assert!(!m.blocked && m.schedule.get(&b).is_none());
        let r = &m.schedule.get(&a).unwrap().replies;
        assert_eq!((r["MT"].status, r["ST"].status), (Attend::Yes, Attend::Yes));

        // 同じ答えをほかの人が変えていたら、今のまま
        now = m.schedule;
        act(&mut h, &mut now, |s| s.set_reply(&a, "MT", Some(Attend::No)));
        now.set_reply(&a, "MT", Some(Attend::Maybe));
        let m = h.undo(R, &now).unwrap();
        assert!(m.blocked && m.schedule == now);
        // 日ごと消えていたら、生き返らせない
        act(&mut h, &mut now, |s| s.set_reply(&a, "MT", Some(Attend::No)));
        now.remove(&a);
        let m = h.undo(R, &now).unwrap();
        assert!(m.blocked && m.schedule == now);
    }

    #[test]
    fn a_day_added_and_answered_by_someone_is_not_taken_back() {
        let (mut now, ..) = days();
        let mut h = ScheduleHistory::default();
        act(&mut h, &mut now, |s| {
            s.add("2030-01-22", "21:00", "", "x");
        });
        let id = now.sessions[2].id.clone();
        now.set_reply(&id, "ST", Some(Attend::Yes));
        let m = h.undo(R, &now).unwrap();
        assert!(m.blocked && m.schedule.get(&id).is_some());
    }

    /// 消したあとに足した練習日は、同じ ID になることがある
    #[test]
    fn a_new_day_reusing_the_id_is_not_mixed_with_the_deleted_one() {
        let (first, _, b) = days();
        let (mut h, mut now) = (ScheduleHistory::default(), first.clone());
        act(&mut h, &mut now, |s| s.remove(&b));
        act(&mut h, &mut now, |s| assert_eq!(s.add("2030-02-01", "21:00", "", "x"), b));
        let with_new = now.clone();
        now = h.undo(R, &now).unwrap().schedule;
        assert_eq!(h.undo(R, &now).unwrap().schedule, first);
        // 足した日が残っているなら、混ぜない
        let m = h.0.get(R).map(|s| apply(&s.redo[1].after, &s.redo[1].before, &with_new)).unwrap();
        assert!(m.blocked && m.schedule == with_new);
    }

    #[test]
    fn a_step_already_undone_by_the_sync_is_dropped() {
        let (first, a, _) = days();
        let (mut h, mut now) = (ScheduleHistory::default(), first.clone());
        act(&mut h, &mut now, |s| s.remove(&a));
        h.drop_done(R, &now);
        assert!(h.can_undo(R));
        h.drop_done(R, &first);
        assert!(!h.can_undo(R));
    }

    #[test]
    fn answers_follow_a_renamed_member() {
        let (mut now, a, _) = days();
        let mut h = ScheduleHistory::default();
        act(&mut h, &mut now, |s| s.set_reply(&a, "MT", None));
        let renames = [("MT".to_string(), "新MT".to_string())];
        now.rename_members(&renames);
        h.rename_members(R, &renames);
        now = h.undo(R, &now).unwrap().schedule;
        assert_eq!(now.get(&a).unwrap().replies.keys().collect::<Vec<_>>(), ["新MT"]);
    }
}
