//! 部屋の人と、軽減表の枠の結び付き（docs/specs/sheet-sync.md の 5.12）。
//!
//! 枠に入っているのがだれかは、部屋の人の ID（`Member::person`）で決まる。名前は部屋の人のもので、枠の名前はその写し。
//! アプリで直した名前と、枠を消した人は、同期するまで部屋に覚えておく（`Room::names`・`Room::left`）。
//! 出欠と「自分」は名前で結んでいるので、名前が変わるところは、必ずここを通す。

use std::collections::BTreeMap;

use raid_room_core::{Person, people_renames, with_names};
use raid_room_store::{LOCAL_ROOM, Room};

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

/// 同期を待つあいだに直した枠のうち、同期の結果で初めて人の ID が付いたもの
#[derive(Default)]
pub(super) struct Late {
    /// 名前を直した人（人の ID, 直した名前）
    names: Vec<(String, String)>,
    /// 枠を消した人
    left: Vec<String>,
}

impl Late {
    /// 同期に出した `sent` と、今の `now` の枠に、結果 `done` で付いた人の ID を付ける
    pub(super) fn give_ids(&mut self, sent: &mut Plan, now: &mut Plan, done: &Plan, people: &[Person]) {
        let old = sent.clone();
        sent.give_ids(done, &[]);
        self.gather(&old, sent, now, done, people);
    }

    /// `now` の枠に、`done` の人の ID を付ける。直す前の軽減表が、`old`（ID が付く前）と `sent`（付けたあと）
    pub(super) fn gather(&mut self, old: &Plan, sent: &Plan, now: &mut Plan, done: &Plan, people: &[Person]) {
        let fresh = |id: &str| old.members.iter().any(|m| m.person.is_empty() && done.member(&m.id).is_some_and(|d| d.person == id));
        let changed = |id: &str, name: &str| sent.members.iter().any(|m| m.person == id && m.name != name);
        self.names.extend(now.give_ids(done, people).into_iter().filter(|(id, name)| changed(id, name)));
        let gone = now.removed_seat(sent).map(|m| m.person.clone());
        self.left.extend(gone.filter(|id| fresh(id) && now.members.iter().all(|m| m.person != *id)));
    }
}

/// 同期のあとの部屋の人 `now` を、部屋に入れる。`sent` は同期に出した名前の直し、`late` は待つあいだの直し
pub(super) fn take_people(room: &mut Room, sent: &BTreeMap<String, String>, late: Late, now: Vec<Person>) -> Renames {
    let (then, here) = (with_names(&room.people, sent), with_names(&room.people, &room.names));
    // 待つあいだに直した（または、直すのをやめた）名前は、次の同期で書く
    let mut waiting: BTreeMap<String, String> =
        std::mem::take(&mut room.names).into_iter().filter(|(id, name)| sent.get(id) != Some(name)).collect();
    for (p, h) in then.iter().zip(&here).filter(|(p, _)| sent.contains_key(&p.id)) {
        if p.name != h.name {
            waiting.insert(p.id.clone(), h.name.clone());
        }
    }
    // ID のなかった人の出欠は、もう直した名前になっている
    let mut here = here;
    for (id, name) in late.names {
        match here.iter_mut().find(|p| p.id == id) {
            Some(p) => p.name.clone_from(&name),
            None => here.push(Person { id: id.clone(), name: name.clone(), ..Default::default() }),
        }
        waiting.insert(id, name);
    }
    room.left.extend(late.left);
    waiting.retain(|id, name| now.iter().any(|p| p.id == *id && p.name != *name));
    let after = with_names(&now, &waiting);
    let renames = Renames {
        sent: people_renames(&then, &now),
        here: people_renames(&here, &now),
        waiting: people_renames(&now, &after),
        all: people_renames(&here, &after),
    };
    (room.people, room.names) = (now, waiting);
    renames
}

/// 軽減表の枠の人を、`out` にいなければ足す
fn add_people(plan: &Plan, out: &mut Vec<Person>) {
    for m in plan.members.iter().filter(|m| !m.name.is_empty()) {
        if !out.iter().any(|p| p.name == m.name || (!p.id.is_empty() && p.id == m.person)) {
            out.push(Person::of(m));
        }
    }
}

impl PlannerView {
    /// 開いている軽減表の枠に、部屋の人が入っているか（部屋に入っていないとき・「自分だけ」の軽減表なら、名前があるだけ）
    fn seats_people(&self) -> bool {
        self.plan_is_in_room() && self.room_id != LOCAL_ROOM
    }

