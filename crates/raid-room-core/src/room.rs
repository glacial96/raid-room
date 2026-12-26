//! 部屋のメンバー（docs/specs/sheet-sync.md の 5.12）。名前とふだんのジョブだけを持ち、だれが参加するかは軽減表の枠（[`Plan::members`]）が決める。

use serde::{Deserialize, Serialize};

use crate::job::{all_jobs, role_of};
use crate::plan::{Member, Plan, SlotRole};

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
        Self { id: String::new(), name: m.name.clone(), job: m.job_label() }
    }

    /// ふだんのジョブとロール（名前も入れた枠の形。ID は空）。読めないジョブなら空き枠
    pub fn seat(&self) -> Member {
        let open = |role| Member { slot_role: role, ..Default::default() };
        let mut all = all_jobs().map(|j| Member::with_job("", "", j)).chain(SlotRole::ALL.map(|r| open(Some(r))));
        let seat = all.find(|m| m.job_label() == self.job).unwrap_or_else(|| open(None));
        Member { name: self.name.clone(), ..seat }
    }
}

fn put(m: &mut Member, seat: Member) {
    (m.name, m.job, m.slot_role) = (seat.name, seat.job, seat.slot_role);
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
    let same: [&dyn Fn(&Member, &Member) -> bool; 3] = [&same_job, &same_role, &any_dps];
    for same in same {
        open.retain(|i| {
            let m = &mut plan.members[*i];
            let Some(at) = left.iter().position(|p| same(m, p)) else { return true };
            m.name = left.remove(at).name;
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
