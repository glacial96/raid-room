//! 部屋のメンバー（docs/specs/sheet-sync.md の 5.12）。名前とふだんのジョブだけを持ち、だれが参加するかは軽減表の枠（[`Plan::members`]）が決める。

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::job::{all_jobs, role_of};
use crate::plan::{Member, Plan, SlotRole, party_template};

/// 部屋のメンバー1人
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    /// 部屋の中の ID（まだ同期していなければ空）
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// ふだんのジョブ（「メンバー」のシートに書く文字。[`Member::job_label`]）
    #[serde(default)]
    pub job: String,
}

impl Person {
    pub fn of(m: &Member) -> Self {
        Self { id: m.person.clone(), name: m.name.clone(), job: m.job_label() }
    }

    /// だれも入っていない枠（「枠9」のまま、ロールも決まっていない）。部屋の人としては見せない
    pub fn is_blank(&self) -> bool {
        is_slot_number(&self.name) && self.job == Member::default().job_label()
    }

    /// ふだんのジョブとロール（名前も入れた枠の形。ID は空）。読めないジョブなら空き枠
    pub fn seat(&self) -> Member {
        let open = |role| Member { slot_role: role, ..Default::default() };
        let mut all = all_jobs().map(|j| Member::with_job("", "", j)).chain(SlotRole::ALL.map(|r| open(Some(r))));
        let seat = all.find(|m| m.job_label() == self.job).unwrap_or_else(|| open(None));
        Member { name: self.name.clone(), person: self.id.clone(), ..seat }
    }
}

impl Plan {
    /// 枠に入る人を、部屋のほかの人に替える（ジョブは [`Plan::set_member_job`] などで変える）。
    /// 前の人の最大 HP は消す（残すと、違う人の HP で倒れるかを見る）
    pub fn change_person(&mut self, member_id: &str, id: &str, name: &str) {
        if let Some(m) = self.members.iter_mut().find(|m| m.id == member_id) {
            (m.person, m.name, m.max_hp) = (id.to_string(), name.to_string(), None);
        }
    }

    /// 枠の ID を付け直す。`old` にいる人の枠はその ID、ほかは `old` にない新しい ID。
    /// 別のログで置き換えた枠が、たまたま同じ ID の、違う人の枠に重ならないように
    pub fn renew_members(&mut self, old: &Plan) {
        self.next_id = self.next_id.max(old.next_id);
        let mut ids: HashMap<String, String> = HashMap::new();
        for m in self.members.clone() {
            let same = old.members.iter().find(|o| !m.person.is_empty() && o.person == m.person).map(|o| o.id.clone());
            let id = same.unwrap_or_else(|| {
                loop {
                    let id = self.new_id("m");
                    if old.member(&id).is_none() && !ids.values().any(|x| *x == id) {
                        break id;
                    }
                }
            });
            ids.insert(m.id, id);
        }
        for m in &mut self.members {
            m.id.clone_from(&ids[&m.id]);
        }
        self.replace_member_ids(&|id| ids.get(id).cloned());
    }

    /// 取り込んだばかりのプランの、攻撃・割り当て・フェーズの ID を付け直す（取り込みは毎回 `e1` から数える）。
    /// 置き換える前のプランと同じ ID が残ると、同期が「同じ攻撃を直した」と読み、メンバーのメモが違う攻撃に付く。
    /// 呼ぶ前に、`id_salt` を取り込みごとに違うものにする（「元に戻す」で `next_id` が戻っても、前の取り込みと重ならないように）。
    /// コメントの付け先は直さない（取り込んだばかりのプランにはない）
    pub fn renew_items(&mut self) {
        for i in 0..self.events.len() {
            let new = self.new_id("e");
            let old = std::mem::replace(&mut self.events[i].id, new.clone());
            self.placements.iter_mut().filter(|p| p.event.as_ref() == Some(&old)).for_each(|p| p.event = Some(new.clone()));
        }
        for i in 0..self.placements.len() {
            self.placements[i].id = self.new_id("p");
        }
        for i in 0..self.phases.len() {
            self.phases[i].id = self.new_id("ph");
        }
    }

