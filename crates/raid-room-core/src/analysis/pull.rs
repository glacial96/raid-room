//! 練習の1回ぶんのログを、軽減表と同じ形で見られるようにする（docs/specs/live-review.md）。

use super::review::match_events;
use super::*;

/// 1回ぶんのログを、軽減表の形にしたもの
#[derive(Debug, Clone, Default)]
pub struct PullView {
    /// ログの攻撃と、実際の使用。比べたときは、メンバーの名前と並び、攻撃の区分（全体・T強）を予定に合わせてある
    pub plan: Plan,
    /// 倒れていた間
    pub downs: Vec<Down>,
    /// 戦闘の終わり（秒）。分からなければ、最後の攻撃か使用の時刻
    pub end: f32,
    /// 予定と比べたか
    pub compared: bool,
    /// 結び付いたメンバー（ログの ID, 予定の ID）。比べたときだけ
    pub members: Vec<(String, String)>,
    /// 比べたとき、ログに同じジョブの人がいなかったメンバー（予定の ID）
    pub unmatched_members: Vec<String>,
    /// 結び付いた予定の攻撃（ログの全体攻撃・T強の ID から）。比べたときだけ
    pub planned: HashMap<String, PlannedAttack>,
    /// 予定とのずれ（時刻順）
    pub slips: Vec<Slip>,
}

/// 予定の同じ攻撃
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedAttack {
    /// 予定の攻撃の ID
    pub event: String,
    /// 予定の軽減率（`event_coverage`）
    pub coverage: f32,
}

/// 予定では効くはずだった攻撃に、効いていなかった軽減
#[derive(Debug, Clone, PartialEq)]
pub struct Slip {
    /// ログのメンバーと攻撃の ID
    pub member_id: String,
    pub event_id: String,
    pub skill_id: String,
    /// ログの時刻。使っていれば使った時刻、使っていなければ使うはずだった時刻
    pub time: f32,
    /// 早い・遅いなどで効かなかった使用（ログの配置の ID）。使っていなければ None
    pub used: Option<String>,
    pub kind: DeviationKind,
}

impl PullView {
    /// 攻撃を受けた人ごとの HP の判定。そのとき倒れていた人は受けていないので除く
    pub fn survival(&self, book: &SkillBook, ev: &BossEvent) -> Vec<Survival> {
        let mut rows = survival(&self.plan, book, ev);
        rows.retain(|s| !self.downs.iter().any(|d| d.member_id == s.member_id && down_at(d, ev.time)));
        rows
    }
}

/// その時刻に来た攻撃を受けられないか（倒れた時刻ちょうどは、その攻撃で倒れたもの）
fn down_at(d: &Down, t: f32) -> bool {
    d.from < t && d.to.is_none_or(|to| t < to)
}

/// 効果が切れたあとの使用などを、予定の使用と結ぶ幅（秒）
const NEAR_SEC: f32 = 10.0;

fn strong(e: &BossEvent) -> bool {
    e.raidwide || e.tankbuster
}

/// 予定と比べるもの（回復・バフは比べない）
fn mitigates(s: &crate::skill::Skill) -> bool {
    matches!(s.kind, Kind::Mit | Kind::Barrier | Kind::Invuln) && s.duration > 0.0
}

fn covers(from: f32, s: &crate::skill::Skill, t: f32) -> bool {
    from <= t + EPS && t < from + s.duration + APPLY_DELAY
}

/// ログの攻撃と、名前と時刻で結べた予定の攻撃（ログの並び順）。
/// 倒れた人が多い回は、ログだけでは全体攻撃と分からないので、結べた攻撃の区分は予定に合わせる
fn linked_events<'a>(plan: &'a Plan, log: &Plan) -> Vec<(BossEvent, Option<&'a BossEvent>)> {
    let pairs = match_events(plan, log);
    let link = |(i, e): (usize, &BossEvent)| {
        let mut e = e.clone();
        let planned = pairs.iter().find(|p| p.0 == i).map(|p| &plan.events[p.1]);
        if let Some(p) = planned.filter(|p| strong(p)) {
            (e.raidwide, e.tankbuster) = (p.raidwide, p.tankbuster);
        }
        (e, planned)
    };
    log.events.iter().enumerate().map(link).collect()
}

