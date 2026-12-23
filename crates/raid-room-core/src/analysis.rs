//! リキャスト判定・軽減率計算。

use std::collections::{HashMap, HashSet};

use crate::job::Role;
use crate::plan::{BossEvent, DamageType, Member, Plan};
use crate::skill::{Kind, SkillBook, Target};

const EPS: f32 = 0.05;
/// 効果が付くまでの遅れ（秒）。ゲームでは、押してから少し遅れて効果が付き、そこから効果時間が数えられる。
/// 実際のログで、効果時間ちょうどの攻撃に効いていた（ダムネーション 15 秒を 4.6 秒に使い、19.6 秒の攻撃に効いた）
pub const APPLY_DELAY: f32 = 0.6;
/// リキャストの判定で許すずれ（秒）。ログの時刻の精度で 59.9 秒間隔などになるため
const RECAST_TOLERANCE: f32 = 0.3;

/// リキャストが間に合っていない配置。
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub placement_id: String,
    /// 使用可能になる時刻
    pub available_at: f32,
}

/// 1つのリキャストグループに対する使用記録を時系列で評価する。
/// 戻り値: 間に合わない使用のインデックスと使用可能時刻。
fn simulate(times: &[f32], recast: f32, max_charges: u32) -> Vec<(usize, f32)> {
    let max = max_charges.max(1) as i32;
    let mut charges = max;
    let mut next_ready = f32::INFINITY;
    let mut bad = Vec::new();
    for (i, &t) in times.iter().enumerate() {
        while charges < max && next_ready <= t + RECAST_TOLERANCE {
            charges += 1;
            next_ready = if charges < max { next_ready + recast } else { f32::INFINITY };
        }
        if charges >= 1 {
            if charges == max {
                next_ready = t + recast;
            }
            charges -= 1;
        } else {
            // 間に合っていない使用は消費しない扱い（後続の判定を連鎖的に崩さない）
            bad.push((i, next_ready));
        }
    }
    bad
}

struct GroupKey<'a> {
    member: &'a str,
    group: &'a str,
}

fn group_uses<'a>(
    plan: &'a Plan,
    book: &'a SkillBook,
) -> HashMap<(&'a str, &'a str), Vec<(f32, &'a str)>> {
    let mut map: HashMap<(&str, &str), Vec<(f32, &str)>> = HashMap::new();
    for p in &plan.placements {
        let Some(skill) = book.get(&p.skill_id) else { continue };
        if skill.gcd || skill.recast <= 0.0 {
            continue;
        }
        let key = GroupKey { member: &p.member_id, group: skill.recast_group() };
        map.entry((key.member, key.group)).or_default().push((p.time, &p.id));
    }
    for v in map.values_mut() {
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    map
}

fn group_params(book: &SkillBook, group: &str) -> (f32, u32) {
    // 同じグループ内で最長のリキャスト・最大チャージを採用
    let mut recast: f32 = 0.0;
    let mut charges = 1;
    for s in book.all().iter().filter(|s| s.recast_group() == group) {
        recast = recast.max(s.recast_min.unwrap_or(s.recast));
        charges = charges.max(s.charges);
    }
    (recast, charges)
}

/// プラン全体のリキャスト違反を列挙。
pub fn conflicts(plan: &Plan, book: &SkillBook) -> Vec<Conflict> {
    let mut out = Vec::new();
    for ((_, group), uses) in group_uses(plan, book) {
        let (recast, charges) = group_params(book, group);
        let times: Vec<f32> = uses.iter().map(|u| u.0).collect();
        for (i, at) in simulate(&times, recast, charges) {
            out.push(Conflict { placement_id: uses[i].1.to_string(), available_at: at });
        }
    }
    out.sort_by(|a, b| a.placement_id.cmp(&b.placement_id));
    out
}

/// 指定時刻にスキルを置けるかどうか。
#[derive(Debug, Clone, PartialEq)]
pub enum Availability {
    Ready { charges_left: u32 },
    /// まだリキャスト中（使用可能時刻）
    Recasting { ready_at: f32 },
    /// 置くと後ろの使用が間に合わなくなる（その使用の時刻）
    BreaksLater { later_use: f32 },
}

/// `exclude` の配置を除いた状態で、`member_id` が `time` に `skill_id` を使えるか。
pub fn availability(
    plan: &Plan,
    book: &SkillBook,
    member_id: &str,
    skill_id: &str,
    time: f32,
    exclude: Option<&str>,
) -> Availability {
    let Some(skill) = book.get(skill_id) else {
        return Availability::Ready { charges_left: 0 };
    };
    if skill.gcd || skill.recast <= 0.0 {
        return Availability::Ready { charges_left: 1 };
    }
    let group = skill.recast_group();
    let (recast, charges) = group_params(book, group);
    let mut uses: Vec<f32> = plan
        .placements
        .iter()
        .filter(|p| p.member_id == member_id && Some(p.id.as_str()) != exclude)
        .filter(|p| book.get(&p.skill_id).is_some_and(|s| s.recast_group() == group))
        .map(|p| p.time)
        .collect();
    uses.sort_by(f32::total_cmp);
    let before_bad: HashSet<usize> = simulate(&uses, recast, charges).into_iter().map(|b| b.0).collect();

    let insert_at = uses.partition_point(|&u| u <= time);
    let mut with = uses.clone();
    with.insert(insert_at, time);
    let after = simulate(&with, recast, charges);

    if let Some(&(_, ready)) = after.iter().find(|(i, _)| *i == insert_at) {
        return Availability::Recasting { ready_at: ready };
    }
    for (i, _) in &after {
        let orig = if *i > insert_at { i - 1 } else { *i };
        if !before_bad.contains(&orig) {
            return Availability::BreaksLater { later_use: with[*i] };
        }
    }
    // 残りチャージ（この時刻での使用後）
    let used_recent = with[..=insert_at].iter().filter(|&&u| u > time - recast * charges as f32).count();
    let left = (charges as i32 - used_recent as i32).max(0) as u32;
    Availability::Ready { charges_left: left }
}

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
fn active_on_member<'a>(plan: &Plan, book: &'a SkillBook, member_id: &str, time: f32) -> Vec<&'a crate::skill::Skill> {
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

/// 配置したスキルで受ける攻撃: スキルの効果中（短いものは3秒まで、置いた1秒前から）に来る最初の攻撃。
/// 全体攻撃・T強を優先する
pub fn attack_for<'a>(plan: &'a Plan, book: &SkillBook, p: &crate::plan::Placement) -> Option<&'a BossEvent> {
    let skill = book.get(&p.skill_id)?;
    let until = p.time + skill.duration.max(3.0);
    let in_window: Vec<&BossEvent> = plan.events.iter().filter(|e| e.time >= p.time - 1.0 && e.time <= until).collect();
    in_window.iter().find(|e| e.raidwide || e.tankbuster).or(in_window.first()).copied()
}