    /// 枠の名前を、入っている部屋の人の今の名前にそろえる。変えたら true。
    /// 枠に入っているのがだれかは ID で決まり、名前は部屋の人のもの（軽減表の枠の名前は、その写し）。
    /// まだ ID のない枠（同期する前に足した枠）は、同じ名前の人がいて、ほかの枠に入っていなければ、その人にする
    pub fn follow_people(&mut self, people: &[Person]) -> bool {
        let mut changed = false;
        for i in 0..self.members.len() {
            let m = &self.members[i];
            let free = |p: &&Person| !p.id.is_empty() && p.name == m.name && self.members.iter().all(|x| x.person != p.id);
            let found = if m.person.is_empty() { people.iter().find(free) } else { people.iter().find(|p| p.id == m.person) };
            let Some(p) = found.filter(|p| !p.name.is_empty() && (p.id != m.person || p.name != m.name)) else { continue };
            let m = &mut self.members[i];
            (m.person, m.name) = (p.id.clone(), p.name.clone());
            changed = true;
        }
        changed
    }

    /// 同期した結果 `done` で初めて人の ID が付いた枠に、同じ ID を付ける（同期に出したもの・そのあとに直したもの・覚えている操作は、
    /// ID のないままなので）。部屋のほかの人 `people` の名前になっている枠は、その人（交代）。
    /// 返すのは、`done` と違う名前の枠の人（人の ID, 枠の名前）
    pub fn give_ids(&mut self, done: &Plan, people: &[Person]) -> Vec<(String, String)> {
        let mut named = Vec::new();
        for i in 0..self.members.len() {
            let m = &self.members[i];
            let Some(d) = done.member(&m.id).filter(|d| m.person.is_empty() && !d.person.is_empty()) else { continue };
            let other = |p: &&Person| !p.id.is_empty() && p.name == m.name && self.members.iter().all(|x| x.person != p.id);
            let id = people.iter().find(other).map_or(&d.person, |p| &p.id).clone();
            if id == d.person && m.name != d.name && !m.name.is_empty() {
                named.push((id.clone(), m.name.clone()));
            }
            self.members[i].person = id;
        }
        named
    }

    /// `before` から、枠を1つ消したところか（攻撃も変わるのは、ログでの置き換え）。消した枠を返す
    pub fn removed_seat<'a>(&self, before: &'a Plan) -> Option<&'a Member> {
        let mut gone = before.members.iter().filter(|b| self.member(&b.id).is_none());
        let one = gone.next().filter(|_| gone.next().is_none() && before.members.len() == self.members.len() + 1)?;
        let events = |p: &Plan| p.events.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        (events(before) == events(self)).then_some(one)
    }

    /// 枠の人を、部屋から切り離す（ほかの部屋の人の ID が、この部屋の別の人を指さないように）
    pub fn forget_people(&mut self) {
        self.members.iter_mut().for_each(|m| m.person.clear());
    }
}

/// 部屋の人を、アプリで直した名前（人の ID → 名前。まだ同期していない）にする
pub fn with_names(people: &[Person], names: &BTreeMap<String, String>) -> Vec<Person> {
    let mut out = people.to_vec();
    for p in &mut out {
        if let Some(n) = names.get(&p.id) {
            p.name.clone_from(n);
        }
    }
    out
}

/// 名前の変わった人（`before` の名前, `now` の名前）
pub fn people_renames(before: &[Person], now: &[Person]) -> Vec<(String, String)> {
    let new = |p: &Person| now.iter().find(|n| n.id == p.id && !n.name.is_empty() && n.name != p.name).map(|n| n.name.clone());
    before.iter().filter(|p| !p.id.is_empty() && !p.name.is_empty()).filter_map(|p| Some((p.name.clone(), new(p)?))).collect()
}