/// ログがプランと同じボスのものか。全体攻撃・T強の少ない方の半分以上が、名前と時刻で結べるか
/// （どちらかが途中までのことがある。途中で終わったログ、前半だけ組んだプラン）。
/// 全体攻撃・T強が来る前に終わったログや、攻撃を並べていないプランでは分からないので None
pub fn same_boss(plan: &Plan, log: &Plan) -> Option<bool> {
    let attacks: Vec<_> = linked_events(plan, log).into_iter().filter(|(e, _)| strong(e)).collect();
    let matched = attacks.iter().filter(|(_, p)| p.is_some()).count();
    let fewer = attacks.len().min(plan.events.iter().filter(|e| strong(e)).count());
    (fewer > 0).then_some(matched * 2 >= fewer)
}

/// `from` の攻撃 `id` と同じ、`to`（同じボスのほかの回）の攻撃。そこまで進んでいなければ None
pub fn same_attack<'a>(from: &Plan, id: &str, to: &'a Plan) -> Option<&'a BossEvent> {
    let i = from.events.iter().position(|e| e.id == id)?;
    match_events(from, to).into_iter().find(|p| p.1 == i).map(|p| &to.events[p.0])
}

/// 倒れた人が多いと、受けた人数だけでは全体攻撃と分からない（取り込みは8人なら6人以上で決める）。ログだけで読み取れる分を補う:
/// 倒れている人がいるあいだに、起きている全員（4人以上）が受けたものと、ほかの場面で全体攻撃だった同じ名前の攻撃で、起きている人の多く（2人まで漏れてよい）が受けたもの
fn with_late_raidwides(log: &Plan, downs: &[Down]) -> Plan {
    let mut out = log.clone();
    for e in out.events.iter_mut().filter(|e| !strong(e) && !e.is_autos()) {
        let down = |m: &&Member| downs.iter().any(|d| d.member_id == m.id && down_at(d, e.time));
        let up = log.members.len() - log.members.iter().filter(down).count();
        // 全員が起きていれば、取り込みの判断のとおり
        if up == log.members.len() {
            continue;
        }
        let hits = e.hits.unwrap_or(0) as usize;
        let known = log.events.iter().any(|o| o.raidwide && o.name == e.name);
        e.raidwide = (hits >= 4 && hits >= up) || (known && hits > 0 && hits + 2 >= up);
    }
    out
}

/// ログを予定と比べられるか。違うボスや、ほかのパーティのプランと比べて、間違った「使わなかった」を出さないため。
/// 同じボスで、プランの人（空き枠を除く）の半分以上がログにいるとき
pub fn comparable(plan: &Plan, pull: &Pull) -> bool {
    let log = with_late_raidwides(&pull.plan, &pull.downs);
    let matched = match_members(plan, &log).len();
    let seats = plan.members.iter().filter(|m| m.has_job() || m.slot_role.is_some()).count().min(log.members.len());
    same_boss(plan, &log) == Some(true) && matched > 0 && matched * 2 >= seats
}

/// ログ（`log_book` はログのパッチの定義）を軽減表の形にする。ログだけで作れる。
/// `planned`（予定とその定義）を渡すと、予定との違いを足す。比べられるかは先に `comparable` で確かめる
pub fn pull_view(planned: Option<(&Plan, &SkillBook)>, pull: &Pull, log_book: &SkillBook) -> PullView {
    let mut log = with_late_raidwides(&pull.plan, &pull.downs);
    let end = pull.end.max(log.end_time());
    let Some((plan, book)) = planned else {
        return PullView { plan: log, downs: pull.downs.clone(), end, ..Default::default() };
    };
    let pairs = match_members(plan, &log);
    let links = linked_events(plan, &log);
    log.events = links.iter().map(|(e, _)| e.clone()).collect();
    let planned = links
        .iter()
        .filter(|(e, _)| strong(e))
        .filter_map(|(e, p)| {
            // だれが受けるか決めていない予定は、ログで受けた人の値で比べる（別のタンクの値と比べないように）
            let mut p = (*p)?.clone();
            if plan.takers(&p).is_none() {
                p.takers = replace::to_plan_members(&pairs, &e.takers);
            }
            Some((e.id.clone(), PlannedAttack { coverage: event_coverage(plan, book, &p).0, event: p.id }))
        })
        .collect();
    let slips = slips((plan, book), pull, &log, log_book, &links, &pairs);

    // 軽減表と見比べられるように、名前と並びは予定のものにする。予定にいない人は後ろ
    let seat = |id: &str| pairs.iter().find(|(_, l)| l == id).and_then(|(p, _)| plan.members.iter().position(|m| m.id == *p));
    for m in &mut log.members {
        if let Some(i) = seat(&m.id) {
            m.name = plan.members[i].name.clone();
        }
    }
    log.members.sort_by_key(|m| seat(&m.id).unwrap_or(usize::MAX));
    let unmatched_members = plan.members.iter().filter(|m| !pairs.iter().any(|(p, _)| *p == m.id)).map(|m| m.id.clone()).collect();
    PullView {
        plan: log,
        downs: pull.downs.clone(),
        end,
        compared: true,
        members: pairs.into_iter().map(|(p, l)| (l, p)).collect(),
        unmatched_members,
        planned,
        slips,
    }
}