/// 攻撃とフェーズだけを、取り込んだものに差し替える（ログを取り直したとき用）。メンバー・割り当て・コメントは残す。
///
/// - 名前が同じで時刻が近い（5秒以内）攻撃は同じ攻撃とみなして ID を引き継ぐ（その攻撃へのコメントも残る）
/// - 割り当ては、受けていた攻撃（attack_for）からのずれを保ったまま、攻撃の新しい時刻に合わせて動かす
/// - 対応する攻撃がない古い攻撃はコメントごと消え、その攻撃を受けていた割り当ては動かさない
///
/// 戻り値は（動かした割り当ての数, 対応する攻撃がなくて動かさなかった数）
pub fn replace_events(plan: &mut Plan, book: &SkillBook, imported: Plan) -> (usize, usize) {
    // 差し替える前に、各割り当てが受けていた攻撃とずれを覚える
    // 前後1秒にいちばん近い攻撃があればそれ（攻撃に合わせて置いたもの）、なければ効果中に受ける攻撃
    let anchors: Vec<(String, String, f32)> = plan
        .placements
        .iter()
        .filter_map(|p| {
            let near = plan
                .events
                .iter()
                .filter(|e| (e.time - p.time).abs() <= 1.05)
                .min_by(|a, b| (a.time - p.time).abs().total_cmp(&(b.time - p.time).abs()));
            near.or_else(|| attack_for(plan, book, p)).map(|e| (p.id.clone(), e.id.clone(), p.time - e.time))
        })
        .collect();
    let mut unmatched: Vec<String> = plan.events.iter().map(|e| e.id.clone()).collect();
    for e in imported.events {
        let best = unmatched
            .iter()
            .filter_map(|id| plan.event(id).filter(|o| o.name == e.name && (o.time - e.time).abs() <= 5.0).map(|o| (id.clone(), (o.time - e.time).abs())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);
        match best {
            Some(id) => {
                unmatched.retain(|u| *u != id);
                if let Some(o) = plan.event_mut(&id) {
                    *o = BossEvent { id: id.clone(), memo: std::mem::take(&mut o.memo), ..e };
                }
            }
            None => {
                let id = plan.add_event(&e.name, e.time, e.damage_type);
                if let Some(n) = plan.event_mut(&id) {
                    *n = BossEvent { id: id.clone(), ..e };
                }
            }
        }
    }
    for id in &unmatched {
        plan.remove_event(id);
    }
    plan.phases = imported.phases;
    plan.sort();
    take_hp_from_log(plan, &imported.members, imported.barriers);
    let (mut moved, mut orphaned) = (0, 0);
    for (pid, eid, offset) in anchors {
        match plan.event(&eid).map(|e| e.time) {
            Some(t) => {
                if let Some(p) = plan.placement_mut(&pid) {
                    let new = ((t + offset) * 10.0).round() / 10.0;
                    if (new - p.time).abs() > 0.05 {
                        p.time = new;
                        moved += 1;
                    }
                }
            }
            None => orphaned += 1,
        }
    }
    (moved, orphaned)
}

/// ログから取った最大 HP とバリアの量を、プランに入れる（攻撃だけ差し替えるとき）。
/// 最大 HP は照合と同じ結び方でログのメンバーと結べた枠に。バリアの量はログにあったスキルだけ置き換える
fn take_hp_from_log(plan: &mut Plan, log_members: &[Member], barriers: std::collections::BTreeMap<String, u32>) {
    let log = Plan { members: log_members.to_vec(), ..Default::default() };
    for (pid, aid) in match_members(plan, &log) {
        let hp = log.member(&aid).and_then(|a| a.max_hp);
        if let (Some(hp), Some(m)) = (hp, plan.members.iter_mut().find(|m| m.id == pid)) {
            m.max_hp = Some(hp);
        }
    }
    plan.barriers.extend(barriers);
}

/// これ以上のダメージは、ギミックで決まる一撃（9,999,999）とみなす
pub const SCRIPTED_DAMAGE: u64 = 9_999_999;

/// 安全の余裕。残りの HP が最大 HP のこれより少なければ「危ない」
pub const HP_MARGIN: f32 = 0.05;

/// 1人が1つの攻撃を受けたときの見込み（docs/hp-check.md）
#[derive(Debug, Clone, PartialEq)]
pub struct Survival {
    pub member_id: String,
    pub max_hp: u32,
    /// 軽減前のダメージ（ログの値）
    pub raw: u64,
    /// 軽減のあとに受けるダメージ（バリアで吸う前）
    pub damage: u64,
    /// 効いているバリアの合計
    pub barrier: u64,
    /// 残りの HP（マイナスなら死ぬ）
    pub remaining: i64,
    /// 無敵が効いている
    pub invuln: bool,
    /// 量が分からなくて数えなかったバリア（スキル ID）
    pub unknown_barriers: Vec<String>,
}

impl Survival {
    pub fn lethal(&self) -> bool {
        !self.invuln && self.remaining <= 0
    }

    /// 生き残るが余裕がない
    pub fn risky(&self) -> bool {
        !self.invuln && !self.lethal() && (self.remaining as f32) < self.max_hp as f32 * HP_MARGIN
    }

    /// 生き残るのに足りない軽減（今の軽減に掛け足す割合。0.08 なら「あと 8%」）。死なないなら None
    pub fn needed_mitigation(&self) -> Option<f32> {
        if !self.lethal() || self.damage == 0 {
            return None;
        }
        // (max_hp + barrier) を下回るまで damage を減らす割合
        let allowed = (self.max_hp as f64 + self.barrier as f64 - 1.0).max(0.0);
        Some((1.0 - allowed / self.damage as f64).clamp(0.0, 1.0) as f32)
    }
}

/// メンバーの最大 HP。ログの値がなければ、同じロールのメンバーのログの値（いちばん低い人）。それもなければ None
pub fn member_max_hp(plan: &Plan, m: &Member) -> Option<u32> {
    m.max_hp.or_else(|| {
        let role = m.role()?;
        plan.members.iter().filter(|o| o.role() == Some(role)).filter_map(|o| o.max_hp).min()
    })
}

/// バリアの1人あたりの量。ログで分かった量、なければスキル定義の目安（最大 HP の %）
fn barrier_amount(plan: &Plan, s: &crate::skill::Skill, max_hp: u32) -> Option<u64> {
    plan.barriers.get(&s.id).map(|&v| v as u64).or_else(|| s.barrier_pct.map(|pct| (max_hp as f32 * pct / 100.0).round() as u64))
}

/// 攻撃を受ける人ごとの見込み。全体攻撃はメンバー全員、T強（全体でない）はタンクごと。
/// ダメージが分からない攻撃（ログにない攻撃）と、最大 HP が分からない人は出さない。
/// HP は攻撃ごとに満タンから計算する（直前のダメージは持ち越さない）
pub fn survival(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> Vec<Survival> {
    // 9,999,999 はギミックで決まる一撃（防ぎ方が軽減ではない）なので判定しない
    let Some(top) = ev.max_damage.filter(|&d| d > 0 && d < SCRIPTED_DAMAGE) else { return Vec::new() };
    if !(ev.raidwide || ev.tankbuster) {
        return Vec::new();
    }
    let tank_only = ev.tankbuster && !ev.raidwide;
    let mut out = Vec::new();
    for m in plan.members.iter().filter(|m| !tank_only || m.is_tank()) {
        let Some(base_hp) = member_max_hp(plan, m) else { continue };
        // タンクとそれ以外で受けるダメージが違う攻撃があるので分けて見る（ログの値がなければ一番大きい値）
        let raw = if m.is_tank() { ev.tank_damage.or(ev.party_damage) } else { ev.party_damage.or(ev.tank_damage) }.unwrap_or(top);
        let active = active_on_member(plan, book, &m.id, ev.time);
        // 最大 HP が増える効果（スリル・オブ・バトルなど）。ログの最大 HP は効果のないときの値（中央値）
        let hp_up: f32 = active.iter().filter_map(|s| s.max_hp_pct).sum();
        let max_hp = (base_hp as f32 * (1.0 + hp_up / 100.0)).round() as u32;
        let mut keep = 1.0f64;
        let mut invuln = false;
        let mut barrier = 0u64;
        let mut unknown = Vec::new();
        for s in active {
            match s.kind {
                Kind::Mit => {
                    let v = match ev.damage_type {
                        DamageType::Physical => s.physical,
                        DamageType::Magic => s.magic,
                        _ => s.physical.min(s.magic),
                    };
                    keep *= 1.0 - v as f64 / 100.0;
                }
                Kind::Invuln => invuln = true,
                Kind::Barrier => match barrier_amount(plan, s, max_hp) {
                    Some(b) => barrier += b,
                    None => unknown.push(s.id.clone()),
                },
                _ => {}
            }
            // 軽減とバリアの両方があるスキル（ログでバリアが測れたもの）
            if s.kind != Kind::Barrier && let Some(&b) = plan.barriers.get(&s.id) {
                barrier += b as u64;
            }
        }
        let damage = (raw as f64 * keep).round() as u64;
        out.push(Survival {
            member_id: m.id.clone(),
            max_hp,
            raw,
            damage,
            barrier,
            remaining: max_hp as i64 + barrier as i64 - damage as i64,
            invuln,
            unknown_barriers: unknown,
        });
    }
    out
}

/// 攻撃の判定に使う1人。全体攻撃はいちばん危ない人（残りの HP が最大 HP に対していちばん少ない人）。
/// T強（全体でない）はだれが受けるかデータにないので、いちばん耐えられるタンク（無敵や軽減を入れた人が受ける前提）。
/// 判定できなければ None
pub fn worst_survival(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> Option<Survival> {
    let ratio = |s: &Survival| if s.invuln { f64::INFINITY } else { s.remaining as f64 / s.max_hp as f64 };
    let rows = survival(plan, book, ev).into_iter();
    if ev.tankbuster && !ev.raidwide {
        rows.max_by(|a, b| ratio(a).total_cmp(&ratio(b)))
    } else {
        rows.min_by(|a, b| ratio(a).total_cmp(&ratio(b)))
    }
}

/// 誰かが死ぬ見込みの攻撃。時刻順
pub fn lethal_events<'a>(plan: &'a Plan, book: &SkillBook) -> Vec<&'a BossEvent> {
    plan.events.iter().filter(|e| worst_survival(plan, book, e).is_some_and(|s| s.lethal())).collect()
}

/// 攻撃に足せる軽減の候補（その場で置けるもの）
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub member_id: String,
    pub skill_id: String,
    /// 置く時刻（攻撃の1秒前）
    pub time: f32,
}