/// アプリが自動で付けた枠の番号か（「枠9」）
fn is_slot_number(name: &str) -> bool {
    name.strip_prefix("枠").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// アプリが自動で付けた枠の名前か（ひな形の MT・H1 など、「枠9」）
pub fn is_slot_name(name: &str) -> bool {
    is_slot_number(name) || [4, 8].iter().any(|n| party_template(*n).iter().any(|t| t.0 == name))
}

fn put(m: &mut Member, seat: Member) {
    (m.person, m.name, m.job, m.slot_role) = (seat.person, seat.name, seat.job, seat.slot_role);
}

/// ロールだけの枠に入る人か
fn fits(slot: Option<SlotRole>, p: &Member) -> bool {
    use crate::job::Role;
    match (slot, p.role()) {
        (Some(SlotRole::Dps), role) => {
            p.slot_role == Some(SlotRole::Dps) || matches!(role, Some(Role::Melee | Role::Ranged | Role::Caster))
        }
        (Some(slot), role) => role.is_some() && slot.role() == role,
        (None, _) => false,
    }
}

/// 新しい空の軽減表（[`crate::blank_plan`]）の枠に、部屋のメンバーをロールの順に入れる。
/// 合う人のいない枠は、ひな形のまま残す（名前が部屋の人と重なるなら空き枠に）
pub fn seat_people(plan: &mut Plan, people: &[Person]) {
    let mut left: Vec<Member> = people.iter().filter(|p| !p.name.is_empty()).map(Person::seat).collect();
    let mut open = Vec::new();
    for (i, m) in plan.members.iter_mut().enumerate() {
        match left.iter().position(|p| fits(m.slot_role, p)) {
            Some(at) => put(m, left.remove(at)),
            None => open.push(i),
        }
    }
    unique_names(plan, &open, people);
}

/// ログから作った軽減表の枠を、同じジョブの部屋のメンバーの名前にする。いなければ、同じロールの残っている人に（ジョブはログのまま）
pub fn name_after_people(plan: &mut Plan, people: &[Person]) {
    let mut left: Vec<Member> = people.iter().filter(|p| !p.name.is_empty()).map(Person::seat).collect();
    let mut open: Vec<usize> = (0..plan.members.len()).collect();
    let same_job = |m: &Member, p: &Member| m.has_job() && m.job == p.job;
    let same_role = |m: &Member, p: &Member| role_of(&m.job).is_some() && m.role() == p.role();
    let any_dps = |m: &Member, p: &Member| fits(Some(SlotRole::Dps), m) && fits(Some(SlotRole::Dps), p);
    for same in [same_job, same_role, any_dps] {
        open.retain(|i| {
            let m = &mut plan.members[*i];
            let Some(at) = left.iter().position(|p| same(m, p)) else { return true };
            let p = left.remove(at);
            (m.person, m.name) = (p.person, p.name);
            false
        });
    }
    unique_names(plan, &open, people);
}

/// `open` 番目の枠の名前が、部屋の人やほかの枠と重なっていたら、重ならないものにする
fn unique_names(plan: &mut Plan, open: &[usize], people: &[Person]) {
    for i in open {
        let name = plan.members[*i].name.clone();
        let taken = |n: &str| people.iter().any(|p| p.name == n) || plan.members.iter().enumerate().any(|(k, m)| k != *i && m.name == n);
        if taken(&name) {
            let free = (1..).map(|n| format!("枠{n}")).find(|n| !taken(n)).unwrap_or(name);
            plan.members[*i].name = free;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::blank_plan;

    fn people(list: &[(&str, &str)]) -> Vec<Person> {
        list.iter().map(|(n, j)| Person { name: n.to_string(), job: j.to_string(), ..Default::default() }).collect()
    }

    fn seats(p: &Plan) -> Vec<(String, String)> {
        p.members.iter().map(|m| (m.name.clone(), m.job_label())).collect()
    }

    fn s(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn an_imported_plan_gets_ids_of_its_own() {
        let imported = || {
            let mut p = blank_plan(4, "7.0");
            p.add_event("攻撃", 10.0, crate::DamageType::Magic);
            p.add_placement("m1", "reprisal", 9.0);
            let id = p.new_id("ph");
            p.phases.push(crate::Phase { id, name: "P1".into(), start: 0.0, logged: None });
            p
        };
        let ids = |p: &Plan| [p.events[0].id.clone(), p.placements[0].id.clone(), p.phases[0].id.clone()];
        let (old, mut a, mut b) = (imported(), imported().with_id_salt("a"), imported().with_id_salt("b"));
        a.renew_items();
        b.renew_items();
        for (x, y) in [(&old, &a), (&old, &b), (&a, &b)] {
            assert!(ids(x).iter().all(|id| !ids(y).contains(id)), "{:?} {:?}", ids(x), ids(y));
        }
        assert_eq!((a.events[0].name.as_str(), a.placements[0].member_id.as_str()), ("攻撃", "m1"));
    }

    #[test]
    fn a_new_plan_is_filled_with_the_room_by_role() {
        let room =
            people(&[("あ", "白魔道士"), ("い", "ナイト"), ("う", "忍者"), ("え", "黒魔道士"), ("お", "戦士"), ("か", "DPS（未定）")]);
        let mut p = blank_plan(4, "7.0");
        seat_people(&mut p, &room);
        assert_eq!(seats(&p), s(&[("い", "ナイト"), ("あ", "白魔道士"), ("う", "忍者"), ("え", "黒魔道士")]));
        let mut p = blank_plan(8, "7.0");
        seat_people(&mut p, &room);
        assert_eq!(seats(&p)[..5], s(&[("い", "ナイト"), ("お", "戦士"), ("あ", "白魔道士"), ("H2", "ヒーラー（未定）"), ("う", "忍者")]));
        // 部屋にだれもいなければ、ひな形のまま
        let mut p = blank_plan(4, "7.0");
        seat_people(&mut p, &[]);
        assert_eq!(p.members, blank_plan(4, "7.0").members);
        // ひな形の名前が、部屋の別のロールの人と重なる
        let mut p = blank_plan(4, "7.0");
        seat_people(&mut p, &people(&[("H1", "ナイト")]));
        assert_eq!((p.members[0].name.as_str(), p.members[1].name.as_str()), ("H1", "枠1"));
    }

    #[test]
    fn a_log_takes_the_names_of_the_room() {
        let log = |jobs: &[(&str, &str)]| Plan {
            members: jobs.iter().enumerate().map(|(i, (n, j))| Member::with_job(format!("m{i}"), *n, *j)).collect(),
            ..Default::default()
        };
        let room = people(&[("あ", "ナイト"), ("い", "戦士"), ("う", "忍者"), ("え", "吟遊詩人")]);
        let mut p = log(&[("MT", "WAR"), ("ST", "PLD"), ("D1", "DRG"), ("D2", "BLM"), ("D3", "SMN")]);
        name_after_people(&mut p, &room);
        let names: Vec<&str> = p.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["い", "あ", "う", "え", "D3"]);
        assert_eq!(p.members[2].job, "DRG", "ジョブはログのまま");
        let mut p = log(&[("MT", "WAR")]);
        name_after_people(&mut p, &[]);
        assert_eq!(p.members[0].name, "MT");
    }

    #[test]
    fn every_label_reads_back() {
        for m in all_jobs().map(|j| Member::with_job("", "あ", j)).chain([Member { name: "あ".into(), ..Default::default() }]) {
            assert_eq!(Person::of(&m).seat(), m);
        }
    }
}
