//! 軽減率: ある時刻・攻撃に効いている軽減と、足りない攻撃、足せる候補。

use super::*;

/// ある時刻に有効な、パーティ全体に効く軽減。
#[derive(Debug, Clone, Default)]
pub struct Coverage {
    /// 物理の軽減率（0.0〜1.0）
    pub physical: f32,
    pub magic: f32,
    /// 有効なスキルID（重複除去済み、配置順）
    pub mitigations: Vec<String>,
    pub barriers: Vec<String>,
    /// 無敵が有効
    pub invuln: bool,
}

impl Coverage {
    pub fn for_type(&self, t: DamageType) -> f32 {
        match t {
            DamageType::Physical => self.physical,
            DamageType::Magic => self.magic,
            _ => self.physical.min(self.magic),
        }
    }
}

/// 同じスキルは重複しても効果が重ならない（例: リプライザル2つ）ので1回分として扱う。
pub fn coverage_at(plan: &Plan, book: &SkillBook, time: f32) -> Coverage {
    let mut phys = 1.0f32;
    let mut magic = 1.0f32;
    let mut seen = HashSet::new();
    let mut cov = Coverage::default();
    let mut active: Vec<_> = plan
        .placements
        .iter()
        .filter_map(|p| book.get(&p.skill_id).map(|s| (p, s)))
        .filter(|(p, s)| s.target.is_party_wide() && p.time <= time + EPS && time < p.time + s.duration + APPLY_DELAY)
        .collect();
    active.sort_by(|a, b| a.0.time.total_cmp(&b.0.time));
    for (_, s) in active {
        if !seen.insert(s.id.clone()) {
            continue;
        }
        match s.kind {
            Kind::Mit => {
                phys *= 1.0 - s.physical / 100.0;
                magic *= 1.0 - s.magic / 100.0;
                cov.mitigations.push(s.id.clone());
            }
            Kind::Barrier => cov.barriers.push(s.id.clone()),
            _ => {}
        }
    }
    cov.physical = 1.0 - phys;
    cov.magic = 1.0 - magic;
    cov
}

/// 特定メンバー（主にタンク）の被ダメージにかかる軽減。
/// 全体軽減に加えて、本人の自己軽減と、本人を対象にした単体軽減を含める。
pub fn member_coverage_at(plan: &Plan, book: &SkillBook, member_id: &str, time: f32) -> Coverage {
    let mut phys = 1.0f32;
    let mut magic = 1.0f32;
    let mut cov = Coverage::default();
    for s in active_on_member(plan, book, member_id, time) {
        match s.kind {
            Kind::Mit => {
                phys *= 1.0 - s.physical / 100.0;
                magic *= 1.0 - s.magic / 100.0;
                cov.mitigations.push(s.id.clone());
            }
            Kind::Barrier => cov.barriers.push(s.id.clone()),
            Kind::Invuln => {
                cov.invuln = true;
                cov.mitigations.push(s.id.clone());
            }
            _ => {}
        }
    }
    cov.physical = 1.0 - phys;
    cov.magic = 1.0 - magic;
    cov
}

/// その時刻にメンバーに効いているスキル（全体・本人の自己・本人を対象にした単体）。同じスキルは1回だけ、置いた順
pub(super) fn active_on_member<'a>(plan: &Plan, book: &'a SkillBook, member_id: &str, time: f32) -> Vec<&'a crate::skill::Skill> {
    let mut active: Vec<_> = plan
        .placements
        .iter()
        .filter_map(|p| book.get(&p.skill_id).map(|s| (p, s)))
        .filter(|(p, s)| p.time <= time + EPS && time < p.time + s.duration + APPLY_DELAY)
        .filter(|(p, s)| match s.target {
            Target::Party | Target::Enemy => true,
            Target::SelfOnly => p.member_id == member_id,
            Target::Single => p.target.as_deref().unwrap_or(&p.member_id) == member_id,
        })
        .collect();
    active.sort_by(|a, b| a.0.time.total_cmp(&b.0.time));
    let mut seen = HashSet::new();
    active.into_iter().filter(|(_, s)| seen.insert(s.id.as_str())).map(|(_, s)| s).collect()
}

