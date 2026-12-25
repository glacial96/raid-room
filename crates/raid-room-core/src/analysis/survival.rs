//! HP とバリアで生き残れるかの判定（docs/specs/hp-check.md）。

use super::*;

/// これ以上のダメージは、ギミックで決まる一撃（9,999,999）とみなす
pub const SCRIPTED_DAMAGE: u64 = 9_999_999;

/// 安全の余裕。残りの HP が最大 HP のこれより少なければ「危ない」
pub const HP_MARGIN: f32 = 0.05;

/// 1人が1つの攻撃を受けたときの見込み（docs/specs/hp-check.md）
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

/// 攻撃を受ける人ごとの見込み。全体攻撃はメンバー全員、T強（全体でない）は受けるタンク（分からなければタンク全員）。
/// ダメージが分からない攻撃（ログにない攻撃）と、最大 HP が分からない人は出さない。
/// HP は攻撃ごとに満タンから計算する（直前のダメージは持ち越さない）
pub fn survival(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> Vec<Survival> {
    // 9,999,999 はギミックで決まる一撃（防ぎ方が軽減ではない）なので判定しない
    let Some(top) = ev.max_damage.filter(|&d| d > 0 && d < SCRIPTED_DAMAGE) else { return Vec::new() };
    if !(ev.raidwide || ev.tankbuster) {
        return Vec::new();
    }
    let tank_only = ev.tankbuster && !ev.raidwide;
    let takers = plan.takers(ev);
    let takes = |m: &Member| takers.as_ref().map_or(m.is_tank(), |t| t.iter().any(|x| x.id == m.id));
    let mut out = Vec::new();
    for m in plan.members.iter().filter(|m| !tank_only || takes(m)) {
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
            if s.kind != Kind::Barrier
                && let Some(&b) = plan.barriers.get(&s.id)
            {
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

/// 攻撃の判定に使う1人。受ける人のうち、いちばん危ない人（残りの HP が最大 HP に対していちばん少ない人）。
/// だれが受けるか分からない T強（全体でない）は、いちばん耐えられるタンク（無敵や軽減を入れた人が受ける前提）。
/// 判定できなければ None
pub fn worst_survival(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> Option<Survival> {
    worst_of(plan, ev, survival(plan, book, ev))
}

/// `worst_survival` で選ぶ1人を、受けた人が分かっている `rows` から選ぶ
pub fn worst_of(plan: &Plan, ev: &BossEvent, rows: Vec<Survival>) -> Option<Survival> {
    let ratio = |s: &Survival| if s.invuln { f64::INFINITY } else { s.remaining as f64 / s.max_hp as f64 };
    let rows = rows.into_iter();
    if ev.tankbuster && !ev.raidwide && plan.takers(ev).is_none() {
        rows.max_by(|a, b| ratio(a).total_cmp(&ratio(b)))
    } else {
        rows.min_by(|a, b| ratio(a).total_cmp(&ratio(b)))
    }
}

/// 誰かが死ぬ見込みの攻撃。時刻順
pub fn lethal_events<'a>(plan: &'a Plan, book: &SkillBook) -> Vec<&'a BossEvent> {
    plan.events.iter().filter(|e| worst_survival(plan, book, e).is_some_and(|s| s.lethal())).collect()
}
