//! 日程の「元に戻す / やり直し」（docs/specs/schedule.md の 7）。部屋ごとに持ち、アプリを閉じるまで残す。
//!
//! 日程は同期やほかのウィンドウで変わるので、前の日程でまるごと置き換えず、その操作で変えたところだけを、今の日程に当てる。
//! 軽減表の履歴（`history.rs`）は同期のときに当て直すが、こちらは戻すときに当てる。画面に依存しない。

use std::collections::{HashMap, HashSet};

use raid_room_core::{Schedule, Session};

/// これより古い操作は忘れる
const LIMIT: usize = 100;

/// 1つの操作の、前と後の日程
struct Step {
    before: Schedule,
    after: Schedule,
    /// この操作のあとに、ほかの人が変えたところ。値が前と同じでもほかの人の書いたものなので、戻さない
    theirs: HashSet<Spot>,
}

/// 練習日の1か所（練習日の ID と、項目か答えた人）
type Spot = (String, Part);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Part {
    Date,
    Start,
    End,
    Memo,
    Reply(String),
}

/// 両方にある練習日の、違うところ
fn changed(before: &Schedule, after: &Schedule) -> HashSet<Spot> {
    let mut out = HashSet::new();
    for (a, b) in after.sessions.iter().filter_map(|b| Some((before.get(&b.id)?, b))) {
        let fields = [
            (Part::Date, a.date != b.date),
            (Part::Start, a.start != b.start),
            (Part::End, a.end != b.end),
            (Part::Memo, a.memo != b.memo),
        ];
        out.extend(fields.into_iter().filter(|f| f.1).map(|f| (b.id.clone(), f.0)));
        let names = a.replies.keys().chain(b.replies.keys()).filter(|n| a.replies.get(*n) != b.replies.get(*n));
        out.extend(names.map(|n| (b.id.clone(), Part::Reply(n.clone()))));
    }
    out
}