    /// 部屋の人を、アプリで見えている名前に
    pub(super) fn shown_people(&self) -> Vec<Person> {
        with_names(&self.room.people, &self.room.names)
    }

    /// 開いていない軽減表の分まで、部屋の人を集め直す
    pub(super) fn gather_people(&mut self) {
        let mut out = self.shown_people();
        out.retain(|p| !self.room.left.contains(&p.id));
        for p in self.plan_list.iter().filter(|p| p.room == self.room_id && p.id != self.plan_id) {
            // 同期してから変えていない軽減表の人は、控えにいる（枠を消した人がいるときは、ほかの軽減表にいないかを見る）
            if !self.room.people.is_empty() && !p.unsynced && self.room.left.is_empty() {
                continue;
            }
            if let Some(mut plan) = self.storage.load_plan_file(&p.id) {
                // まだ ID のない枠は、前回の同期の名前で書かれている
                plan.follow_people(&self.room.people);
                add_people(&plan, &mut out);
            }
            if self.room_id == LOCAL_ROOM {
                break;
            }
        }
        self.room_people = out;
    }

    /// 部屋のメンバー: 「メンバー」のシートの人と、まだ同期していない軽減表の参加者。部屋に入っていなければ、開いている軽減表の参加者
    pub(super) fn room_roster(&self) -> Vec<Person> {
        let here = self.plan_is_in_room();
        // 「自分だけ」には部屋がないので、開いている軽減表の人だけ
        let mut out = if here && self.room_id == LOCAL_ROOM { Vec::new() } else { self.room_people.clone() };
        if here {
            add_people(&self.plan, &mut out);
        }
        // 「メンバー」のシートの順。まだいない人はあとに
        out.sort_by_key(|p| self.room.people.iter().position(|x| !p.id.is_empty() && x.id == p.id).unwrap_or(usize::MAX));
        out.retain(|p| !p.is_blank());
        out
    }