/// 予定の使用のうち、予定で最初に受ける攻撃に効いていなかったもの
fn slips(
    (plan, book): (&Plan, &SkillBook),
    pull: &Pull,
    log: &Plan,
    log_book: &SkillBook,
    links: &[(BossEvent, Option<&BossEvent>)],
    pairs: &[(String, String)],
) -> Vec<Slip> {
    let review = compare_pull(plan, pull);
    let mut out = Vec::new();
    for p in &plan.placements {
        let Some(s) = book.get(&p.skill_id).filter(|s| mitigates(s)) else { continue };
        let Some((_, member)) = pairs.iter().find(|(m, _)| *m == p.member_id) else { continue };
        // 予定で最初に受ける全体攻撃・T強。ログがそこまで進んでいなければ、分からないので何も出さない
        let first = plan.events.iter().filter(|e| strong(e) && covers(p.time, s, e.time)).min_by(|a, b| a.time.total_cmp(&b.time));
        let Some(first) = first else { continue };
        let Some((hit, _)) = links.iter().find(|(e, l)| strong(e) && l.is_some_and(|l| l.id == first.id)) else { continue };
        let uses = || log.placements.iter().filter(|a| a.member_id == *member && a.skill_id == s.id);
        if uses().any(|a| covers(a.time, log_book.get(&s.id).unwrap_or(s), hit.time)) {
            continue;
        }
        // 予定の時間軸の時刻を、この攻撃でのずれを足してログの時刻に直す
        let to_log = |t: f32| t - first.time + hit.time;
        let near =
            |t: f32| uses().min_by(|a, b| (a.time - t).abs().total_cmp(&(b.time - t).abs())).filter(|a| (a.time - t).abs() <= NEAR_SEC);
        let due = to_log(p.time);
        let (used, kind) = match review.deviations.iter().find(|d| d.placement_id.as_ref() == Some(&p.id)) {
            Some(d) => (d.actual.and_then(|t| near(to_log(t))), d.kind.clone()),
            // ずれは小さくても、攻撃に間に合わなかったもの
            None => match near(due) {
                Some(a) if a.time > due => (Some(a), DeviationKind::Late(a.time - due)),
                Some(a) => (Some(a), DeviationKind::Early(due - a.time)),
                None => (None, DeviationKind::Missing),
            },
        };
        out.push(Slip {
            member_id: member.clone(),
            event_id: hit.id.clone(),
            skill_id: s.id.clone(),
            time: used.map_or(due, |a| a.time),
            used: used.map(|a| a.id.clone()),
            kind,
        });
    }
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attack(p: &mut Plan, name: &str, t: f32, raidwide: bool) -> String {
        let id = p.add_event(name, t, DamageType::Magic);
        p.event_mut(&id).expect("足した攻撃").raidwide = raidwide;
        id
    }

    #[test]
    fn another_boss_is_told_apart() {
        let mut plan = party("m", "MT");
        attack(&mut plan, "全体攻撃", 20.0, true);
        attack(&mut plan, "強攻撃", 60.0, true);
        let mut log = party("a", "A");
        assert_eq!(same_boss(&plan, &log), None, "攻撃が来る前に終わったログでは分からない");
        attack(&mut log, "全体攻撃", 21.0, true);
        attack(&mut log, "追加の攻撃", 40.0, true);
        assert_eq!(same_boss(&plan, &log), Some(true), "半分が合えば同じボス");
        for t in [80.0, 100.0, 120.0] {
            attack(&mut log, "続きの攻撃", t, true);
        }
        assert_eq!(same_boss(&plan, &log), Some(true), "プランが前半だけでも同じボス");
        log.events[0].name = "別の攻撃".into();
        assert_eq!(same_boss(&plan, &log), Some(false));
        assert_eq!(same_boss(&party("m", "MT"), &log), None, "攻撃のないプランでは分からない");
    }

    /// 予定でだれが受けるか決めていない T強は、ログで受けた人の予定の値と比べる
    #[test]
    fn a_buster_is_compared_on_the_tank_who_took_it() {
        let book = SkillBook::bundled();
        let party = |prefix: &str| {
            let members = vec![Member::with_job(format!("{prefix}1"), "MT", "PLD"), Member::with_job(format!("{prefix}2"), "ST", "WAR")];
            let mut p = Plan { members, ..Default::default() };
            let id = attack(&mut p, "強攻撃", 60.0, false);
            p.event_mut(&id).expect("足した攻撃").tankbuster = true;
            p
        };
        let (mut plan, mut log) = (party("m"), party("x"));
        plan.add_placement("m1", "rampart", 58.0);
        log.events[0].takers = vec!["x2".into()];
        let planned = |plan: &Plan| {
            let v = pull_view(Some((plan, &book)), &Pull { plan: log.clone(), ..Default::default() }, &book);
            v.planned[&v.plan.events[0].id].coverage
        };
        assert_eq!(planned(&plan), 0.0, "MT のランパートとは比べない");
        plan.events[0].takers = vec!["m1".into()];
        assert!(planned(&plan) > 0.1, "予定で決めてあれば、その人の値");
    }

    #[test]
    fn only_a_plan_of_this_party_and_boss_is_comparable() {
        let mut plan = party("m", "MT");
        let mut log = party("x", "キャラ");
        attack(&mut plan, "一", 20.0, true);
        for (n, t) in [("一", 20.0), ("二", 60.0), ("三", 100.0), ("四", 140.0)] {
            attack(&mut log, n, t, true);
        }
        let ok = |plan: &Plan, log: &Plan| comparable(plan, &Pull { plan: log.clone(), ..Default::default() });
        assert!(ok(&plan, &log), "前半だけ組んだプランでも比べる");
        plan.members.push(Member::default());
        plan.members.push(Member::default());
        assert!(ok(&plan, &log), "空き枠は数えない");
        plan.members.truncate(2);
        for (i, job) in ["SCH", "NIN", "BLM"].into_iter().enumerate() {
            plan.members.push(Member::with_job(format!("p{i}"), job, job));
            log.members.push(Member::with_job(format!("l{i}"), format!("別{i}"), "DRG"));
        }
        assert!(!ok(&plan, &log), "5人のうち2人しか合わないのは、ほかのパーティのプラン");
    }

    #[test]
    fn the_same_attack_is_found_in_another_pull() {
        let (mut a, mut b) = (party("a", "A"), party("b", "B"));
        for t in [20.0, 60.0, 100.0] {
            attack(&mut a, "全体攻撃", t, true);
        }
        for t in [21.0, 62.0] {
            attack(&mut b, "全体攻撃", t, true);
        }
        let time = |i: usize| same_attack(&a, &a.events[i].id, &b).map(|e| e.time);
        assert_eq!((time(0), time(1), time(2)), (Some(21.0), Some(62.0), None), "3つ目は、そこまで進んでいない");
    }

    #[test]
    fn people_already_down_do_not_take_the_attack() {
        let book = SkillBook::bundled();
        let mut log = party("x", "キャラ");
        log.members.iter_mut().for_each(|m| m.max_hp = Some(100_000));
        let id = attack(&mut log, "一", 60.0, true);
        log.event_mut(&id).expect("足した攻撃").max_damage = Some(150_000);
        let rows = |from: f32, to: Option<f32>| {
            let v = PullView { plan: log.clone(), downs: vec![Down { member_id: "x1".into(), from, to }], ..Default::default() };
            v.survival(&book, &log.events[0]).len()
        };
        assert_eq!(rows(50.0, None), 1);
        assert_eq!(rows(50.0, Some(55.0)), 2, "起きてから受けた");
        assert_eq!(rows(60.0, None), 2, "この攻撃で倒れた");
    }

    fn party(id: &str, name: &str) -> Plan {
        let mut p = Plan::default();
        p.members.push(Member::with_job(format!("{id}1"), name, "PLD"));
        p.members.push(Member::with_job(format!("{id}2"), format!("{name}2"), "WHM"));
        p
    }

    fn view(plan: &Plan, log: Plan, downs: Vec<Down>) -> PullView {
        let book = SkillBook::bundled();
        let pull = Pull { plan: log, downs, end: 0.0 };
        pull_view(comparable(plan, &pull).then_some((plan, &book)), &pull, &book)
    }

    #[test]
    fn a_log_of_another_boss_is_shown_as_it_is() {
        let mut log = party("x", "キャラ");
        for (n, t) in [("一", 20.0), ("二", 24.0)] {
            attack(&mut log, n, t, true);
        }
        log.add_placement("x1", "reprisal", 18.0);
        // 予定に攻撃がない（違うボス）ので、比べない
        let v = view(&party("m", "MT"), log.clone(), vec![]);
        assert!(!v.compared && v.slips.is_empty() && v.planned.is_empty() && v.members.is_empty() && v.unmatched_members.is_empty());
        assert_eq!(v.plan.placements, log.placements, "使ったものはそのまま");
    }

    #[test]
    fn raidwides_are_found_without_a_plan_even_when_people_are_down() {
        let mut log = Plan::default();
        for i in 1..=8 {
            log.members.push(Member::with_job(format!("x{i}"), format!("キャラ{i}"), "WHM"));
        }
        for (n, t, hits, raidwide) in
            [("一", 20.0, 8, true), ("一", 60.0, 3, false), ("二", 61.0, 5, false), ("三", 62.0, 2, false), ("四", 63.0, 4, false)]
        {
            let id = attack(&mut log, n, t, raidwide);
            log.event_mut(&id).expect("足した攻撃").hits = Some(hits);
        }
        let downs = (1..=3).map(|i| Down { member_id: format!("x{i}"), from: 50.0, to: None }).collect();
        let v = pull_view(None, &Pull { plan: log, downs, end: 0.0 }, &SkillBook::bundled());
        let names: Vec<&str> = v.plan.events.iter().filter(|e| e.raidwide).map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["一", "一", "二"], "起きている5人のうち: 名前を知っている攻撃は3人、知らない攻撃は全員");
    }

    #[test]
    fn planned_uses_that_did_not_cover_their_attack_are_slips() {
        let mut plan = party("m", "MT");
        for (n, t) in [("一", 20.0), ("二", 100.0), ("三", 200.0), ("四", 300.0)] {
            attack(&mut plan, n, t, true);
            plan.add_placement("m1", "reprisal", t - 1.0);
        }
        let mut log = party("x", "キャラ");
        // 1つ目は予定どおり、2つ目は 1.5 秒遅れて間に合わず、3つ目は使わず、4つ目までは進んでいない。
        // 3つ目は倒れた人が多く、ログだけでは全体攻撃と分からない
        attack(&mut log, "一", 20.0, true);
        let second = attack(&mut log, "二", 103.0, true);
        let third = attack(&mut log, "三", 203.0, false);
        log.add_placement("x1", "reprisal", 19.0);
        let late = log.add_placement("x1", "reprisal", 103.5);
        let v = view(&plan, log, vec![]);
        assert!(v.compared && v.unmatched_members.is_empty());
        let slip = |event: &str, time: f32, used: Option<String>, kind| Slip {
            member_id: "x1".into(),
            event_id: event.into(),
            skill_id: "reprisal".into(),
            time,
            used,
            kind,
        };
        assert_eq!(
            v.slips,
            vec![
                slip(&second, 103.5, Some(late), DeviationKind::Late(1.5)),
                slip(&third, 202.0, None, DeviationKind::Missing), // 時刻はログのもの
            ]
        );
        assert!(v.plan.event(&third).expect("三").raidwide, "区分は予定のもの");
        assert!(v.planned[&second].coverage > 0.09);
    }

    /// 名前と並びは予定のもの。予定にいない人は後ろに、ログの名前のまま
    #[test]
    fn people_are_named_and_ordered_like_the_plan() {
        let mut plan = party("m", "MT");
        plan.members.reverse();
        let mut log = party("x", "キャラ");
        log.members.insert(0, Member::with_job("x3", "知らない人", "DRG"));
        attack(&mut plan, "一", 20.0, true);
        attack(&mut log, "一", 20.0, true);
        let v = view(&plan, log, vec![]);
        let people: Vec<(&str, &str)> = v.plan.members.iter().map(|m| (m.id.as_str(), m.name.as_str())).collect();
        assert_eq!(people, vec![("x2", "MT2"), ("x1", "MT"), ("x3", "知らない人")]);
        assert!(v.members.contains(&("x1".into(), "m1".into())));
    }

    #[test]
    fn a_use_missed_while_down_says_so() {
        let mut plan = party("m", "MT");
        let mut log = party("x", "キャラ");
        for (n, t) in [("一", 20.0), ("二", 60.0), ("三", 100.0)] {
            attack(&mut plan, n, t, true);
            attack(&mut log, n, t, true);
        }
        plan.add_placement("m1", "reprisal", 59.0);
        let v = view(&plan, log, vec![Down { member_id: "x1".into(), from: 21.0, to: Some(80.0) }]);
        assert_eq!(v.slips.iter().map(|s| (s.time, s.kind.clone())).collect::<Vec<_>>(), vec![(59.0, DeviationKind::Down)]);
        assert_eq!(v.downs.len(), 1);
    }
}
