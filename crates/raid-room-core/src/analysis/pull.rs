//! 練習の1回ぶんのログを、攻撃ごとの「だれの何が効いていたか」の表にする（docs/specs/live-review.md）。

use super::review::match_events;
use super::*;

/// 1回ぶんの表
#[derive(Debug, Clone, Default)]
pub struct PullTable {
    pub columns: Vec<PullColumn>,
    /// 時刻順
    pub rows: Vec<PullRow>,
    /// 予定と比べたか
    pub compared: bool,
    /// 比べたとき、ログに同じジョブの人がいなかったメンバー（プランの ID）
    pub unmatched_members: Vec<String>,
}

/// 表の列（ログにいた人）
#[derive(Debug, Clone, PartialEq)]
pub struct PullColumn {
    pub log_member: String,
    /// 結び付いたプランのメンバー（比べたときだけ）
    pub plan_member: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PullRow {
    /// ログの時刻
    pub time: f32,
    /// 受けた攻撃。None なら、どの全体攻撃・T強にも効かなかった使用の行
    pub attack: Option<PullAttack>,
    /// `PullTable::columns` と同じ並び
    pub cells: Vec<PullCell>,
}

#[derive(Debug, Clone)]
pub struct PullAttack {
    /// ログの攻撃。全体・T強の区分は、プランの攻撃と結べたらプランのもの（倒れた人が多いと、ログだけでは全体攻撃と分からない）
    pub event: BossEvent,
    /// 結び付いたプランの攻撃の ID
    pub plan_event: Option<String>,
    /// 効いていた軽減率と、バリアがあったか（`event_coverage`）
    pub coverage: f32,
    pub barrier: bool,
    /// 予定の軽減率
    pub planned: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PullCell {
    pub marks: Vec<PullMark>,
    /// この攻撃のあと、次の攻撃までに倒れた時刻
    pub died: Option<f32>,
    /// この攻撃のときに倒れていた
    pub down: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PullMark {
    pub skill_id: String,
    /// 使った時刻（ログ）。使わなかったものは None
    pub time: Option<f32>,
    pub state: MarkState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MarkState {
    /// 使って、最初に効いた攻撃（攻撃のない行では、使っただけ）
    Used,
    /// 前の攻撃から効果が続いている
    Active,
    /// 予定では効くはずだったが、効いていなかった（理由）
    Missed(DeviationKind),
}

/// 効果が切れたあとの使用などを、予定の使用と結ぶ幅（秒）
const NEAR_SEC: f32 = 10.0;

fn strong(e: &BossEvent) -> bool {
    e.raidwide || e.tankbuster
}

/// 軽減として表に出すもの（回復・バフは出さない）
fn shown(s: &crate::skill::Skill) -> bool {
    matches!(s.kind, Kind::Mit | Kind::Barrier | Kind::Invuln) && s.duration > 0.0
}

fn covers(from: f32, s: &crate::skill::Skill, t: f32) -> bool {
    from <= t + EPS && t < from + s.duration + APPLY_DELAY
}

/// ログの全体攻撃・T強と、名前と時刻で結べたプランの攻撃（ログの時刻順）。
/// 倒れた人が多い回は、ログだけでは全体攻撃と分からないので、結べた攻撃の区分はプランに合わせる
fn strong_attacks<'a>(plan: &'a Plan, log: &Plan) -> Vec<(BossEvent, Option<&'a BossEvent>)> {
    let pairs = match_events(plan, log);
    let mut attacks: Vec<(BossEvent, Option<&BossEvent>)> = Vec::new();
    for (i, e) in log.events.iter().enumerate() {
        let mut e = e.clone();
        let planned = pairs.iter().find(|p| p.0 == i).map(|p| &plan.events[p.1]);
        if let Some(p) = planned.filter(|p| strong(p)) {
            (e.raidwide, e.tankbuster) = (p.raidwide, p.tankbuster);
        }
        if strong(&e) {
            attacks.push((e, planned));
        }
    }
    attacks.sort_by(|a, b| a.0.time.total_cmp(&b.0.time));
    attacks
}

/// ログがプランと同じボスのものか。全体攻撃・T強の少ない方の半分以上が、名前と時刻で結べるか
/// （どちらかが途中までのことがある。途中で終わったログ、前半だけ組んだプラン）。
/// 全体攻撃・T強が来る前に終わったログや、攻撃を並べていないプランでは分からないので None
pub fn same_boss(plan: &Plan, log: &Plan) -> Option<bool> {
    let attacks = strong_attacks(plan, log);
    let matched = attacks.iter().filter(|(_, p)| p.is_some()).count();
    let fewer = attacks.len().min(plan.events.iter().filter(|e| strong(e)).count());
    (fewer > 0).then_some(matched * 2 >= fewer)
}

/// 倒れた人が多いと、受けた人数だけでは全体攻撃と分からない（取り込みは8人なら6人以上で決める）。ログだけで読み取れる分を補う:
/// 倒れている人がいるあいだに、起きている全員（4人以上）が受けたものと、ほかの場面で全体攻撃だった同じ名前の攻撃で、起きている人の多く（2人まで漏れてよい）が受けたもの
fn with_late_raidwides(log: &Plan, downs: &[Down]) -> Plan {
    let mut out = log.clone();
    for e in out.events.iter_mut().filter(|e| !strong(e)) {
        let down = |m: &&Member| downs.iter().any(|d| d.member_id == m.id && d.from < e.time && d.to.is_none_or(|to| e.time < to));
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

/// ログ（`log_book` はログのパッチの定義）を攻撃ごとの表にする。表はログだけで作れる。
/// `planned`（プランとその定義）を渡すと、予定との違いを足す。比べられるかは先に `comparable` で確かめる
pub fn pull_table(planned: Option<(&Plan, &SkillBook)>, pull: &Pull, log_book: &SkillBook) -> PullTable {
    let log = &with_late_raidwides(&pull.plan, &pull.downs);
    let none = Plan::default();
    let plan = planned.map_or(&none, |(p, _)| p);
    let attacks = strong_attacks(plan, log);
    let members = match_members(plan, log);

    let columns: Vec<PullColumn> = log
        .members
        .iter()
        .map(|m| PullColumn { log_member: m.id.clone(), plan_member: members.iter().find(|(_, l)| *l == m.id).map(|(p, _)| p.clone()) })
        .collect();
    let mut rows: Vec<PullRow> = attacks
        .into_iter()
        .map(|(event, target)| {
            let (coverage, barrier) = event_coverage(log, log_book, &event);
            PullRow {
                time: event.time,
                attack: Some(PullAttack {
                    plan_event: target.map(|p| p.id.clone()),
                    planned: target.zip(planned).map(|(p, (plan, book))| {
                        // だれが受けるか決めていない予定は、ログで受けた人の値で比べる（別のタンクの値と比べないように）
                        let mut p = p.clone();
                        if plan.takers(&p).is_none() {
                            p.takers = replace::to_plan_members(&members, &event.takers);
                        }
                        event_coverage(plan, book, &p).0
                    }),
                    event,
                    coverage,
                    barrier,
                }),
                cells: vec![PullCell::default(); columns.len()],
            }
        })
        .collect();

    mark_uses(&mut rows, &columns, log, log_book);
    if let Some((plan, book)) = planned {
        mark_missed(&mut rows, &columns, plan, book, pull);
    }
    mark_downs(&mut rows, &columns, &pull.downs);
    let unmatched_members = plan.members.iter().filter(|m| !members.iter().any(|(p, _)| *p == m.id)).map(|m| m.id.clone()).collect();
    PullTable { columns, rows, compared: planned.is_some(), unmatched_members }
}

/// 使ったスキルを、効いた攻撃の行に入れる。どの攻撃にも効かなかったものは、攻撃のない行にまとめる
fn mark_uses(rows: &mut Vec<PullRow>, columns: &[PullColumn], log: &Plan, book: &SkillBook) {
    let mut uses: Vec<_> = log.placements.iter().filter_map(|p| book.get(&p.skill_id).filter(|s| shown(s)).map(|s| (p, s))).collect();
    uses.sort_by(|a, b| a.0.time.total_cmp(&b.0.time));
    let mut idle: Vec<PullRow> = Vec::new();
    for (p, s) in uses {
        let Some(c) = columns.iter().position(|c| c.log_member == p.member_id) else { continue };
        let mut state = MarkState::Used;
        for row in rows.iter_mut().filter(|r| covers(p.time, s, r.time)) {
            let marks = &mut row.cells[c].marks;
            // 効果中にもう一度使ったら、新しい方だけを出す
            marks.retain(|m| m.skill_id != s.id);
            marks.push(PullMark { skill_id: s.id.clone(), time: Some(p.time), state });
            state = MarkState::Active;
        }
        // GCD のバリアは回復のために使うことが多いので、攻撃に効かなくても知らせない
        if state == MarkState::Active || s.gcd {
            continue;
        }
        // 同じ攻撃と攻撃のあいだの使用は1行に
        let gap = |t: f32| rows.iter().filter(|r| r.time < t).count();
        if idle.last().is_none_or(|r| gap(r.time) != gap(p.time)) {
            idle.push(PullRow { time: p.time, attack: None, cells: vec![PullCell::default(); columns.len()] });
        }
        if let Some(row) = idle.last_mut() {
            row.cells[c].marks.push(PullMark { skill_id: s.id.clone(), time: Some(p.time), state: MarkState::Used });
        }
    }
    rows.extend(idle);
    rows.sort_by(|a, b| a.time.total_cmp(&b.time));
}

/// 予定の使用が、予定で最初に受ける攻撃に効いていなければ、その行に理由つきで入れる
fn mark_missed(rows: &mut [PullRow], columns: &[PullColumn], plan: &Plan, book: &SkillBook, pull: &Pull) {
    let review = compare_pull(plan, pull);
    for p in &plan.placements {
        let Some(s) = book.get(&p.skill_id).filter(|s| shown(s)) else { continue };
        let Some(c) = columns.iter().position(|c| c.plan_member.as_ref() == Some(&p.member_id)) else { continue };
        // 予定で最初に受ける全体攻撃・T強。ログがそこまで進んでいなければ、分からないので何も出さない
        let first = plan.events.iter().filter(|e| strong(e) && covers(p.time, s, e.time)).min_by(|a, b| a.time.total_cmp(&b.time));
        let Some(row) =
            first.and_then(|e| rows.iter_mut().find(|r| r.attack.as_ref().is_some_and(|a| a.plan_event.as_ref() == Some(&e.id))))
        else {
            continue;
        };
        if row.cells[c].marks.iter().any(|m| m.skill_id == s.id) {
            continue;
        }
        let attack = first.map_or(p.time, |e| e.time);
        let found = review.deviations.iter().find(|d| d.placement_id.as_ref() == Some(&p.id));
        let (time, kind) = match found {
            Some(d) => (d.actual, d.kind.clone()),
            // ずれは小さくても、攻撃に間に合わなかったもの。使った時刻は攻撃との前後で決める
            None => {
                let near = pull
                    .plan
                    .placements
                    .iter()
                    .filter(|a| a.member_id == columns[c].log_member && a.skill_id == s.id)
                    .map(|a| a.time - row.time + attack)
                    .min_by(|a, b| (a - p.time).abs().total_cmp(&(b - p.time).abs()))
                    .filter(|t| (t - p.time).abs() <= NEAR_SEC);
                match near {
                    Some(t) if t > p.time => (Some(t), DeviationKind::Late(t - p.time)),
                    Some(t) => (Some(t), DeviationKind::Early(p.time - t)),
                    None => (None, DeviationKind::Missing),
                }
            }
        };
        // 比べた時刻はプランの時間軸なので、この攻撃でのずれを足してログの時刻に戻す
        let time = time.map(|t| t - attack + row.time);
        row.cells[c].marks.push(PullMark { skill_id: s.id.clone(), time, state: MarkState::Missed(kind) });
    }
}

/// 倒れた人を、直前の攻撃の行に入れる
fn mark_downs(rows: &mut [PullRow], columns: &[PullColumn], downs: &[Down]) {
    let times: Vec<Option<f32>> = rows.iter().map(|r| r.attack.as_ref().map(|_| r.time)).collect();
    for d in downs {
        let Some(c) = columns.iter().position(|c| c.log_member == d.member_id) else { continue };
        // 時刻の丸めで、攻撃と同時に倒れたものが前の行に入らないように、少し幅を持たせる
        let at = times.iter().rposition(|t| t.is_some_and(|t| t <= d.from + 0.2)).or_else(|| times.iter().position(Option::is_some));
        let Some(at) = at else { continue };
        rows[at].cells[c].died.get_or_insert(d.from);
        for row in rows.iter_mut().skip(at + 1).filter(|r| r.time > d.from && d.to.is_none_or(|to| r.time < to)) {
            row.cells[c].down = true;
        }
    }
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
            let t = pull_table(Some((plan, &book)), &Pull { plan: log.clone(), downs: vec![] }, &book);
            t.rows[0].attack.as_ref().expect("攻撃の行").planned
        };
        assert_eq!(planned(&plan), Some(0.0), "MT のランパートとは比べない");
        plan.events[0].takers = vec!["m1".into()];
        assert!(planned(&plan) > Some(0.1), "予定で決めてあれば、その人の値");
    }

    #[test]
    fn only_a_plan_of_this_party_and_boss_is_comparable() {
        let mut plan = party("m", "MT");
        let mut log = party("x", "キャラ");
        attack(&mut plan, "一", 20.0, true);
        for (n, t) in [("一", 20.0), ("二", 60.0), ("三", 100.0), ("四", 140.0)] {
            attack(&mut log, n, t, true);
        }
        let ok = |plan: &Plan, log: &Plan| comparable(plan, &Pull { plan: log.clone(), downs: vec![] });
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

    fn party(id: &str, name: &str) -> Plan {
        let mut p = Plan::default();
        p.members.push(Member::with_job(format!("{id}1"), name, "PLD"));
        p.members.push(Member::with_job(format!("{id}2"), format!("{name}2"), "WHM"));
        p
    }

    fn table(plan: &Plan, log: Plan, downs: Vec<Down>) -> PullTable {
        let book = SkillBook::bundled();
        let pull = Pull { plan: log, downs };
        pull_table(comparable(plan, &pull).then_some((plan, &book)), &pull, &book)
    }

    fn marks(t: &PullTable, row: usize, col: usize) -> Vec<(&str, MarkState)> {
        t.rows[row].cells[col].marks.iter().map(|m| (m.skill_id.as_str(), m.state.clone())).collect()
    }

    #[test]
    fn uses_are_shown_on_the_attacks_they_covered() {
        let mut log = party("x", "キャラ");
        for (n, t) in [("一", 20.0), ("二", 24.0), ("三", 90.0)] {
            attack(&mut log, n, t, true);
        }
        attack(&mut log, "小さい攻撃", 50.0, false);
        log.add_placement("x1", "reprisal", 18.0);
        log.add_placement("x1", "rampart", 40.0);
        // プランに攻撃がない（違うボス）ので、予定とは比べない
        let t = table(&party("m", "MT"), log, vec![]);
        assert!(!t.compared);
        assert_eq!(t.rows.iter().map(|r| r.time).collect::<Vec<_>>(), vec![20.0, 24.0, 40.0, 90.0]);
        assert_eq!(marks(&t, 0, 0), vec![("reprisal", MarkState::Used)]);
        assert_eq!(marks(&t, 1, 0), vec![("reprisal", MarkState::Active)]);
        assert!(t.rows[2].attack.is_none(), "どの攻撃にも効かなかった使用");
        assert_eq!(marks(&t, 2, 0), vec![("rampart", MarkState::Used)]);
        assert!(t.rows[0].attack.as_ref().unwrap().coverage > 0.09);
        assert_eq!(t.rows[3].attack.as_ref().unwrap().coverage, 0.0);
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
        let book = SkillBook::bundled();
        let t = pull_table(None, &Pull { plan: log, downs }, &book);
        let names: Vec<&str> = t.rows.iter().filter_map(|r| r.attack.as_ref()).map(|a| a.event.name.as_str()).collect();
        assert_eq!(names, vec!["一", "一", "二"], "起きている5人のうち: 名前を知っている攻撃は3人、知らない攻撃は全員");
        assert!(!t.compared && t.columns.iter().all(|c| c.plan_member.is_none()) && t.unmatched_members.is_empty());
    }

    #[test]
    fn planned_uses_that_did_not_cover_their_attack_are_marked() {
        let mut plan = party("m", "MT");
        for (n, t) in [("一", 20.0), ("二", 100.0), ("三", 200.0), ("四", 300.0)] {
            attack(&mut plan, n, t, true);
            plan.add_placement("m1", "reprisal", t - 1.0);
        }
        let mut log = party("x", "キャラ");
        // 1つ目は予定どおり、2つ目は 1.5 秒遅れて間に合わず、3つ目は使わず、4つ目までは進んでいない。
        // 3つ目は倒れた人が多く、ログだけでは全体攻撃と分からない
        attack(&mut log, "一", 20.0, true);
        attack(&mut log, "二", 103.0, true);
        attack(&mut log, "三", 203.0, false);
        log.add_placement("x1", "reprisal", 19.0);
        log.add_placement("x1", "reprisal", 103.5);
        let t = table(&plan, log, vec![]);
        assert!(t.compared && t.unmatched_members.is_empty());
        assert_eq!(t.columns[0].plan_member.as_deref(), Some("m1"));
        let attacks: Vec<usize> = (0..t.rows.len()).filter(|i| t.rows[*i].attack.is_some()).collect();
        assert_eq!(attacks.len(), 3);
        assert_eq!(marks(&t, attacks[0], 0), vec![("reprisal", MarkState::Used)]);
        assert_eq!(marks(&t, attacks[1], 0), vec![("reprisal", MarkState::Missed(DeviationKind::Late(1.5)))]);
        assert_eq!(t.rows[attacks[1]].cells[0].marks[0].time, Some(103.5), "時刻はログのもの");
        assert_eq!(marks(&t, attacks[2], 0), vec![("reprisal", MarkState::Missed(DeviationKind::Missing))]);
        let second = t.rows[attacks[1]].attack.as_ref().unwrap();
        assert!(second.coverage < second.planned.unwrap());
    }

    #[test]
    fn deaths_are_shown_after_the_attack() {
        let mut plan = party("m", "MT");
        let mut log = party("x", "キャラ");
        for (n, t) in [("一", 20.0), ("二", 60.0), ("三", 100.0)] {
            attack(&mut plan, n, t, true);
            attack(&mut log, n, t, true);
        }
        plan.add_placement("m1", "reprisal", 59.0);
        let t = table(&plan, log, vec![Down { member_id: "x1".into(), from: 21.0, to: Some(80.0) }]);
        let col = |i: usize| (t.rows[i].cells[0].died, t.rows[i].cells[0].down);
        assert_eq!((col(0), col(1), col(2)), ((Some(21.0), false), (None, true), (None, false)));
        assert_eq!(marks(&t, 1, 0), vec![("reprisal", MarkState::Missed(DeviationKind::Down))]);
    }
}
