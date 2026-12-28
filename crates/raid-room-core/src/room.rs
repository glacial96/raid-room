//! 部屋のメンバー（docs/specs/sheet-sync.md の 5.12）。名前と、出すことのあるジョブ。だれがどのジョブかを見るためと、
//! 日程の出欠のためのもので、軽減表の枠（[`Plan::members`]）とは結び付けない。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::job::job_named;
use crate::plan::Plan;

/// 1人が持てるジョブの数（メインとサブ）
pub const MAX_JOBS: usize = 3;

/// 部屋のメンバー1人
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    /// 部屋の中の ID
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// メインのジョブの名前（「忍者」。「メンバー」のシートに書く文字）。決めていなければ空
    #[serde(default)]
    pub job: String,
    /// ほかに出すことのあるジョブ（書き方は `job` と同じ）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subs: Vec<String>,
}

impl Person {
    /// ジョブ（メイン、サブの順。決めていないものは除く）
    pub fn jobs(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.job).chain(&self.subs).filter(|j| job_named(j).is_some())
    }

    /// ジョブを足す・外す。最初のものがメイン。[`MAX_JOBS`] を超えるなら変えずに false
    pub fn toggle_job(&mut self, label: &str) -> bool {
        let mut jobs: Vec<String> = self.jobs().cloned().collect();
        match jobs.iter().position(|j| j == label) {
            Some(i) => {
                jobs.remove(i);
            }
            None if jobs.len() >= MAX_JOBS => return false,
            None => jobs.push(label.to_string()),
        }
        self.set_jobs(jobs);
        true
    }

    /// 持っているジョブを、メインにする
    pub fn make_main(&mut self, label: &str) {
        let mut jobs: Vec<String> = self.jobs().cloned().collect();
        if let Some(i) = jobs.iter().position(|j| j == label) {
            jobs[..=i].rotate_right(1);
            self.set_jobs(jobs);
        }
    }

    pub fn set_jobs(&mut self, jobs: Vec<String>) {
        let mut jobs = jobs.into_iter();
        self.job = jobs.next().unwrap_or_default();
        self.subs = jobs.collect();
    }
}

/// 前の版で、ジョブを決めていない人の欄に書いていた文字か（「空き」「タンク（未定）」）
pub fn is_undecided(job: &str) -> bool {
    job == "空き" || job.ends_with("（未定）")
}

/// 前の版の形のメンバーを、今の形にする。決めていないジョブは空にし、だれも入っていなかった枠（「MT」「枠9」のまま）は除く
pub fn people_from_older(people: Vec<Person>) -> Vec<Person> {
    let mut out = people;
    out.retain(|p| !(is_undecided(&p.job) && is_slot_name(&p.name)));
    out.iter_mut().filter(|p| is_undecided(&p.job)).for_each(|p| p.job.clear());
    out
}

impl Plan {
    /// 枠の ID を付け直す。`old` に同じジョブの枠があればその ID、ほかは `old` にない新しい ID。
    /// 別のログで置き換えた枠が、たまたま同じ ID の、違うジョブの枠に重ならないように
    pub fn renew_members(&mut self, old: &Plan) {
        self.next_id = self.next_id.max(old.next_id);
        let mut ids: HashMap<String, String> = HashMap::new();
        for m in self.members.clone() {
            let same =
                old.members.iter().find(|o| o.has_job() && o.job == m.job && !ids.values().any(|x| *x == o.id)).map(|o| o.id.clone());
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
}

/// 名前の変わった人（`before` の名前, `now` の名前）
pub fn people_renames(before: &[Person], now: &[Person]) -> Vec<(String, String)> {
    let new = |p: &Person| now.iter().find(|n| n.id == p.id && !n.name.is_empty() && n.name != p.name).map(|n| n.name.clone());
    before.iter().filter(|p| !p.id.is_empty() && !p.name.is_empty()).filter_map(|p| Some((p.name.clone(), new(p)?))).collect()
}

/// 前の版が、だれも入っていない枠に付けていた名前か（「MT」「D3」「枠9」）
pub fn is_slot_name(name: &str) -> bool {
    let numbered = |rest: &str| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    ["MT", "ST", "H1", "H2", "D1", "D2", "D3", "D4"].contains(&name) || name.strip_prefix("枠").is_some_and(numbered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Member, blank_plan};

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
    fn seats_keep_their_id_by_job() {
        let plan = |jobs: &[&str]| Plan {
            members: jobs.iter().enumerate().map(|(i, j)| Member::with_job(format!("m{}", i + 1), "", *j)).collect(),
            next_id: jobs.len() as u64,
            ..Default::default()
        };
        let old = plan(&["PLD", "NIN", "NIN"]);
        let mut new = plan(&["NIN", "WHM", "NIN", "NIN"]);
        new.add_placement("m2", "reprisal", 1.0);
        new.renew_members(&old);
        let ids: Vec<&str> = new.members.iter().map(|m| m.id.as_str()).collect();
        assert_eq!((ids[0], ids[2]), ("m2", "m3"));
        assert!(old.member(ids[1]).is_none() && old.member(ids[3]).is_none() && ids[1] != ids[3]);
        assert_eq!(new.placements[0].member_id, ids[1]);
    }

    #[test]
    fn jobs_of_a_person() {
        let mut p = Person { name: "あ".into(), ..Default::default() };
        for j in ["赤魔道士", "黒魔道士", "忍者"] {
            assert!(p.toggle_job(j));
        }
        assert!(!p.toggle_job("召喚士"), "3つまで");
        p.make_main("黒魔道士");
        assert_eq!(p.jobs().collect::<Vec<_>>(), ["黒魔道士", "赤魔道士", "忍者"]);
        p.toggle_job("黒魔道士");
        assert_eq!((p.job.as_str(), p.subs.len()), ("赤魔道士", 1));
    }
}