/// 攻撃に足せる軽減の候補。全体攻撃はパーティ全体に効く軽減とバリア、T強（全体でない）はタンク本人の軽減・無敵・バリア。
/// その時刻に使えて（リキャストが間に合い、後ろの使用も崩さない）、まだ効いていないスキルだけ。効き目の大きい順
pub fn candidates(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> Vec<Candidate> {
    let time = ((ev.time - 1.0) * 10.0).round() / 10.0;
    let tank_only = ev.tankbuster && !ev.raidwide;
    let mut out: Vec<(Candidate, f32)> = Vec::new();
    for m in &plan.members {
        let is_tank = m.is_tank();
        if tank_only && !is_tank {
            continue;
        }
        let active = if tank_only { member_coverage_at(plan, book, &m.id, ev.time) } else { coverage_at(plan, book, ev.time) };
        for s in book.for_member(m) {
            let fits = if tank_only {
                matches!(s.target, Target::SelfOnly | Target::Single | Target::Party | Target::Enemy)
                    && matches!(s.kind, Kind::Mit | Kind::Barrier | Kind::Invuln)
            } else {
                s.target.is_party_wide() && matches!(s.kind, Kind::Mit | Kind::Barrier)
            };
            // 効果時間が攻撃まで届かないもの、すでに効いているもの（同じスキルは重ならない）、リミットブレイクは除く
            if !fits || s.limit_break || s.duration <= ev.time - time || active.mitigations.contains(&s.id) || active.barriers.contains(&s.id) {
                continue;
            }
            if !matches!(availability(plan, book, &m.id, &s.id, time, None), Availability::Ready { .. }) {
                continue;
            }
            let value = match s.kind {
                Kind::Invuln => 2.0,
                Kind::Barrier => 0.5,
                _ => {
                    let v = match ev.damage_type {
                        DamageType::Physical => s.physical,
                        DamageType::Magic => s.magic,
                        _ => s.physical.min(s.magic),
                    };
                    v / 100.0
                }
            };
            out.push((Candidate { member_id: m.id.clone(), skill_id: s.id.clone(), time }, value));
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.into_iter().map(|(c, _)| c).collect()
}

/// ログとの照合でのずれ
#[derive(Debug, Clone, PartialEq)]
pub enum DeviationKind {
    /// 予定していたが使われなかった
    Missing,
    /// 予定より早い（秒）
    Early(f32),
    /// 予定より遅い（秒）
    Late(f32),
    /// 予定にない使用
    Extra,
    /// 倒れていて使えなかった
    Down,
}

/// ログとの照合の1件（メンバーはプランの ID）
#[derive(Debug, Clone, PartialEq)]
pub struct Deviation {
    pub member_id: String,
    pub skill_id: String,
    /// 予定の配置（Missing・Early・Late のとき）
    pub placement_id: Option<String>,
    pub planned: Option<f32>,
    /// 使った時刻。プランの時間軸に合わせたもの（`align_log`）
    pub actual: Option<f32>,
    pub kind: DeviationKind,
}

/// ログとの照合の結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Review {
    /// ずれ（時刻順）
    pub deviations: Vec<Deviation>,
    /// ログに同じジョブの人がいなくて照合できなかったメンバー（プランの ID）
    pub unmatched_members: Vec<String>,
    /// ログの終わり（最後の攻撃か使用の時刻。プランの時間軸）。これより後の予定は「未使用」にしない（全滅したログ用）
    pub until: Option<f32>,
}

/// 倒れていた間（ログの時刻、秒）
#[derive(Debug, Clone, PartialEq)]
pub struct Down {
    /// ログのメンバーの ID
    pub member_id: String,
    pub from: f32,
    /// 起きて最初に何かを使った時刻。None なら最後まで倒れていた
    pub to: Option<f32>,
}

/// 練習の1回ぶんのログ
#[derive(Debug, Clone, Default)]
pub struct Pull {
    pub plan: Plan,
    pub downs: Vec<Down>,
}

/// 何回かの練習を通した、1つの配置のずれ方
#[derive(Debug, Clone, PartialEq)]
pub struct Habit {
    pub placement_id: String,
    pub member_id: String,
    pub skill_id: String,
    /// 予定の時刻
    pub time: f32,
    /// この配置の時刻まで進んだ回数（倒れていた回は除く）
    pub reached: usize,
    pub missing: usize,
    /// 早かった・遅かった秒数（1回ごと）
    pub early: Vec<f32>,
    pub late: Vec<f32>,
    /// 倒れていて使えなかった回数
    pub down: usize,
}

impl Habit {
    /// ずれた回数（倒れていた回は数えない）
    pub fn off(&self) -> usize {
        self.missing + self.early.len() + self.late.len()
    }
}

/// 予定とのずれを許す幅（秒）。これ以内なら予定どおりとみなす
pub const ON_TIME_SEC: f32 = 2.0;
/// 予定と実際の使用を対応づける幅（秒）
const MATCH_SEC: f32 = 10.0;

/// プランの枠とログのメンバーを結ぶ（プランの ID, ログの ID）。
/// ジョブまで決まっている枠は同じジョブの人と（同じジョブが2人なら名前が同じ人、なければ順番に）、
/// ロールだけの枠は残っている同じロールの人と。空き枠は結ばない
pub fn match_members(plan: &Plan, actual: &Plan) -> Vec<(String, String)> {
    let mut used: Vec<&str> = Vec::new();
    let mut map: Vec<(String, String)> = Vec::new();
    // 1. ジョブまで決まっている枠は、同じジョブの人と
    for m in plan.members.iter().filter(|m| m.has_job()) {
        let same_job: Vec<_> = actual.members.iter().filter(|a| a.job == m.job && !used.contains(&a.id.as_str())).collect();
        if let Some(a) = same_job.iter().find(|a| a.name == m.name).or(same_job.first()) {
            used.push(&a.id);
            map.push((m.id.clone(), a.id.clone()));
        }
    }
    // 2. ロールだけの枠は、残っている同じロールの人と（「DPS」の枠は DPS のだれとでも）。空き枠は結ばない
    for m in plan.members.iter().filter(|m| !m.has_job()) {
        let Some(slot) = m.slot_role else { continue };
        let fits = |a: &Member| match slot.role() {
            Some(r) => a.role() == Some(r),
            None => matches!(a.role(), Some(Role::Melee | Role::Ranged | Role::Caster)),
        };
        let cands: Vec<_> = actual.members.iter().filter(|a| fits(a) && !used.contains(&a.id.as_str())).collect();
        if let Some(a) = cands.iter().find(|a| a.name == m.name).or(cands.first()) {
            used.push(&a.id);
            map.push((m.id.clone(), a.id.clone()));
        }
    }
    map
}

/// ログの攻撃をプランの同じ攻撃とみなす幅（秒）。直前までのずれを引いたあとで比べる
const ALIGN_SEC: f32 = 6.0;

/// ログの時刻をプランの時刻に直すためのずれ（ログの時刻, その攻撃でのずれ）。
/// フェーズの移る早さは練習ごとに違い、絶では後半が数秒ずれる。攻撃どうしを名前で結んで、その差を測る。
/// 結び違いに引っぱられないよう、前後をあわせた5件の中央値にする
fn align_log(plan: &Plan, actual: &Plan) -> Vec<(f32, f32)> {
    let mut log: Vec<&BossEvent> = actual.events.iter().collect();
    log.sort_by(|a, b| a.time.total_cmp(&b.time));
    let mut used = vec![false; plan.events.len()];
    let mut raw: Vec<(f32, f32)> = Vec::new();
    for e in log {
        let recent = median(raw.iter().rev().take(5).map(|(_, d)| *d)).unwrap_or(0.0);
        let near = plan
            .events
            .iter()
            .enumerate()
            .filter(|(i, p)| !used[*i] && p.name == e.name)
            .map(|(i, p)| (i, e.time - p.time))
            .filter(|(_, d)| (d - recent).abs() <= ALIGN_SEC)
            .min_by(|a, b| (a.1 - recent).abs().total_cmp(&(b.1 - recent).abs()));
        if let Some((i, d)) = near {
            used[i] = true;
            raw.push((e.time, d));
        }
    }
    (0..raw.len())
        .map(|i| {
            let around = &raw[i.saturating_sub(2)..(i + 3).min(raw.len())];
            (raw[i].0, median(around.iter().map(|(_, d)| *d)).unwrap_or(0.0))
        })
        .collect()
}

/// ログの時刻を、いちばん近い攻撃でのずれを引いてプランの時刻に直す
fn to_plan_time(shifts: &[(f32, f32)], t: f32) -> f32 {
    let d = shifts.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).map_or(0.0, |(_, d)| *d);
    t - d
}

fn median(values: impl Iterator<Item = f32>) -> Option<f32> {
    let mut v: Vec<f32> = values.collect();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// 練習のログ（取り込んだプラン）と予定を照合する（倒れていた間は分からないものとして扱う）
pub fn compare_with_log(plan: &Plan, actual: &Plan) -> Review {
    compare(plan, actual, &[])
}

/// 練習の1回ぶんのログと予定を照合する。倒れていて使えなかったものは「未使用」と分ける
pub fn compare_pull(plan: &Plan, pull: &Pull) -> Review {
    compare(plan, &pull.plan, &pull.downs)
}

/// 何回かの練習をまとめた照合の結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PracticeSummary {
    pub pulls: usize,
    /// いちばん先まで進んだ回の、最後の時刻（プランの時間軸）
    pub deepest: Option<f32>,
    /// どの回にも同じジョブの人がいなくて照合できなかったメンバー（プランの ID）
    pub unmatched_members: Vec<String>,
    /// 2回以上ずれた配置（ずれた回数の多い順）
    pub habits: Vec<Habit>,
}

/// 何回かの練習を通して、2回以上ずれた配置を、ずれた回数の多い順に並べる。
/// 予定にない使用は、どの配置のことか決められないので数えない
pub fn summarize_practice(plan: &Plan, pulls: &[Pull]) -> PracticeSummary {
    let mut deepest: Option<f32> = None;
    let mut unmatched: Vec<String> = plan.members.iter().map(|m| m.id.clone()).collect();
    let mut out: Vec<Habit> = plan
        .placements
        .iter()
        .map(|p| Habit {
            placement_id: p.id.clone(),
            member_id: p.member_id.clone(),
            skill_id: p.skill_id.clone(),
            time: p.time,
            reached: 0,
            missing: 0,
            early: Vec::new(),
            late: Vec::new(),
            down: 0,
        })
        .collect();
    for pull in pulls {
        let r = compare_pull(plan, pull);
        deepest = deepest.into_iter().chain(r.until).reduce(f32::max);
        unmatched.retain(|m| r.unmatched_members.contains(m));
        for h in &mut out {
            if r.unmatched_members.contains(&h.member_id) {
                continue;
            }
            let kind = r.deviations.iter().find(|d| d.placement_id.as_ref() == Some(&h.placement_id)).map(|d| &d.kind);
            // ずれがなくて、ログの終わりより後の予定は、そこまで進んでいない
            if kind.is_none() && r.until.is_none_or(|u| h.time > u) {
                continue;
            }
            match kind {
                Some(DeviationKind::Down) => {
                    h.down += 1;
                    continue;
                }
                Some(DeviationKind::Missing) => h.missing += 1,
                Some(DeviationKind::Early(s)) => h.early.push(*s),
                Some(DeviationKind::Late(s)) => h.late.push(*s),
                Some(DeviationKind::Extra) | None => {}
            }
            h.reached += 1;
        }
    }
    out.retain(|h| h.off() >= 2);
    out.sort_by(|a, b| b.off().cmp(&a.off()).then(a.reached.cmp(&b.reached)).then(a.time.total_cmp(&b.time)));
    PracticeSummary { pulls: pulls.len(), deepest, unmatched_members: unmatched, habits: out }
}

/// メンバーはジョブで対応づける（同じジョブが2人なら名前が同じ人、なければ順番に）。
/// ジョブが決まっていない枠は、残っている同じロールの人と対応づける（docs/party-slots.md）。
/// ログの時刻は、攻撃を手がかりにプランの時間軸に直してから比べる（`align_log`）。
/// スキルごとに、時刻の近いものから対応づけ、ずれが ON_TIME_SEC を超えたら早い・遅い、対応がなければ未使用・予定外。時刻順
fn compare(plan: &Plan, actual: &Plan, downs: &[Down]) -> Review {
    let shifts = align_log(plan, actual);
    let until = actual.events.iter().map(|e| e.time).chain(actual.placements.iter().map(|p| p.time)).reduce(f32::max);
    let until = until.map(|t| to_plan_time(&shifts, t));
    let map = match_members(plan, actual);
    let unmatched_members: Vec<String> =
        plan.members.iter().filter(|m| !map.iter().any(|(pid, _)| pid == &m.id)).map(|m| m.id.clone()).collect();
    let is_down = |aid: &str, t: f32| {
        downs.iter().any(|d| {
            d.member_id == aid && to_plan_time(&shifts, d.from) <= t && d.to.is_none_or(|to| t < to_plan_time(&shifts, to))
        })
    };
    let mut out = Vec::new();
    for (pid, aid) in &map {
        let mut skills: Vec<&str> = plan.placements.iter().filter(|p| &p.member_id == pid).map(|p| p.skill_id.as_str()).collect();
        skills.extend(actual.placements.iter().filter(|p| &p.member_id == aid).map(|p| p.skill_id.as_str()));
        skills.sort();
        skills.dedup();
        for sid in skills {
            let planned: Vec<_> = plan.placements.iter().filter(|p| &p.member_id == pid && p.skill_id == sid).collect();
            let mut casts: Vec<f32> = actual.placements.iter().filter(|p| &p.member_id == aid && p.skill_id == sid).map(|p| to_plan_time(&shifts, p.time)).collect();
            // 予定と実際の組を、ずれの小さい順に決める
            let mut pairs: Vec<(usize, usize, f32)> = Vec::new();
            for (i, p) in planned.iter().enumerate() {
                for (j, t) in casts.iter().enumerate() {
                    let d = t - p.time;
                    if d.abs() <= MATCH_SEC {
                        pairs.push((i, j, d));
                    }
                }
            }
            pairs.sort_by(|a, b| a.2.abs().total_cmp(&b.2.abs()));
            let (mut pi, mut cj) = (vec![false; planned.len()], vec![false; casts.len()]);
            for (i, j, d) in pairs {
                if pi[i] || cj[j] {
                    continue;
                }
                pi[i] = true;
                cj[j] = true;
                if d.abs() > ON_TIME_SEC {
                    out.push(Deviation {
                        member_id: pid.clone(),
                        skill_id: sid.to_string(),
                        placement_id: Some(planned[i].id.clone()),
                        planned: Some(planned[i].time),
                        actual: Some(casts[j]),
                        kind: if d < 0.0 { DeviationKind::Early(-d) } else { DeviationKind::Late(d) },
                    });
                }
            }
            // ログが終わった後（全滅した後）の予定は、使えなかっただけなので数えない
            for (_, p) in planned.iter().enumerate().filter(|(i, p)| !pi[*i] && until.is_none_or(|u| p.time <= u)) {
                out.push(Deviation {
                    member_id: pid.clone(),
                    skill_id: sid.to_string(),
                    placement_id: Some(p.id.clone()),
                    planned: Some(p.time),
                    actual: None,
                    kind: if is_down(aid, p.time) { DeviationKind::Down } else { DeviationKind::Missing },
                });
            }
            casts.retain({
                let mut k = 0;
                move |_| {
                    let keep = !cj[k];
                    k += 1;
                    keep
                }
            });
            for t in casts {
                out.push(Deviation {
                    member_id: pid.clone(),
                    skill_id: sid.to_string(),
                    placement_id: None,
                    planned: None,
                    actual: Some(t),
                    kind: DeviationKind::Extra,
                });
            }
        }
    }
    out.sort_by(|a, b| a.planned.or(a.actual).unwrap_or(0.0).total_cmp(&b.planned.or(b.actual).unwrap_or(0.0)));
    Review { deviations: out, unmatched_members, until }
}

/// これより低い軽減率は「足りない」とみなす（画面の赤色と同じ基準）
pub const LOW_COVERAGE: f32 = 0.15;

/// 攻撃に対する軽減の効き具合。全体攻撃はパーティ全体、T強（全体でない）はタンクごとに見て一番よいもの。
/// 無敵は 1.0。戻り値は（軽減率, バリアがあるか）
pub fn event_coverage(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> (f32, bool) {
    if ev.tankbuster && !ev.raidwide {
        let mut best = 0.0f32;
        let mut barrier = false;
        for m in plan.members.iter().filter(|m| m.is_tank()) {
            let c = member_coverage_at(plan, book, &m.id, ev.time);
            barrier |= !c.barriers.is_empty();
            best = best.max(if c.invuln { 1.0 } else { c.for_type(ev.damage_type) });
        }
        (best, barrier)
    } else {
        let c = coverage_at(plan, book, ev.time);
        (c.for_type(ev.damage_type), !c.barriers.is_empty())
    }
}

/// 軽減が足りない攻撃（全体攻撃・T強のうち、軽減率が LOW_COVERAGE 未満でバリアもないもの）。時刻順
pub fn shortfalls<'a>(plan: &'a Plan, book: &SkillBook) -> Vec<&'a BossEvent> {
    // タンクがいない編成では、T強（全体でないもの）は数えない
    let has_tank = plan.members.iter().any(|m| m.is_tank());
    plan.events
        .iter()
        .filter(|e| e.raidwide || (e.tankbuster && has_tank))
        .filter(|e| {
            let (v, barrier) = event_coverage(plan, book, e);
            v < LOW_COVERAGE && !barrier
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparing_with_a_log_finds_missing_late_and_extra_uses() {
        let mut plan = Plan::default();
        plan.members.push(Member::with_job("m1", "MT", "PLD"));
        plan.add_placement("m1", "rampart", 20.0); // 21秒に使った → 予定どおり
        plan.add_placement("m1", "rampart", 120.0); // 126秒に使った → 6秒遅い
        let missed = plan.add_placement("m1", "reprisal", 60.0); // 使っていない
        let mut log = Plan::default();
        log.members.push(Member::with_job("x7", "キャラ", "PLD"));
        log.add_placement("x7", "rampart", 21.0);
        log.add_placement("x7", "rampart", 126.0);
        log.add_placement("x7", "pld_sheltron", 90.0); // 予定にない
        let r = compare_with_log(&plan, &log);
        assert!(r.unmatched_members.is_empty());
        assert_eq!(r.until, Some(126.0));
        let d = r.deviations;
        let kinds: Vec<_> = d.iter().map(|x| (x.skill_id.as_str(), x.kind.clone())).collect();
        assert_eq!(
            kinds,
            vec![
                ("reprisal", DeviationKind::Missing),
                ("pld_sheltron", DeviationKind::Extra),
                ("rampart", DeviationKind::Late(6.0)),
            ]
        );
        assert_eq!(d[0].placement_id.as_deref(), Some(missed.as_str()));
        assert!(d.iter().all(|x| x.member_id == "m1"), "メンバーはプランの ID で返す");
        // ログの後（全滅した後）の予定は未使用にしない
        let mut short_log = log.clone();
        short_log.placements.retain(|p| p.time < 50.0);
        let r = compare_with_log(&plan, &short_log);
        assert_eq!(r.until, Some(21.0));
        assert!(r.deviations.is_empty(), "21秒より後の予定は数えない: {:?}", r.deviations);
        // ジョブが合わないメンバーは「照合できなかった」に出す
        plan.members[0].job = "WAR".into();
        let r = compare_with_log(&plan, &log);
        assert_eq!(r.unmatched_members, vec!["m1".to_string()]);
    }

    #[test]
    fn candidates_offer_usable_skills_not_already_active() {
        use crate::plan::BossEvent;
        let book = SkillBook::bundled();
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.members.push(Member::with_job("m2", "H1", "WHM"));
        p.events.push(BossEvent {
            id: "e1".into(),
            time: 20.0,
            name: "全体".into(),
            damage_type: DamageType::Magic,
            raidwide: true,
            tankbuster: false,
            memo: String::new(),
            hits: None,
            max_damage: None,
            party_damage: None,
            tank_damage: None,
        });
        let ev = p.events[0].clone();
        let ids = |p: &Plan| candidates(p, &book, &ev).into_iter().map(|c| c.skill_id).collect::<Vec<_>>();
        let all = ids(&p);
        assert!(all.contains(&"reprisal".to_string()));
        assert!(!all.contains(&"rampart".to_string()), "自己軽減は全体攻撃の候補にしない");
        assert!(candidates(&p, &book, &ev).iter().all(|c| c.time == 19.0));
        // 置いたら候補から消える
        p.add_placement("m1", "reprisal", 19.0);
        assert!(!ids(&p).contains(&"reprisal".to_string()));
        // リキャスト中なら出さない（直前に別の時刻で使っている）
        let mut q = p.clone();
        q.placements.clear();
        q.add_placement("m1", "reprisal", 5.0);
        assert!(!ids(&q).contains(&"reprisal".to_string()));
    }

    #[test]
    fn replacing_events_moves_assignments_with_their_attack() {
        use crate::plan::BossEvent;
        let book = SkillBook::bundled();
        let ev = |id: &str, name: &str, time: f32| BossEvent {
            id: id.into(),
            time,
            name: name.into(),
            damage_type: DamageType::Magic,
            raidwide: true,
            tankbuster: false,
            memo: String::new(),
            hits: None,
            max_damage: None,
            party_damage: None,
            tank_damage: None,
        };
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.events.push(ev("e1", "全体A", 20.0));
        p.events.push(ev("e2", "全体B", 60.0));
        let a = p.add_placement("m1", "reprisal", 18.0); // 全体A の2秒前
        let b = p.add_placement("m1", "rampart", 59.0); // 全体B の1秒前
        // 取り直したログ: 全体A は2秒遅く、全体B はなくなった
        let mut new = Plan::default();
        new.events.push(ev("x1", "全体A", 22.0));
        let (moved, orphaned) = replace_events(&mut p, &book, new);
        assert_eq!((moved, orphaned), (1, 1));
        assert_eq!(p.placement(&a).unwrap().time, 20.0, "ずれ（-2秒）を保って動く");
        assert_eq!(p.placement(&b).unwrap().time, 59.0, "攻撃が消えた割り当てはそのまま");
        assert_eq!(p.events.len(), 1);
        assert_eq!(p.events[0].id, "e1", "ID を引き継ぐ");
    }

    #[test]
    fn replacing_events_anchors_to_the_attack_the_skill_was_placed_for() {
        use crate::plan::BossEvent;
        let book = SkillBook::bundled();
        let ev = |id: &str, name: &str, time: f32, rw: bool| BossEvent {
            id: id.into(),
            time,
            name: name.into(),
            damage_type: DamageType::Magic,
            raidwide: rw,
            tankbuster: false,
            memo: String::new(),
            hits: None,
            max_damage: None,
            party_damage: None,
            tank_damage: None,
        };
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.events.push(ev("e1", "小技", 30.0, false));
        p.events.push(ev("e2", "全体", 45.0, true));
        // 小技の1秒前に置いた、効果20秒のスキル（効果中に全体攻撃も来る）
        let id = p.add_placement("m1", "rampart", 29.0);
        let mut new = Plan::default();
        new.events.push(ev("x1", "小技", 31.0, false));
        new.events.push(ev("x2", "全体", 49.0, true));
        replace_events(&mut p, &book, new);
        assert_eq!(p.placement(&id).unwrap().time, 30.0, "合わせて置いた小技（+1秒）に付いて動く");
    }

    #[test]
    fn shortfalls_find_weak_raidwides_and_busters() {
        use crate::plan::BossEvent;
        let book = SkillBook::bundled();
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        let ev = |id: &str, time: f32, rw: bool, tb: bool| BossEvent {
            id: id.into(),
            time,
            name: id.into(),
            damage_type: DamageType::Magic,
            raidwide: rw,
            tankbuster: tb,
            memo: String::new(),
            hits: None,
            max_damage: None,
            party_damage: None,
            tank_damage: None,
        };
        p.events.push(ev("rw", 20.0, true, false));
        p.events.push(ev("tb", 60.0, false, true));
        p.events.push(ev("small", 80.0, false, false));
        let ids = |p: &Plan| shortfalls(p, &book).iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&p), vec!["rw", "tb"], "小さな攻撃は対象外");
        p.add_placement("m1", "rampart", 58.0); // ランパート 20%（自己）→ T強は足りる
        p.add_placement("m1", "reprisal", 18.0); // リプライザル 10% → 全体はまだ足りない
        assert_eq!(ids(&p), vec!["rw"]);
        p.add_placement("m1", "pld_divine_veil", 19.0); // バリアがあれば足りるとみなす
        assert!(ids(&p).is_empty());
    }

    #[test]
    fn survival_counts_mitigation_barriers_and_invulns() {
        use crate::plan::BossEvent;
        let book = SkillBook::bundled();
        let mut p = Plan::default();
        let mut mt = Member::with_job("m1", "MT", "PLD");
        mt.max_hp = Some(200_000);
        let mut h1 = Member::with_job("m2", "H1", "SCH");
        h1.max_hp = Some(100_000);
        p.members.push(mt);
        p.members.push(h1);
        p.members.push(Member::with_job("m3", "H2", "WHM")); // HP はログにない → 同じロールの H1 の値
        p.members.push(Member::with_job("m4", "D1", "")); // 空き枠 → 判定しない
        let ev = |id: &str, time: f32, rw: bool, tb: bool, dmg: Option<u64>| BossEvent {
            id: id.into(),
            time,
            name: id.into(),
            damage_type: DamageType::Magic,
            raidwide: rw,
            tankbuster: tb,
            memo: String::new(),
            hits: None,
            max_damage: dmg,
            party_damage: None,
            tank_damage: None,
        };
        p.events.push(ev("rw", 20.0, true, false, Some(120_000)));
        p.events.push(ev("tb", 60.0, false, true, Some(300_000)));
        p.events.push(ev("manual", 80.0, true, false, None));
        let get = |p: &Plan, id: &str| survival(p, &book, p.event(id).unwrap());
        let rw = get(&p, "rw");
        assert_eq!(rw.len(), 3, "空き枠は出さない");
        let h2 = rw.iter().find(|s| s.member_id == "m3").unwrap();
        assert_eq!(h2.max_hp, 100_000);
        assert!(h2.lethal());
        assert_eq!(lethal_events(&p, &book).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["rw", "tb"]);
        assert!(get(&p, "manual").is_empty(), "ダメージの分からない攻撃は判定しない");
        // タンク以外・タンクのダメージがログで分かれば、そちらを使う
        p.event_mut("rw").unwrap().party_damage = Some(90_000);
        p.event_mut("rw").unwrap().tank_damage = Some(250_000);
        let rw = get(&p, "rw");
        assert!(!rw.iter().find(|s| s.member_id == "m3").unwrap().lethal());
        assert!(rw.iter().find(|s| s.member_id == "m1").unwrap().lethal());
        p.event_mut("rw").unwrap().party_damage = None;
        p.event_mut("rw").unwrap().tank_damage = None;
        // ギミックで決まる一撃（9,999,999）は判定しない
        p.event_mut("tb").unwrap().max_damage = Some(SCRIPTED_DAMAGE);
        assert!(get(&p, "tb").is_empty());
        p.event_mut("tb").unwrap().max_damage = Some(300_000);

        // リプライザル 10%: 108,000 → まだ 100,000 を超える。必要な軽減は約 7.4%
        p.add_placement("m1", "reprisal", 18.0);
        let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
        assert_eq!(h2.damage, 108_000);
        let need = h2.needed_mitigation().unwrap();
        assert!((need - 0.0741).abs() < 0.001, "{need}");
        // ディヴァインヴェール（スキル定義の目安: 最大 HP の 10%）で生き残るが、余裕がない
        p.add_placement("m1", "pld_divine_veil", 19.0);
        let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
        assert_eq!(h2.barrier, 10_000);
        assert_eq!(h2.remaining, 2_000);
        assert!(!h2.lethal() && h2.risky());
        // ログで測ったバリアの量が優先
        p.barriers.insert("pld_divine_veil".into(), 30_000);
        let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
        assert_eq!(h2.remaining, 22_000);
        assert!(!h2.risky());
        // 量の分からないバリアは数えず、名前を返す
        p.add_placement("m2", "sch_succor", 15.0);
        let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
        assert_eq!(h2.unknown_barriers, vec!["sch_succor".to_string()]);

        // 最大 HP が増える効果（スリル・オブ・バトル +20%）
        let mut war = p.clone();
        war.members[0].job = "WAR".into();
        war.add_placement("m1", "war_thrill", 55.0);
        let tb = get(&war, "tb");
        assert_eq!(tb[0].max_hp, 240_000);
        // T強はタンクだけ。無敵なら死なない
        let tb = get(&p, "tb");
        assert_eq!(tb.len(), 1);
        assert!(tb[0].lethal());
        p.add_placement("m1", "pld_hallowed", 58.0);
        assert!(!get(&p, "tb")[0].lethal());
        assert!(lethal_events(&p, &book).is_empty());
    }

    #[test]
    fn replacing_events_takes_max_hp_and_barriers_from_the_log() {
        let book = SkillBook::bundled();
        let mut p = Plan::default();
        p.members.push(Member::with_job("t1", "MT", "PLD"));
        p.add_member("D1", Some(crate::plan::SlotRole::Dps));
        let mut log = Plan::default();
        let mut a = Member::with_job("x1", "MT", "PLD");
        a.max_hp = Some(230_000);
        let mut b = Member::with_job("x2", "D1", "NIN");
        b.max_hp = Some(150_000);
        log.members = vec![a, b];
        log.barriers.insert("pld_divine_veil".into(), 25_000);
        replace_events(&mut p, &book, log);
        assert_eq!(p.members[0].max_hp, Some(230_000));
        assert_eq!(p.members[1].max_hp, Some(150_000), "ロールだけの枠も、結べた人の HP");
        assert_eq!(p.barriers.get("pld_divine_veil"), Some(&25_000));
    }

    #[test]
    fn tank_limit_break_counts_as_party_mitigation() {
        let book = SkillBook::bundled();
        let mut p = plan_with("DRK");
        assert!(book.for_job("DRK").iter().any(|s| s.id == "drk_lb3" && s.name == "ダークフォース"));
        assert!(!book.for_job("PLD").iter().any(|s| s.id == "drk_lb3"), "LB3 はジョブごと");
        p.add_placement("m1", "drk_lb3", 10.0);
        assert!((coverage_at(&p, &book, 15.0).magic - 0.8).abs() < 1e-4);
        assert_eq!(coverage_at(&p, &book, 18.7).magic, 0.0, "8秒（と効果が付くまでの遅れ）で切れる");
        // リキャストの判定はしない（ゲージ次第なので続けて置いても競合にしない）
        p.add_placement("m1", "drk_lb3", 12.0);
        assert!(conflicts(&p, &book).is_empty());
    }

    fn plan_with(job: &str) -> Plan {
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "A", job));
        p.members.push(Member::with_job("m2", "B", job));
        p
    }

    #[test]
    fn simple_recast() {
        let book = SkillBook::bundled();
        let mut p = plan_with("GNB");
        p.add_placement("m1", "reprisal", 10.0);
        let bad = p.add_placement("m1", "reprisal", 50.0);
        p.add_placement("m1", "reprisal", 75.0); // 10+60=70 以降なのでOK…ではなく、50が不成立扱いなので 70 以降でOK
        let c = conflicts(&p, &book);
        assert_eq!(c, vec![Conflict { placement_id: bad, available_at: 70.0 }]);
    }

    #[test]
    fn members_are_independent() {
        let book = SkillBook::bundled();
        let mut p = plan_with("GNB");
        p.add_placement("m1", "reprisal", 10.0);
        p.add_placement("m2", "reprisal", 20.0);
        assert!(conflicts(&p, &book).is_empty());
    }

    #[test]
    fn charges() {
        let book = SkillBook::bundled();
        let mut p = plan_with("DRK");
        // オブレーション: 60秒 2チャージ
        p.add_placement("m1", "drk_oblation", 0.0);
        p.add_placement("m1", "drk_oblation", 5.0);
        let bad = p.add_placement("m1", "drk_oblation", 30.0);
        p.add_placement("m1", "drk_oblation", 60.0); // 1チャージ戻る
        let c = conflicts(&p, &book);
        assert_eq!(c, vec![Conflict { placement_id: bad, available_at: 60.0 }]);
    }

    #[test]
    fn shared_group() {
        let book = SkillBook::bundled();
        let mut p = plan_with("WAR");
        // 原初の血気と原初の猛りはリキャスト共有
        p.add_placement("m1", "war_bloodwhetting", 0.0);
        let bad = p.add_placement("m1", "war_nascent_flash", 10.0);
        let c = conflicts(&p, &book);
        assert_eq!(c, vec![Conflict { placement_id: bad, available_at: 25.0 }]);
    }

    #[test]
    fn availability_checks() {
        let book = SkillBook::bundled();
        let mut p = plan_with("GNB");
        p.add_placement("m1", "reprisal", 100.0);
        assert_eq!(
            availability(&p, &book, "m1", "reprisal", 120.0, None),
            Availability::Recasting { ready_at: 160.0 }
        );
        assert_eq!(
            availability(&p, &book, "m1", "reprisal", 60.0, None),
            Availability::BreaksLater { later_use: 100.0 }
        );
        assert!(matches!(
            availability(&p, &book, "m1", "reprisal", 30.0, None),
            Availability::Ready { .. }
        ));
        assert!(matches!(
            availability(&p, &book, "m2", "reprisal", 120.0, None),
            Availability::Ready { .. }
        ));
    }

    #[test]
    fn coverage_stacks_multiplicatively_and_dedupes() {
        let book = SkillBook::bundled();
        let mut p = plan_with("GNB");
        p.add_placement("m1", "reprisal", 0.0);
        p.add_placement("m2", "reprisal", 0.0); // 重複は無効
        p.add_placement("m1", "gnb_heart_of_light", 0.0);
        let c = coverage_at(&p, &book, 5.0);
        assert!((c.physical - 0.10).abs() < 1e-4);
        assert!((c.magic - (1.0 - 0.9 * 0.9)).abs() < 1e-4);
        assert_eq!(c.mitigations.len(), 2);
        // 効果時間外
        let c2 = coverage_at(&p, &book, 20.0);
        assert_eq!(c2.mitigations.len(), 0);
    }

    #[test]
    fn member_coverage_includes_self_and_targeted() {
        let book = SkillBook::bundled();
        let mut p = plan_with("GNB");
        p.add_placement("m1", "rampart", 0.0); // m1 自己 20%
        let cor = p.add_placement("m2", "gnb_corundum", 0.0); // m2 → m1 に単体 15%
        p.placement_mut(&cor).unwrap().target = Some("m1".into());
        p.add_placement("m2", "gnb_camouflage", 0.0); // m2 自己（m1 には効かない）
        p.add_placement("m2", "reprisal", 0.0); // 全体 10%
        let c = member_coverage_at(&p, &book, "m1", 3.0);
        let expect = 1.0 - 0.8 * 0.85 * 0.9;
        assert!((c.physical - expect).abs() < 1e-4, "{}", c.physical);
        let c2 = member_coverage_at(&p, &book, "m2", 3.0);
        assert!((c2.physical - (1.0 - 0.9 * 0.9)).abs() < 1e-4);
        p.add_placement("m1", "gnb_superbolide", 2.0);
        assert!(member_coverage_at(&p, &book, "m1", 3.0).invuln);
    }

    /// ジョブが決まっていない枠は、ログの同じロールの人と照合する
    #[test]
    fn compare_matches_undecided_slots_by_role() {
        let mut plan = Plan::default();
        plan.add_member("D1", Some(crate::plan::SlotRole::Caster));
        plan.add_member("D2", Some(crate::plan::SlotRole::Dps));
        plan.add_member("D3", None);
        let mut log = Plan::default();
        log.members.push(Member::with_job("a1", "x", "RDM"));
        log.members.push(Member::with_job("a2", "y", "DRG"));
        let r = compare_with_log(&plan, &log);
        // キャスターの枠は赤魔、DPS の枠は竜騎士と結ばれる。空き枠は結ばない
        assert_eq!(r.unmatched_members, vec![plan.members[2].id.clone()]);
    }

    fn boss(plan: &mut Plan, name: &str, time: f32) {
        plan.add_event(name, time, DamageType::Magic);
    }

    /// 後半のフェーズが丸ごと4秒遅れたログでも、攻撃に合わせて使っていれば予定どおり
    #[test]
    fn a_later_phase_is_not_a_late_use() {
        let mut plan = Plan::default();
        plan.members.push(Member::with_job("m1", "MT", "PLD"));
        let mut log = plan.clone();
        for i in 0..6 {
            boss(&mut plan, &format!("前半{i}"), 10.0 + 10.0 * i as f32);
            boss(&mut log, &format!("前半{i}"), 10.0 + 10.0 * i as f32);
            boss(&mut plan, &format!("後半{i}"), 110.0 + 10.0 * i as f32);
            boss(&mut log, &format!("後半{i}"), 114.0 + 10.0 * i as f32);
        }
        plan.add_placement("m1", "reprisal", 19.0);
        plan.add_placement("m1", "reprisal", 129.0);
        plan.add_placement("m1", "rampart", 139.0);
        log.add_placement("m1", "reprisal", 19.0);
        log.add_placement("m1", "reprisal", 133.0); // 4秒遅れた攻撃に合わせた → 予定どおり
        log.add_placement("m1", "rampart", 148.0); // 攻撃に対しても5秒遅い
        let r = compare_with_log(&plan, &log);
        assert_eq!(r.deviations.len(), 1, "{:?}", r.deviations);
        assert_eq!(r.deviations[0].skill_id, "rampart");
        assert_eq!(r.deviations[0].kind, DeviationKind::Late(5.0));
    }

    #[test]
    fn habits_count_misses_over_pulls() {
        let mut plan = Plan::default();
        plan.members.push(Member::with_job("m1", "MT", "PLD"));
        boss(&mut plan, "全体", 30.0);
        boss(&mut plan, "最後", 200.0);
        let early = plan.add_placement("m1", "reprisal", 29.0);
        let deep = plan.add_placement("m1", "rampart", 199.0);
        // 使った時刻（None なら使わない）と、ログの終わりを決めて1回ぶんを作る
        let pull = |reprisal: Option<f32>, end: f32| {
            let mut log = Plan { members: plan.members.clone(), ..Default::default() };
            boss(&mut log, "全体", 30.0);
            boss(&mut log, "おわり", end);
            if let Some(t) = reprisal {
                log.add_placement("m1", "reprisal", t);
            }
            Pull { plan: log, downs: vec![] }
        };
        let mut dead = pull(None, 60.0);
        dead.downs.push(Down { member_id: "m1".into(), from: 20.0, to: Some(50.0) });
        let pulls = [pull(None, 60.0), pull(Some(35.0), 60.0), pull(Some(29.5), 210.0), dead, pull(Some(29.0), 20.0)];
        let summary = summarize_practice(&plan, &pulls);
        assert_eq!((summary.pulls, summary.deepest), (5, Some(210.0)));
        assert!(summary.unmatched_members.is_empty());
        let h = summary.habits;
        // 200秒まで進んだのは1回だけ。1回の未使用は「よくずれる」に入れない
        assert_eq!(h.iter().map(|h| h.placement_id.clone()).collect::<Vec<_>>(), vec![early]);
        assert!(!h.iter().any(|h| h.placement_id == deep));
        assert_eq!((h[0].reached, h[0].missing, h[0].late.len(), h[0].down), (4, 1, 1, 1));
        assert_eq!(h[0].off(), 2);
    }
}
