//! 軽減（配置）と、一緒に動く攻撃との結び付き（docs/specs/links.md）。
//!
//! 配置は時刻で覚え、結び付き（`Placement::event`）は付けても付けなくてもよい。攻撃を動かす・配置を動かす・
//! 自動で結び付ける決まりは、すべてここにある。アプリもシートも、時刻をじかに書き換えずにここを使う。

use crate::plan::{BossEvent, Placement, Plan};
use crate::skill::{Skill, SkillBook};

/// 攻撃に重ねて置いたとみなす秒数（前後とも）
const OVERLAP: f32 = 1.0;
/// 攻撃に合わせて足すとき、攻撃の何秒前に置くか
pub const LEAD: f32 = 1.0;
/// 時刻を同じとみなす幅
const EPS: f32 = 0.05;

pub(crate) fn tenth(t: f32) -> f32 {
    (t * 10.0).round() / 10.0
}

/// 攻撃が `from` から `to` に動いたときの、結び付いた配置の時刻（動いていなければ、そのまま）
pub fn shifted(time: f32, from: f32, to: f32) -> f32 {
    if (to - from).abs() < EPS { time } else { tenth(time + to - from) }
}

/// 時刻 `t` に使ったスキルが、その攻撃に届くか（短いものも3秒は届くとみなす。1秒前から）。
/// オートアタックの区間は、どこかに届けばよい
pub(crate) fn reaches(skill: &Skill, t: f32, e: &BossEvent) -> bool {
    e.end() >= t - OVERLAP - EPS && e.time <= t + skill.duration.max(3.0)
}

impl Plan {
    /// `t` に重なる攻撃（前後1秒でいちばん近いもの）。同じ近さなら `keep`、なければ早いもの（どの PC でも同じ答えになるように）。
    /// オートアタックの区間は入れない（始まりのころに使ったものが、区間のためとは限らない。人が選んだときだけ結び付ける）
    fn overlapped(&self, t: f32, keep: Option<&str>) -> Option<&BossEvent> {
        let rank = |e: &&BossEvent| (((e.time - t).abs() * 100.0).round() as i64, keep != Some(e.id.as_str()));
        let near = self.events.iter().filter(|e| !e.is_autos() && (e.time - t).abs() <= OVERLAP + EPS);
        near.min_by(|a, b| rank(a).cmp(&rank(b)).then(a.time.total_cmp(&b.time)).then_with(|| a.id.cmp(&b.id)))
    }

    /// 時刻 `t` に置くとき、自動で結び付く攻撃の ID
    pub fn event_at(&self, t: f32) -> Option<String> {
        self.overlapped(t, None).map(|e| e.id.clone())
    }