/// その時刻にスキルを使うと、効果中に来る全体攻撃・T強（イベントの ID）
pub(super) fn attacks_covered<'a>(plan: &'a Plan, skill: &crate::skill::Skill, time: f32) -> Vec<&'a str> {
    plan.events
        .iter()
        .filter(|e| (e.raidwide || e.tankbuster) && time <= e.time + EPS && e.time < time + skill.duration + APPLY_DELAY)
        .map(|e| e.id.as_str())
        .collect()
}

/// 配置したスキルで受ける攻撃: 結び付けた攻撃。なければ、スキルの効果中（短いものは3秒まで、置いた1秒前から）に来る最初の攻撃で、
/// 全体攻撃・T強、ほかの攻撃、オートアタックの区間の順に選ぶ
pub fn attack_for<'a>(plan: &'a Plan, book: &SkillBook, p: &crate::plan::Placement) -> Option<&'a BossEvent> {
    if let Some(e) = p.event.as_deref().and_then(|id| plan.event(id)) {
        return Some(e);
    }
    let skill = book.get(&p.skill_id)?;
    let in_window: Vec<&BossEvent> = plan.events.iter().filter(|e| crate::link::reaches(skill, p.time, e)).collect();
    in_window.iter().find(|e| e.raidwide || e.tankbuster).or(in_window.iter().find(|e| !e.is_autos())).or(in_window.first()).copied()
}

/// これより低い軽減率は「足りない」とみなす（画面の赤色と同じ基準）
pub const LOW_COVERAGE: f32 = 0.15;

/// 軽減率が LOW_COVERAGE 未満か。計算の誤差で、ちょうど 15% のもの（トルバドゥールだけなど）を足りないとしない
pub fn is_low(v: f32) -> bool {
    v < LOW_COVERAGE - 0.001
}

/// タンク1人にとっての、T強への軽減の効き具合（軽減率, バリアがあるか）。無敵は 1.0
fn tank_coverage(plan: &Plan, book: &SkillBook, m: &Member, ev: &BossEvent) -> (f32, bool) {
    let c = member_coverage_at(plan, book, &m.id, ev.time);
    (if c.invuln { 1.0 } else { c.for_type(ev.damage_type) }, !c.barriers.is_empty())
}

/// 攻撃に対する軽減の効き具合（軽減率, バリアがあるか）。全体攻撃はパーティ全体、T強（全体でない）は受けるタンクのうち、いちばん低い人。
/// だれが受けるか分からない T強は、いちばんよいタンク（軽減を入れた人が受ける前提）
pub fn event_coverage(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> (f32, bool) {
    if ev.tankbuster && !ev.raidwide {
        if let Some(takers) = plan.takers(ev) {
            let each = takers.into_iter().map(|m| tank_coverage(plan, book, m, ev));
            return each.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default();
        }
        let each = plan.members.iter().filter(|m| m.is_tank()).map(|m| tank_coverage(plan, book, m, ev));
        each.fold((0.0, false), |best, c| (best.0.max(c.0), best.1 || c.1))
    } else {
        let c = coverage_at(plan, book, ev.time);
        (c.for_type(ev.damage_type), !c.barriers.is_empty())
    }
}

/// 軽減が足りない攻撃（全体攻撃・T強のうち、軽減率が LOW_COVERAGE 未満でバリアもないもの）。時刻順
pub fn shortfalls<'a>(plan: &'a Plan, book: &SkillBook) -> Vec<&'a BossEvent> {
    plan.events.iter().filter(|e| is_short(plan, book, e)).collect()
}

