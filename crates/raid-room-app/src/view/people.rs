//! 部屋のメンバー（名前と、出すことのあるジョブ。docs/specs/sheet-sync.md の 5.12）。軽減表の列とは結び付かない。
//!
//! 出欠と「自分」は名前で結んでいるので、名前が変わるところは、必ずここ（[`PlannerView::put_people`]）を通す。

use raid_room_core::{Person, people_renames};
use raid_room_store::Room;

use super::*;

/// 同期の結果から、名前の変わった人（前, 今）
#[derive(Default)]
pub(super) struct Renames {
    /// 同期に出した日程の名前 → シートの名前
    pub(super) sent: Vec<(String, String)>,
    /// 今の日程の名前 → シートの名前
    pub(super) here: Vec<(String, String)>,
    /// シートの名前 → 同期を待つあいだにアプリで直した名前
    pub(super) waiting: Vec<(String, String)>,
    /// 今の名前 → 取り込んだあとの名前
    pub(super) all: Vec<(String, String)>,
}

/// 同期のあとの部屋のメンバー `now` を、部屋に入れる。`sent` は同期に出したメンバー。待つあいだに直した分は、次の同期で書く
pub(super) fn take_people(room: &mut Room, sent: &[Person], now: Vec<Person>) -> (Renames, Vec<String>) {
    let here = room.members().to_vec();
    let (after, notes) = if here == sent { (now.clone(), Vec::new()) } else { raid_room_sheets::rebase_people(sent, &here, &now) };
    let renames = Renames {
        sent: people_renames(sent, &now),
        here: people_renames(&here, &now),
        waiting: people_renames(&now, &after),
        all: people_renames(&here, &after),
    };
    room.people = now;
    room.set_members(after);
    (renames, notes)
}

/// メンバーの画面の「元に戻す」。部屋を移ると忘れる
#[derive(Default)]
pub(super) struct PeopleHistory {
    /// 操作の前と後
    undo: Vec<(Vec<Person>, Vec<Person>)>,
    redo: Vec<(Vec<Person>, Vec<Person>)>,
}

impl PeopleHistory {
    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

impl PlannerView {
    /// 出欠の列に出すメンバー: 部屋のメンバーと、答えにだけ出てくる名前（助っ人）
    pub(super) fn schedule_members(&self) -> Vec<String> {
        let mut out: Vec<String> = self.room.members().iter().map(|p| p.name.clone()).collect();
        for s in &self.room.schedule.sessions {
            for n in s.replies.keys() {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
        }
        out
    }

    /// 出欠を答えてもらう人: 部屋のメンバー。助っ人は、答えていない日があっても「まだ答えていない人」に数えない。
    /// メンバーを決めていない部屋では、答えに出てくる名前の全員
    pub(super) fn asked_members(&self) -> Vec<String> {
        let members: Vec<String> = self.room.members().iter().map(|p| p.name.clone()).collect();
        if members.is_empty() { self.schedule_members() } else { members }
    }

    /// 部屋のメンバーを `now` にして、保存する。名前が変わった人は、出欠と「自分」も変える
    fn put_people(&mut self, now: Vec<Person>) {
        let renames = people_renames(self.room.members(), &now);
        self.room.set_members(now);
        self.room.schedule.rename_members(&renames);
        self.days.history.rename_members(&self.room_id, &renames);
        self.rename_me(&renames);
        self.save_room();
    }

    /// 人の操作でメンバーを変えて、元に戻せるように覚える
    pub(super) fn edit_people(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Vec<Person>)) {
        // ほかのウィンドウで直した分を、先に取り込む（あとに取り込むと、自分の変更と混ざる）
        self.save_room();
        let before = self.room.members().to_vec();
        let mut now = before.clone();
        edit(&mut now);
        if now != before {
            self.members.history.undo.push((before, now.clone()));
            self.members.history.redo.clear();
            self.put_people(now);
        }
        cx.notify();
    }

    pub(super) fn undo_people(&mut self, cx: &mut Context<Self>) {
        self.commit_inputs(cx);
        if let Some((before, after)) = self.members.history.undo.pop() {
            self.go_to_people(&after, &before);
            self.members.history.redo.push((before, after));
        }
        cx.notify();
    }

    pub(super) fn redo_people(&mut self, cx: &mut Context<Self>) {
        self.commit_inputs(cx);
        if let Some((before, after)) = self.members.history.redo.pop() {
            self.go_to_people(&before, &after);
            self.members.history.undo.push((before, after));
        }
        cx.notify();
    }

    /// `from` から `to` への変わり方だけを、今のメンバーに当てる（ほかの人が変えたところは、そのまま）
    fn go_to_people(&mut self, from: &[Person], to: &[Person]) {
        self.save_room();
        let (now, notes) = raid_room_sheets::rebase_people(from, to, self.room.members());
        self.put_people(now);
        self.members.stale();
        if !notes.is_empty() {
            self.status = history::KEPT.into();
        }
    }

    /// 足す人の ID（2人が同時に足しても重ならない）
    pub(super) fn new_person_id(&mut self) -> String {
        loop {
            self.members.added += 1;
            let id = format!("u{}{}", self.members.added, self.id_salt);
            let used = |l: &[Person]| l.iter().any(|p| p.id == id);
            if !used(self.room.members()) && !used(&self.room.people) {
                break id;
            }
        }
    }
}