    /// 結び付きを決めていない配置（この項目を持つ前に保存したもの、取り込んだもの）を、重なる攻撃に結び付ける
    pub fn link_overlapped<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            let link = self.placement(id).and_then(|p| self.event_at(p.time));
            if let Some(p) = self.placement_mut(id) {
                p.event = link;
            }
        }
    }

    /// なくなった攻撃への結び付きを外す
    pub fn clear_missing_links(&mut self) {
        let Plan { events, placements, .. } = self;
        for p in placements {
            p.event.take_if(|id| events.iter().all(|e| e.id != *id));
        }
    }

    /// 攻撃に合わせて足すスキルの時刻: 攻撃の1秒前。1秒以内に前の攻撃があれば、その直後（前の攻撃に使ったことにならないように）。
    /// オートアタックの区間は、前の攻撃に数えない。区間に合わせるときは、始まりちょうど（全体攻撃のすぐあとに始まることが多く、
    /// 前にずらすと、その攻撃にも使ったことになる）
    pub fn lead_time(&self, ev: &BossEvent) -> f32 {
        if ev.is_autos() {
            return ev.time;
        }
        let start = ev.time - LEAD;
        let before = self.events.iter().filter(|e| !e.is_autos()).map(|e| e.time).filter(|t| *t >= start - EPS && *t < ev.time - EPS);
        match before.reduce(f32::max) {
            Some(prev) => (((prev + EPS + 0.01) * 10.0).ceil() / 10.0).min(ev.time),
            None => tenth(start),
        }
    }

    /// 攻撃に合わせてスキルを足し、結び付ける。足した配置の ID を返す（攻撃がなければ None）
    pub fn add_placement_for(&mut self, member_id: &str, skill_id: &str, event_id: &str) -> Option<String> {
        let time = self.lead_time(self.event(event_id)?);
        let id = self.add_placement(member_id, skill_id, time);
        self.placement_mut(&id)?.event = Some(event_id.to_string());
        Some(id)
    }

    /// 攻撃を `time` に動かす。結び付けた配置だけが、同じだけ動く。動いたら true
    pub fn move_event(&mut self, event_id: &str, time: f32) -> bool {
        let Some(e) = self.event_mut(event_id) else { return false };
        let (old, time) = (e.time, tenth(time));
        if (time - old).abs() < EPS {
            return false;
        }
        e.time = time;
        for p in self.placements.iter_mut().filter(|p| p.event.as_deref() == Some(event_id)) {
            p.time = shifted(p.time, old, time);
        }
        self.sort();
        true
    }

    /// 配置だけを `time` に動かし、結び付きを決め直す。動いたら true
    pub fn move_placement(&mut self, book: &SkillBook, id: &str, time: f32) -> bool {
        let time = tenth(time);
        let Some(p) = self.placement_mut(id).filter(|p| (p.time - time).abs() >= EPS) else { return false };
        p.time = time;
        self.settle_link(book, id);
        true
    }

    /// 配置を動かし終えたときの結び付き: 攻撃に重なればその攻撃。重ならなければ、効果がまだ届くなら今のまま、届かなければ外す
    pub fn settle_link(&mut self, book: &SkillBook, id: &str) {
        let Some(p) = self.placement(id) else { return };
        let kept =
            || p.event.as_deref().and_then(|e| self.event(e)).filter(|e| book.get(&p.skill_id).is_some_and(|s| reaches(s, p.time, e)));
        let link = self.overlapped(p.time, p.event.as_deref()).or_else(kept).map(|e| e.id.clone());
        if let Some(p) = self.placement_mut(id) {
            p.event = link;
        }
    }

    /// その配置に結び付けられる攻撃（効果の届くもの。今の結び付きは、届かなくても入れる）。時刻順
    pub fn linkable<'a>(&'a self, book: &SkillBook, p: &Placement) -> Vec<&'a BossEvent> {
        let near = |e: &&BossEvent| p.event.as_ref() == Some(&e.id) || book.get(&p.skill_id).is_some_and(|s| reaches(s, p.time, e));
        self.events.iter().filter(near).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{DamageType, Member};

    /// 小技 1:35・大技 1:45 と、ナイト
    fn plan() -> (Plan, String, String) {
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        let small = p.add_event("小技", 95.0, DamageType::Magic);
        let big = p.add_event("大技", 105.0, DamageType::Magic);
        p.event_mut(&big).unwrap().raidwide = true;
        (p, small, big)
    }

    fn state(p: &Plan, id: &str) -> (f32, Option<String>) {
        p.placement(id).map(|x| (x.time, x.event.clone())).unwrap()
    }

    #[test]
    fn only_linked_skills_follow_the_attack() {
        let (mut p, small, big) = plan();
        let free = p.add_placement("m1", "reprisal", 97.0);
        let on = p.add_placement("m1", "rampart", 94.0);
        assert_eq!((state(&p, &free).1, state(&p, &on).1), (None, Some(small.clone())), "自動で付くのは、前後1秒に置いたものだけ");
        assert!(p.move_event(&small, 85.0));
        assert_eq!((state(&p, &free).0, state(&p, &on).0), (97.0, 84.0));
        assert!(!p.move_event(&small, 85.0));
        // 離れていても、結び付けてあれば動く
        p.placement_mut(&free).unwrap().event = Some(big.clone());
        p.move_event(&big, 110.5);
        assert_eq!(state(&p, &free), (102.5, Some(big.clone())));
        // 攻撃を消すと、時刻はそのままで結び付きだけ外れる
        p.remove_event(&big);
        assert_eq!(state(&p, &free), (102.5, None));
    }

    #[test]
    fn moving_a_skill_settles_its_link() {
        let book = SkillBook::bundled();
        let (mut p, small, big) = plan();
        let id = p.add_placement("m1", "reprisal", 94.0);
        // 効果（15秒）がまだ届く
        p.move_placement(&book, &id, 90.0);
        assert_eq!(state(&p, &id), (90.0, Some(small.clone())));
        // 届かない
        p.move_placement(&book, &id, 60.0);
        assert_eq!(state(&p, &id).1, None);
        // 何にも重ならなければ、付かないまま
        p.move_placement(&book, &id, 91.0);
        assert_eq!(state(&p, &id).1, None);
        // 別の攻撃に重なれば、そちらへ
        p.move_placement(&book, &id, 95.0);
        assert_eq!(state(&p, &id).1, Some(small));
        p.move_placement(&book, &id, 104.0);
        assert_eq!(state(&p, &id).1, Some(big));
        // 外してあるものは、動かさなければ外れたまま
        p.placement_mut(&id).unwrap().event = None;
        assert!(!p.move_placement(&book, &id, 104.0));
        assert_eq!(state(&p, &id).1, None);
    }

    /// オートアタックの区間: 重ねて置いても付かない。選べば結び付き、どこかに届くあいだ残る
    #[test]
    fn autos_are_linked_only_by_choice() {
        let book = SkillBook::bundled();
        let (mut p, small, _) = plan();
        let run = p.add_event(crate::AUTO_ATTACK, 95.5, DamageType::Physical);
        p.event_mut(&run).unwrap().autos = Some(crate::Autos { secs: 40.0, count: 12 });
        assert_eq!(p.event_at(95.5), Some(small.clone()));
        assert_eq!(p.event_at(96.4), None);
        assert_eq!(p.lead_time(p.event(&small).unwrap()), 94.0);
        let id = p.add_placement("m1", "rampart", 120.0);
        assert_eq!(state(&p, &id).1, None);
        assert!(p.linkable(&book, p.placement(&id).unwrap()).iter().any(|e| e.id == run));
        p.placement_mut(&id).unwrap().event = Some(run.clone());
        p.move_placement(&book, &id, 130.0);
        assert_eq!(state(&p, &id).1, Some(run.clone()));
        p.move_event(&run, 90.5);
        assert_eq!(state(&p, &id).0, 125.0);
        p.move_placement(&book, &id, 140.0);
        assert_eq!(state(&p, &id).1, None);
    }

    #[test]
    fn skills_for_an_attack_start_after_the_one_just_before() {
        let (mut p, _, big) = plan();
        assert_eq!(p.lead_time(p.event(&big).unwrap()), 104.0);
        for (prev, lead) in [(104.0, 104.1), (104.5, 104.6), (103.9, 104.0), (105.0, 104.1)] {
            p.add_event("直前", prev, DamageType::Magic);
            assert_eq!(p.lead_time(p.event(&big).unwrap()), if prev == 103.9 || prev == 105.0 { 104.6 } else { lead }, "{prev}");
        }
        let id = p.add_placement_for("m1", "reprisal", &big).unwrap();
        assert_eq!(state(&p, &id), (104.6, Some(big)));
        assert!(p.add_placement_for("m1", "reprisal", "なし").is_none());
    }

    /// 結び付きを持つ前の保存ファイルは、読むときに前後1秒の決まりで付ける。「なし」と決めたものは、なしのまま
    #[test]
    fn files_without_links_get_them_on_load() {
        let (mut p, small, _) = plan();
        let near = p.add_placement("m1", "rampart", 94.0);
        let far = p.add_placement("m1", "reprisal", 97.0);
        let cleared = p.add_placement("m1", "pld_divine_veil", 95.0);
        p.placement_mut(&cleared).unwrap().event = None;
        let back = Plan::from_json(&p.to_json()).unwrap();
        assert_eq!(back.placements, p.placements);
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json()).unwrap();
        for x in v["placements"].as_array_mut().unwrap() {
            x.as_object_mut().unwrap().remove("event");
        }
        let old = Plan::from_json(&v.to_string()).unwrap();
        assert_eq!([&near, &far, &cleared].map(|id| state(&old, id).1), [Some(small.clone()), None, Some(small)]);
    }
}