/// 攻撃の軽減が足りないか（`shortfalls` の1つ分）
pub(super) fn is_short(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> bool {
    // タンクがいない編成では、T強（全体でないもの）は数えない
    if !(ev.raidwide || (ev.tankbuster && plan.members.iter().any(|m| m.is_tank()))) {
        return false;
    }
    let weak = |(v, barrier): (f32, bool)| is_low(v) && !barrier;
    match plan.takers(ev).filter(|_| !ev.raidwide) {
        // 受ける人が1人でも足りなければ、足りない
        Some(takers) => takers.into_iter().any(|m| weak(tank_coverage(plan, book, m, ev))),
        None => weak(event_coverage(plan, book, ev)),
    }
}

/// 攻撃に使える軽減（その場で置けるもの）
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub member_id: String,
    pub skill_id: String,
    /// 置く時刻（`Plan::lead_time`）
    pub time: f32,
}

/// 別のスキルのあとだけ使えるスキル（`Skill::after`）が、その時刻に使えるか
fn unlocked(plan: &Plan, member_id: &str, skill: &crate::skill::Skill, time: f32) -> bool {
    skill.after.as_ref().is_none_or(|a| {
        plan.placements.iter().any(|p| p.member_id == member_id && p.skill_id == a.skill && p.time <= time && time <= p.time + a.within)
    })
}

/// 攻撃の種類に効く軽減率（%）。種類が分からなければ、物理と魔法の低い方
pub fn mit_value(s: &crate::skill::Skill, t: DamageType) -> f32 {
    match t {
        DamageType::Physical => s.physical,
        DamageType::Magic => s.magic,
        _ => s.physical.min(s.magic),
    }
}

/// 攻撃に使える軽減。全体攻撃はパーティ全体に効く軽減とバリア、T強（全体でない）はタンク本人の軽減・無敵・バリア
/// （受けないと分かっているタンクは、全体に効くものだけ）。
/// その時刻に使えて（リキャストが間に合い、後ろの使用も崩さない）、まだ効いていないスキルだけ。効き目の大きい順
pub fn candidates(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> Vec<Candidate> {
    let time = plan.lead_time(ev);
    let tank_only = ev.tankbuster && !ev.raidwide;
    let takers = plan.takers(ev);
    let mut out: Vec<(Candidate, f32)> = Vec::new();
    for m in &plan.members {
        let is_tank = m.is_tank();
        if tank_only && !is_tank {
            continue;
        }
        let own = tank_only && takers.as_ref().is_none_or(|t| t.iter().any(|x| x.id == m.id));
        let active = if own { member_coverage_at(plan, book, &m.id, ev.time) } else { coverage_at(plan, book, ev.time) };
        for s in book.for_member(m) {
            let fits = if own {
                matches!(s.target, Target::SelfOnly | Target::Single | Target::Party | Target::Enemy)
                    && matches!(s.kind, Kind::Mit | Kind::Barrier | Kind::Invuln)
            } else {
                s.target.is_party_wide() && matches!(s.kind, Kind::Mit | Kind::Barrier)
            };
            // この攻撃の種類（物理 / 魔法）に効かない軽減
            if s.kind == Kind::Mit && (s.physical > 0.0 || s.magic > 0.0) && mit_value(s, ev.damage_type) <= 0.0 {
                continue;
            }
            // 効果時間が攻撃まで届かないもの、すでに効いているもの（同じスキルは重ならない）、リミットブレイク、
            // 自分に使えないもの、先に使うスキルがまだ効いていないものは除く
            if !fits
                || s.limit_break
                || (own && s.others_only)
                || !unlocked(plan, &m.id, s, time)
                || s.duration <= ev.time - time
                || active.mitigations.contains(&s.id)
                || active.barriers.contains(&s.id)
            {
                continue;
            }
            if !matches!(availability(plan, book, &m.id, &s.id, time, None), Availability::Ready { .. }) {
                continue;
            }
            let value = match s.kind {
                Kind::Invuln => 2.0,
                Kind::Barrier => 0.5,
                _ => mit_value(s, ev.damage_type) / 100.0,
            };
            out.push((Candidate { member_id: m.id.clone(), skill_id: s.id.clone(), time }, value));
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.into_iter().map(|(c, _)| c).collect()
}