    /// 出欠の列に出すメンバー: 部屋のメンバーと、答えにだけ出てくる名前（助っ人）
    pub(super) fn schedule_members(&self) -> Vec<String> {
        let filled = |p: &Person| !p.seat().job_label().starts_with("空き");
        let mut out: Vec<String> = self.room_roster().into_iter().filter(filled).map(|p| p.name).collect();
        for s in &self.room.schedule.sessions {
            for n in s.replies.keys() {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
        }
        out
    }

    /// メンバーの名前を変えたら、部屋の出欠の名前と「自分」も変える
    pub(super) fn rename_in_schedule(&mut self, old: &str, new: &str) {
        let renames = [(old.to_string(), new.to_string())];
        self.days.history.rename_members(&self.room_id, &renames);
        if self.room.schedule.rename_members(&renames) {
            self.save_room();
        }
        self.rename_me(old, new);
    }

    /// 部屋の人の名前を直す。どの軽減表でも、出欠でも変わる（シートには、次の同期で書く）
    fn rename_person(&mut self, id: &str, new: &str) {
        let Some(old) = self.shown_people().into_iter().find(|p| p.id == id && p.name != new).map(|p| p.name) else { return };
        if self.room.people.iter().any(|p| p.id == id && p.name == new) {
            self.room.names.remove(id);
        } else {
            self.room.names.insert(id.to_string(), new.to_string());
        }
        self.rename_in_schedule(&old, new);
        self.save_room();
        self.gather_people();
        self.plan.follow_people(&self.shown_people());
    }

    /// 枠の人を変える前に、ほかのウィンドウで直した部屋を取り込む。
    /// 変えたあとに取り込むと、その変更までほかの人のものとして扱われ、元に戻せなくなる
    pub(super) fn catch_up(&mut self) {
        if self.seats_people() {
            self.save_room();
        }
    }

    /// 枠の名前の欄に書いた名前を確定する。部屋にいる人の名前なら、その人との交代（交代のボタンと同じ。前の人の出欠はそのまま）、
    /// いない名前なら、その人の名前を直す。部屋にいるあいだに「自分だけ」の軽減表を直しても、部屋のことは変えない
    pub(super) fn name_seat(&mut self, slot: &str, name: String, cx: &mut Context<Self>) {
        self.catch_up();
        let Some(m) = self.plan.member(slot).cloned() else { return };
        // 枠を消したばかりの人も、同期するまでは部屋にいる
        let gone = if self.seats_people() { self.shown_people() } else { Vec::new() };
        let person = self.room_roster().into_iter().chain(gone).find(|p| p.name == name);
        let taken = self.plan.members.iter().any(|x| x.id != slot && x.name == name);
        if self.seats_people() && taken {
            self.names_stale();
            self.status = format!("「{name}」はもうこの軽減表に参加しているので、変えませんでした").into();
            cx.notify();
            return;
        }
        if let Some(p) = person.as_ref().filter(|_| self.plan_is_in_room() && !taken) {
            self.replace_member(slot, p, cx);
            return;
        }
        let known = self.seats_people() && self.room.people.iter().any(|p| p.id == m.person);
        if known {
            self.rename_person(&m.person, &name);
        } else {
            // 同じ名前の人が部屋にいれば、出欠はその人のもの
            let twin = self.shown_people().iter().any(|p| p.name == m.name);
            if self.plan_is_in_room() && person.is_none() && !twin {
                self.rename_in_schedule(&m.name, &name);
            }
            if let Some(m) = self.plan.members.iter_mut().find(|m| m.id == slot) {
                m.name.clone_from(&name);
                m.person.clear();
            }
        }
        self.changed(cx);
        // この軽減表だけの代わりの人のつもりで書くと、本人の名前と出欠が変わったことに気づけない
        if known {
            self.status = format!("部屋のメンバー「{}」の名前を「{name}」に変えました（元に戻すで戻せます）", m.name).into();
        }
    }

    /// ほかのウィンドウと合わせたときに初めて人の ID が付いた枠の、直した名前と消した人を部屋に入れる。
    /// 出欠の名前は、直したときに変えてある
    pub(super) fn take_late(&mut self, late: Late) {
        if !self.seats_people() || (late.names.is_empty() && late.left.is_empty()) {
            return;
        }
        self.save_room();
        self.room.names.extend(late.names);
        self.room.left.extend(late.left);
        self.save_room();
    }

    /// 枠を消した人は、どの軽減表にも参加していなければ、次の同期で部屋からも外す
    pub(super) fn person_leaves(&mut self, id: &str) {
        if self.seats_people() && !id.is_empty() && !self.room.left.iter().any(|x| x == id) {
            self.room.left.push(id.to_string());
            self.save_room();
        }
    }

    /// 枠に入った人は、部屋から外さない
    pub(super) fn person_joins(&mut self, ids: impl Fn(&str) -> bool) {
        if self.seats_people() && self.room.left.iter().any(|x| ids(x)) {
            self.room.left.retain(|x| !ids(x));
            self.save_room();
        }
    }

    /// 開いている軽減表の枠の名前を、部屋の人の今の名前にそろえる。自分の操作ではないので、「元に戻す」には積まない
    pub(super) fn follow_room(&mut self) -> bool {
        let people = self.shown_people();
        let changed = self.seats_people() && self.plan.follow_people(&people);
        if changed {
            self.history.synced(&self.skills, &people, &self.plan);
            self.names_stale();
        }
        changed
    }

    /// 元に戻す・やり直しで `before` から移ったあと、部屋の人のことも合わせる
    pub(super) fn people_moved(&mut self, before: &Plan, redo: bool) {
        if !self.seats_people() {
            return;
        }
        let now = self.plan.clone();
        for m in now.members.iter().filter(|m| !m.person.is_empty()) {
            // 同じ人のまま名前だけが変わったのは、改名を戻した。人が替わった枠の名前は、下で今の名前にする
            let renamed = before.member(&m.id).is_some_and(|b| b.person == m.person && b.name != m.name);
            if renamed && !self.room_roster().iter().any(|p| p.name == m.name && p.id != m.person) {
                self.rename_person(&m.person, &m.name);
            }
        }
        if let Some(b) = now.removed_seat(before).filter(|_| redo) {
            self.person_leaves(&b.person);
        }
        self.follow_room();
        // 枠の人の ID は、ここまでに付いていることがある
        let seated: Vec<String> = self.plan.members.iter().map(|m| m.person.clone()).collect();
        self.person_joins(|id| seated.iter().any(|x| x == id));
    }

    /// 同期で部屋の人の名前が変わったら、部屋 `sheet` の手元のすべての軽減表の枠もそろえる
    /// （返ってこなかったもの・同期を待つあいだに直したものも）
    pub(super) fn follow_in_files(&mut self, sheet: &str, people: &[Person]) {
        for p in self.storage.list_plans().iter().filter(|p| p.room == sheet && p.id != self.plan_id) {
            let disk = self.storage.plan_file_text(&p.id);
            if let Some(mut plan) = self.storage.load_plan_file(&p.id)
                && plan.follow_people(people)
            {
                // 書けなくても、次の同期で、枠の人は ID で分かる
                self.storage.save_plan_checked(&p.id, &plan, disk.as_deref()).ok();
            }
        }
    }
}