/// `to` のうち、ほかの人が変えたところ（`theirs`）を `from` と同じにして、この操作では変えない。あれば true
fn hold(from: &Schedule, to: &mut Schedule, theirs: &HashSet<Spot>) -> bool {
    let mut held = false;
    for s in &from.sessions {
        let parts: Vec<&Part> = theirs.iter().filter(|t| t.0 == s.id).map(|t| &t.1).collect();
        let Some(out) = to.get_mut(&s.id) else {
            // 足した日を、ほかの人が直していた: 消さない
            if !parts.is_empty() {
                held = true;
                to.sessions.push(s.clone());
            }
            continue;
        };
        let was = out.clone();
        for part in parts {
            match part {
                Part::Date => out.date.clone_from(&s.date),
                Part::Start => out.start.clone_from(&s.start),
                Part::End => out.end.clone_from(&s.end),
                Part::Memo => out.memo.clone_from(&s.memo),
                Part::Reply(name) => {
                    match s.replies.get(name) {
                        Some(r) => out.replies.insert(name.clone(), r.clone()),
                        None => out.replies.remove(name),
                    };
                }
            }
        }
        held |= *out != was;
    }
    held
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
fn apply(from: &Schedule, to: &Schedule, now: &Schedule, theirs: &HashSet<Spot>) -> Moved {
    let mut to = to.clone();
    let held = hold(from, &mut to, theirs);
    // ほかの人が消した練習日は、中身を戻すために生き返らせない
    let gone = |s: &Session| now.get(&s.id).is_none() && from.get(&s.id).is_some() && to.get(&s.id).is_some();
    // 同期で戻ってきた練習日は、今のままにする
    let there = |s: &Session| from.get(&s.id).is_none() && now.get(&s.id).is_some();
    let rest = |x: &Schedule| Schedule { sessions: x.sessions.iter().filter(|s| !gone(s) && !there(s)).cloned().collect() };
    let (schedule, notes) = raid_room_sheets::rebase_schedule(&rest(from), now, &rest(&to));
    let lost = to.sessions.iter().any(|s| gone(s) && from.get(&s.id) != Some(s));
    Moved { schedule, blocked: held || lost || !notes.is_empty() }
}

impl ScheduleHistory {
    /// 操作を1つ積む。変わっていなければ何もしない
    pub(super) fn record(&mut self, room: &str, before: Schedule, after: &Schedule) {
        if before == *after {
            return;
        }
        let steps = self.0.entry(room.to_string()).or_default();
        steps.undo.push(Step { before, after: after.clone(), theirs: HashSet::new() });
        if steps.undo.len() > LIMIT {
            steps.undo.remove(0);
        }
        steps.redo.clear();
    }

    pub(super) fn undo(&mut self, room: &str, now: &Schedule) -> Option<Moved> {
        let steps = self.0.get_mut(room)?;
        let step = steps.undo.pop()?;
        let moved = apply(&step.after, &step.before, now, &step.theirs);
        steps.redo.push(step);
        Some(moved)
    }

    pub(super) fn redo(&mut self, room: &str, now: &Schedule) -> Option<Moved> {
        let steps = self.0.get_mut(room)?;
        let step = steps.redo.pop()?;
        let moved = apply(&step.before, &step.after, now, &step.theirs);
        steps.undo.push(step);
        Some(moved)
    }

    /// 同期やほかのウィンドウで、ほかの人の変更が入った
    pub(super) fn synced(&mut self, room: &str, before: &Schedule, after: &Schedule) {
        let Some(steps) = self.0.get_mut(room) else { return };
        let theirs = changed(before, after);
        for s in steps.undo.iter_mut().chain(&mut steps.redo) {
            s.theirs.extend(theirs.iter().cloned());
        }
    }

    /// 日程が変わったあとに呼ぶ。同期で消した日が戻ったなど、押しても何も変わらなくなった操作を外す
    pub(super) fn drop_done(&mut self, room: &str, now: &Schedule) {
        let Some(steps) = self.0.get_mut(room) else { return };
        let idle = |from: &Schedule, to: &Schedule, theirs: &HashSet<Spot>| {
            let m = apply(from, to, now, theirs);
            m.schedule == *now && !m.blocked
        };
        while steps.undo.last().is_some_and(|s| idle(&s.after, &s.before, &s.theirs)) {
            steps.undo.pop();
        }
        while steps.redo.last().is_some_and(|s| idle(&s.before, &s.after, &s.theirs)) {
            steps.redo.pop();
        }
    }

    /// メンバーの名前が変わったら、覚えている出欠の名前も変える（戻したときに、前の名前の答えが増えないように）
    pub(super) fn rename_members(&mut self, room: &str, renames: &[(String, String)]) {
        let Some(steps) = self.0.get_mut(room) else { return };
        for s in steps.undo.iter_mut().chain(&mut steps.redo) {
            s.before.rename_members(renames);
            s.after.rename_members(renames);
            let now = |n: String| renames.iter().find(|r| r.0 == n).map_or(n, |r| r.1.clone());
            s.theirs = std::mem::take(&mut s.theirs)
                .into_iter()
                .map(|(id, part)| (id, if let Part::Reply(n) = part { Part::Reply(now(n)) } else { part }))
                .collect();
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

    /// 自分が2回変えた答えとメモを、ほかの人が自分の1つ前の値に直した。値は同じでも、ほかの人のもの
    #[test]
    fn a_value_others_put_back_is_theirs() {
        let (mut now, a, _) = days();
        let mut h = ScheduleHistory::default();
        for (answer, memo) in [(Attend::Maybe, "1回目"), (Attend::No, "2回目")] {
            act(&mut h, &mut now, |s| {
                s.set_reply(&a, "MT", Some(answer));
                s.get_mut(&a).unwrap().memo = memo.into();
            });
        }
        let before = now.clone();
        now.set_reply(&a, "MT", Some(Attend::Maybe));
        now.get_mut(&a).unwrap().memo = "1回目".into();
        h.synced(R, &before, &now);
        for _ in 0..2 {
            let m = h.undo(R, &now).unwrap();
            assert!(m.blocked && m.schedule == now);
        }
        for _ in 0..2 {
            let m = h.redo(R, &now).unwrap();
            assert!(m.blocked && m.schedule == now);
        }
        // そのあとに自分で変えたものは、ほかの人の値に戻る
        let theirs = now.clone();
        act(&mut h, &mut now, |s| s.set_reply(&a, "MT", None));
        let m = h.undo(R, &now).unwrap();
        assert!(!m.blocked && m.schedule == theirs);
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
