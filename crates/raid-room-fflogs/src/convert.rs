//! FF Logs の生データ → 軽減プラン。

use std::collections::{BTreeMap, HashMap, HashSet};

use raid_room_core::job::{Role, job_from_fflogs, role_of};
use raid_room_core::{AUTO_ATTACK, Autos, BossEvent, DamageType, Member, Phase, Placement, Plan, SkillBook};
use serde_json::Value;

use crate::api::RawFight;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// 被弾のない敵の詠唱（ギミック名）も取り込む
    pub include_casts: bool,
    /// リキャストのない回復魔法の使用も取り込む。照合と、ログを映す画面ではいつも入れる
    /// （入れないと、予定に置いた回復魔法が「使わなかった」になる）
    pub heal_spells: bool,
}

#[derive(Debug, Default)]
pub struct Report {
    pub plan: Plan,
    /// 取り込めたスキル使用数
    pub matched_casts: usize,
    /// 倒れていた間（照合で「未使用」と分ける）
    pub downs: Vec<raid_room_core::Down>,
}

struct Actor {
    kind: String,
    sub: String,
    pet_owner: Option<i64>,
}

fn role_rank(job: &str) -> u8 {
    match job {
        "WHM" | "AST" => 10,
        "SCH" | "SGE" => 11,
        _ => match role_of(job) {
            Some(Role::Tank) => 0,
            Some(Role::Healer) => 12,
            Some(Role::Melee) => 20,
            Some(Role::Ranged) => 30,
            Some(Role::Caster) => 40,
            None => 99,
        },
    }
}

fn damage_type(ability_type: &str) -> DamageType {
    match ability_type {
        "128" => DamageType::Physical,
        "1024" => DamageType::Magic,
        "32" => DamageType::Unique,
        _ => DamageType::Unknown,
    }
}

/// オートアタックか。ログでは、どのボスのものも「攻撃」という名前
fn is_auto(name: &str) -> bool {
    name == "攻撃"
}

/// これ以上あいたら、オートアタックの別の区間とみなす（ミリ秒）。公開ログ6本で、1戦闘 43〜181発が 8〜26 区間になった
const AUTOS_GAP_MS: f64 = 8000.0;
/// 同じ敵のこれより近い被弾は、1回の攻撃が何人かに当たったもの（ミリ秒）
const SAME_SWING_MS: f64 = 300.0;

fn ignored_name(name: &str) -> bool {
    name.is_empty() || is_auto(name) || name.starts_with("unknown_") || name.starts_with("Unknown") || name == "Combined DoTs"
}

fn round1(t: f64) -> f32 {
    ((t * 10.0).round() / 10.0) as f32
}

pub fn to_plan(raw: &RawFight, book: &SkillBook, opts: &Options) -> Report {
    let actors: HashMap<i64, Actor> = raw
        .actors
        .iter()
        .filter_map(|a| {
            Some((
                a["id"].as_i64()?,
                Actor {
                    kind: a["type"].as_str().unwrap_or_default().into(),
                    sub: a["subType"].as_str().unwrap_or_default().into(),
                    pet_owner: a["petOwner"].as_i64(),
                },
            ))
        })
        .collect();
    let abilities: HashMap<i64, (String, String)> = raw
        .abilities
        .iter()
        .filter_map(|a| {
            Some((a["gameID"].as_i64()?, (a["name"].as_str()?.to_string(), a["type"].as_str().unwrap_or_default().to_string())))
        })
        .collect();
    let rel = |ts: f64| round1((ts - raw.start) / 1000.0);

    let mut plan = Plan { title: format!("{}（FF Logs）", clean_fight_name(&raw.fight_name)), ..Default::default() };

    // ─── メンバー ───
    let mut players: Vec<(i64, &'static str)> = raw
        .friendly_players
        .iter()
        .filter_map(|id| {
            let a = actors.get(id)?;
            if a.kind != "Player" {
                return None;
            }
            Some((*id, job_from_fflogs(&a.sub)?))
        })
        .collect();
    players.sort_by_key(|(_, job)| role_rank(job));
    let mut member_of: HashMap<i64, String> = HashMap::new();
    let mut tanks: HashSet<i64> = HashSet::new();
    for (actor_id, job) in &players {
        if role_of(job) == Some(Role::Tank) {
            tanks.insert(*actor_id);
        }
        let id = plan.new_id("m");
        member_of.insert(*actor_id, id.clone());
        plan.members.push(Member::with_job(id, "", *job));
    }
    // キャラクターの名前は使わない。列はジョブで呼ぶ
    plan.label_members();
    let n_members = plan.members.len();

    // ─── フェーズ ───
    let phase_name: HashMap<u32, &str> = raw.phase_names.iter().map(|(i, n)| (*i, n.as_str())).collect();
    for (id, ts) in &raw.phase_transitions {
        let name = phase_name.get(id).map(|n| n.split(':').next().unwrap_or(n).trim().to_string()).unwrap_or_else(|| format!("P{id}"));
        let pid = plan.new_id("ph");
        plan.phases.push(Phase { id: pid, name, start: rel(*ts), logged: None });
    }

    // ─── ボスの攻撃（被弾をまとめる） ───
    struct Cluster {
        ability: i64,
        start: f64,
        targets: HashSet<i64>,
        max: f64,
        /// 受けた人ごとの軽減前のダメージ（同じ人が何度か受けたら大きい方）
        per_target: HashMap<i64, f64>,
    }
    let mut hits: Vec<&Value> = raw
        .damage_taken
        .iter()
        .filter(|e| e["type"] == "damage" && e["tick"].as_bool() != Some(true))
        .filter(|e| e["targetID"].as_i64().is_some_and(|t| member_of.contains_key(&t)))
        // 味方からのダメージ（ボーライドで自分の HP を減らすなど）は攻撃ではない
        .filter(|e| !e["sourceID"].as_i64().and_then(|s| actors.get(&s)).is_some_and(|a| a.kind == "Player" || a.kind == "Pet"))
        .collect();
    hits.sort_by(|a, b| a["timestamp"].as_f64().unwrap_or(0.0).total_cmp(&b["timestamp"].as_f64().unwrap_or(0.0)));
    let (autos, hits): (Vec<&Value>, Vec<&Value>) =
        hits.into_iter().partition(|e| e["abilityGameID"].as_i64().and_then(|a| abilities.get(&a)).is_some_and(|(n, _)| is_auto(n)));
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut open: HashMap<i64, usize> = HashMap::new();
    for e in hits {
        let Some(ab) = e["abilityGameID"].as_i64() else { continue };
        let Some((name, ty)) = abilities.get(&ab) else { continue };
        if ignored_name(name) || ty == "1" {
            continue;
        }
        let ts = e["timestamp"].as_f64().unwrap_or(0.0);
        let dmg = raw_damage(e);
        let target = e["targetID"].as_i64().unwrap_or(0);
        let i = match open.get(&ab) {
            Some(&i) if ts - clusters[i].start < 1000.0 => i,
            _ => {
                open.insert(ab, clusters.len());
                clusters.push(Cluster { ability: ab, start: ts, targets: HashSet::new(), max: 0.0, per_target: HashMap::new() });
                clusters.len() - 1
            }
        };
        let c = &mut clusters[i];
        c.targets.insert(target);
        c.max = c.max.max(dmg);
        let v = c.per_target.entry(target).or_default();
        *v = v.max(dmg);
    }
    let raidwide_min = n_members.saturating_sub(2).max(4);
    let mut damage_abilities: Vec<(String, f64)> = Vec::new();
    for c in &clusters {
        let (name, ty) = &abilities[&c.ability];
        let raidwide = c.targets.len() >= raidwide_min;
        let tankbuster = !raidwide && c.targets.len() <= 2 && c.targets.iter().all(|t| tanks.contains(t)) && c.max >= 150_000.0;
        damage_abilities.push((name.clone(), c.start));
        let id = plan.new_id("e");
        plan.events.push(BossEvent {
            id,
            time: rel(c.start),
            name: name.clone(),
            damage_type: damage_type(ty),
            raidwide,
            tankbuster,
            memo: String::new(),
            hits: Some(c.targets.len() as u32),
            max_damage: Some(c.max.round().max(0.0) as u64),
            party_damage: lower_median(c.per_target.iter().filter(|(t, _)| !tanks.contains(t)).map(|(_, d)| *d)),
            tank_damage: {
                let tank_hits = c.per_target.iter().filter(|(t, _)| tanks.contains(t)).map(|(_, d)| *d);
                // T強は受けたタンクの最大、全体攻撃は小さい側（片方だけギミックで大きく受けたときに引っぱられないように）
                if tankbuster { tank_hits.filter(|d| *d > 0.0).reduce(f64::max).map(|d| d.round() as u64) } else { lower_median(tank_hits) }
            },
            autos: None,
            // T強を受けた人（枠の並び順）
            takers: plan
                .members
                .iter()
                .filter(|m| tankbuster && c.targets.iter().any(|t| member_of.get(t) == Some(&m.id)))
                .map(|m| m.id.clone())
                .collect(),
            logged: None,
        });
    }

    // ─── オートアタック（続いている区間を1件に。docs/specs/auto-attacks.md） ───
    let ts = |e: &Value| e["timestamp"].as_f64().unwrap_or(0.0);
    for run in autos.chunk_by(|a, b| ts(b) - ts(a) < AUTOS_GAP_MS) {
        let (start, end) = (ts(run[0]), ts(run[run.len() - 1]));
        let mut last_swing: HashMap<Option<i64>, f64> = HashMap::new();
        let mut count = 0;
        for e in run {
            let swing = last_swing.entry(e["sourceID"].as_i64()).or_insert(f64::MIN);
            if ts(e) - *swing >= SAME_SWING_MS {
                *swing = ts(e);
                count += 1;
            }
        }
        let targets: HashSet<i64> = run.iter().filter_map(|e| e["targetID"].as_i64()).collect();
        let is_tank = |e: &Value| e["targetID"].as_i64().is_some_and(|t| tanks.contains(&t));
        let (on_tanks, on_others): (Vec<&Value>, Vec<&Value>) = run.iter().copied().partition(|e| is_tank(e));
        let usual = |hits: Vec<&Value>| lower_median(hits.into_iter().map(raw_damage));
        let ty = run[0]["abilityGameID"].as_i64().and_then(|a| abilities.get(&a)).map_or("", |(_, ty)| ty);
        let id = plan.new_id("e");
        plan.events.push(BossEvent {
            id,
            time: rel(start),
            name: AUTO_ATTACK.into(),
            damage_type: damage_type(ty),
            raidwide: false,
            tankbuster: false,
            memo: String::new(),
            hits: Some(targets.len() as u32),
            max_damage: run.iter().map(|e| raw_damage(e)).reduce(f64::max).map(|d| d.round().max(0.0) as u64),
            party_damage: usual(on_others),
            tank_damage: usual(on_tanks),
            // 受けたタンク（枠の並び順）。途中で交代していれば2人
            takers: (plan.members.iter())
                .filter(|m| targets.iter().any(|t| tanks.contains(t) && member_of.get(t) == Some(&m.id)))
                .map(|m| m.id.clone())
                .collect(),
            autos: Some(Autos { secs: round1((end - start) / 1000.0), count }),
            logged: None,
        });
    }

    // ─── 被弾のない詠唱（ギミック名） ───
    if opts.include_casts {
        let mut last_by_name: HashMap<String, f64> = HashMap::new();
        for e in raw.enemy_casts.iter().filter(|e| e["type"] == "cast") {
            let Some(src) = e["sourceID"].as_i64() else { continue };
            if actors.get(&src).is_some_and(|a| a.kind == "Player" || a.kind == "Pet") {
                continue;
            }
            let Some(ab) = e["abilityGameID"].as_i64() else { continue };
            let Some((name, _)) = abilities.get(&ab) else { continue };
            if ignored_name(name) {
                continue;
            }
            let ts = e["timestamp"].as_f64().unwrap_or(0.0);
            // 同名の攻撃の被弾が前後にあるならそちらで表現済み（詠唱と被弾でIDが違うことがあるので名前で照合）
            if damage_abilities.iter().any(|(n, t)| n == name && *t >= ts - 5000.0 && *t <= ts + 15000.0) {
                continue;
            }
            if last_by_name.get(name).is_some_and(|t| ts - t < 3000.0) {
                continue;
            }
            last_by_name.insert(name.clone(), ts);
            let id = plan.new_id("e");
            plan.events.push(BossEvent {
                id,
                time: rel(ts),
                name: name.clone(),
                damage_type: DamageType::Unknown,
                raidwide: false,
                tankbuster: false,
                memo: String::new(),
                hits: Some(0),
                max_damage: None,
                party_damage: None,
                tank_damage: None,
                takers: Vec::new(),
                autos: None,
                logged: None,
            });
        }
    }

    // ─── プレイヤーのスキル使用 ───
    let mut matched = 0;
    for e in raw.player_casts.iter().filter(|e| e["type"] == "cast") {
        let Some(mut src) = e["sourceID"].as_i64() else { continue };
        if let Some(owner) = actors.get(&src).and_then(|a| a.pet_owner) {
            src = owner;
        }
        let Some(member_id) = member_of.get(&src) else { continue };
        let Some((name, _)) = e["abilityGameID"].as_i64().and_then(|a| abilities.get(&a)) else { continue };
        let job = &plan.members.iter().find(|m| &m.id == member_id).expect("member").job;
        let Some(skill) = book.for_job(job).into_iter().find(|s| &s.name == name) else { continue };
        if skill.is_heal_spell() && !opts.heal_spells {
            continue;
        }
        let ts = e["timestamp"].as_f64().unwrap_or(0.0);
        let t = rel(ts);
        // 1回の使用で複数のイベントが出るもの（プネウマ等）、もう一度押して発動するもの（ホロスコープ等）、
        // 押し直し（フェイイルミネーションの2回押し等）は、1回の使用にまとめる（Skill::same_use_window）
        let window = skill.same_use_window();
        if plan
            .placements
            .iter()
            .rev()
            .take(32)
            .any(|p| p.member_id == *member_id && p.skill_id == skill.id && t - p.time < window && t >= p.time - 1.5)
        {
            continue;
        }
        // 単体スキルは対象も取り込む（自分自身なら省略）
        let target = if skill.target == raid_room_core::Target::Single {
            e["targetID"].as_i64().and_then(|t| member_of.get(&t)).filter(|t| *t != member_id).cloned()
        } else {
            None
        };
        let id = plan.new_id("p");
        let event = plan.event_at(t);
        plan.placements.push(Placement { id, member_id: member_id.clone(), skill_id: skill.id.clone(), time: t, target, event });
        matched += 1;
    }

    add_prepull(&mut plan, book);

    // ─── 倒れていた間（倒れてから、起きて最初に何かを使うまで） ───
    let mut downs = Vec::new();
    for e in raw.deaths.iter().filter(|e| e["type"] == "death") {
        let (Some(actor), Some(ts)) = (e["targetID"].as_i64(), e["timestamp"].as_f64()) else { continue };
        let Some(member_id) = member_of.get(&actor) else { continue };
        // 倒れる直前に押したものが少し遅れて記録されることがあるので、1秒あける
        let back = raw
            .player_casts
            .iter()
            .filter(|c| c["type"] == "cast" && c["sourceID"].as_i64() == Some(actor))
            .filter_map(|c| c["timestamp"].as_f64())
            .filter(|t| *t > ts + 1000.0)
            .reduce(f64::min);
        downs.push(raid_room_core::Down { member_id: member_id.clone(), from: rel(ts), to: back.map(rel) });
    }

    // ─── 最大 HP とバリアの量（HP の判定に使う。docs/specs/hp-check.md） ───
    // 最大 HP は被弾のときの値の中央値（最大 HP が増えるバフの間の値に引っぱられないように）
    let mut max_hp: HashMap<&str, Vec<u32>> = HashMap::new();
    for e in &raw.damage_taken {
        let Some(m) = e["targetID"].as_i64().and_then(|t| member_of.get(&t)) else { continue };
        let Some(hp) = e["targetResources"]["maxHitPoints"].as_u64().filter(|&v| v > 0) else { continue };
        max_hp.entry(m.as_str()).or_default().push(hp as u32);
    }
    for m in &mut plan.members {
        m.max_hp = max_hp.get_mut(m.id.as_str()).map(|v| {
            v.sort_unstable();
            v[v.len() / 2]
        });
    }
    let mut amounts: HashMap<String, Vec<u32>> = HashMap::new();
    // バリアの効果（abilityGameID）→ スキル ID。吸収の記録をスキルに結ぶのに使う
    let mut buff_skill: HashMap<i64, String> = HashMap::new();
    for e in &raw.barrier_buffs {
        let Some(absorb) = e["absorb"].as_u64().filter(|&a| a > 0) else { continue };
        let Some(mut src) = e["sourceID"].as_i64() else { continue };
        if let Some(owner) = actors.get(&src).and_then(|a| a.pet_owner) {
            src = owner;
        }
        let Some(member_id) = member_of.get(&src) else { continue };
        let job = &plan.members.iter().find(|m| &m.id == member_id).expect("member").job;
        let skills = book.for_job(job);
        // 張ったスキル（extraAbilityGameID）の名前、なければバリアの効果の名前で照合
        let names = [e["extraAbilityGameID"].as_i64(), e["abilityGameID"].as_i64()];
        let Some(skill) = names
            .iter()
            .filter_map(|a| a.and_then(|a| abilities.get(&a)))
            .find_map(|(name, _)| skills.iter().find(|s| s.is_barrier_named(name)))
        else {
            continue;
        };
        if let Some(buff) = e["abilityGameID"].as_i64() {
            buff_skill.entry(buff).or_insert_with(|| skill.id.clone());
        }
        // バリアのスキルには、量の代わりに目印の小さな値（パンハイマの 1000 など。威力らしい）が入るものがあるので、量には数えない
        if absorb >= MIN_BARRIER {
            amounts.entry(skill.id.clone()).or_default().push(absorb as u32);
        }
    }
    // 付与のときに量が分からなかったバリアは、攻撃を吸収した量から測る。
    // 攻撃が小さいと使い切らないので、多めの側（4分の3の位置）を取る。段のあるバリア（パンハイマ）は1段ぶんの量になる
    let mut absorbed: HashMap<String, Vec<u32>> = HashMap::new();
    for e in &raw.barrier_absorbs {
        let Some(skill) = e["abilityGameID"].as_i64().and_then(|b| buff_skill.get(&b)) else { continue };
        if amounts.contains_key(skill) {
            continue;
        }
        if let Some(a) = e["amount"].as_u64().filter(|&a| a >= MIN_BARRIER) {
            absorbed.entry(skill.clone()).or_default().push(a as u32);
        }
    }
    for (id, mut v) in absorbed {
        v.sort_unstable();
        plan.barriers.insert(id, v[v.len() * 3 / 4]);
    }
    for (id, mut v) in amounts {
        v.sort_unstable();
        plan.barriers.insert(id, v[v.len() / 2]);
    }

    // 人があとで直したものを見分けられるように、ログの値を控える
    plan.events.iter_mut().for_each(|e| e.mark_logged());
    plan.phases.iter_mut().for_each(|p| p.mark_logged());
    plan.sort();
    Report { plan, matched_casts: matched, downs }
}

/// 軽減前のダメージ
fn raw_damage(e: &Value) -> f64 {
    e["unmitigatedAmount"].as_f64().unwrap_or_else(|| e["amount"].as_f64().unwrap_or(0.0) + e["absorbed"].as_f64().unwrap_or(0.0))
}

/// 中央値（数が偶数なら小さい側）。0（無敵などで受けていない）は除く。なければ None
fn lower_median(v: impl Iterator<Item = f64>) -> Option<u64> {
    let mut v: Vec<f64> = v.filter(|d| *d > 0.0).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[(v.len() - 1) / 2].round() as u64)
}

/// これより小さいバリアの量は、量ではなく目印とみなす
const MIN_BARRIER: u64 = 2000;

/// 戦闘名から、FF Logs の仮名（`_rsv_…`、未公開の名前）と省略記号を取り除く。
/// 例: 「闇の巫女 / _rsv_12809_… / ...」→「闇の巫女」
pub(crate) fn clean_fight_name(name: &str) -> String {
    let parts: Vec<&str> =
        name.split(" / ").map(str::trim).filter(|p| !p.is_empty() && !p.starts_with("_rsv_") && *p != "..." && *p != "…").collect();
    if parts.is_empty() { name.trim().to_string() } else { parts.join(" / ") }
}

/// 戦闘前に使ったもの（秒）。ログには戦闘が始まってからの記録しかない
const PREPULL: f32 = -5.0;

/// 始まってすぐに、先に別のスキルが要るもの（テンペラグラッサなど）を使っていれば、先のスキルは戦闘前に使っている。
/// ログに出ないので足す（足さないと、本当に使えたものを、使えないものとして扱ってしまう）
///
/// 1回の使用で何度も使えるもの（コンソレイションの2チャージなど）があるので、先のスキルは1人1回だけ足し、いちばん遅い使用に合わせる
fn add_prepull(plan: &mut Plan, book: &SkillBook) {
    // （メンバー, 先のスキル）→ 足す時刻
    let mut firsts: BTreeMap<(String, String), f32> = BTreeMap::new();
    for p in &plan.placements {
        let Some(skill) = book.get(&p.skill_id) else { continue };
        let Some(first) = raid_room_core::missing_first(plan, &p.member_id, skill, p.time) else { continue };
        if p.time - first.reach() >= 0.0 {
            continue;
        }
        let time = round1(f64::from((p.time - first.within).clamp(PREPULL, -0.1)));
        firsts.entry((p.member_id.clone(), first.skill.clone())).and_modify(|t| *t = t.max(time)).or_insert(time);
    }
    for ((member_id, skill_id), time) in firsts {
        let id = plan.new_id("p");
        plan.placements.push(Placement { id, member_id, skill_id, time, target: None, event: None });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 始まってすぐのコンソレイションは、戦闘前のサモン・セラフィムのもの。途中のものには足さない
    #[test]
    fn a_skill_used_before_the_pull_is_added_when_another_needs_it() {
        let book = SkillBook::bundled();
        let seraphs = |at: &[f64]| -> Vec<f32> {
            let mut r = raw();
            let cast = r.player_casts.remove(1);
            r.player_casts.extend(at.iter().map(|t| {
                let mut c = cast.clone();
                c["timestamp"] = json!(t);
                c
            }));
            let p = to_plan(&r, &book, &Options::default()).plan;
            assert!(at[0] > 29_000.0 || raid_room_core::conflicts(&p, &book).is_empty(), "{at:?}");
            p.placements.iter().filter(|p| p.skill_id == "sch_seraph").map(|p| p.time).collect()
        };
        assert_eq!(seraphs(&[9_500.0]), [PREPULL]);
        assert_eq!(seraphs(&[20_000.0]), [-2.0]);
        assert_eq!(seraphs(&[3_000.0, 20_000.0]), [-2.0], "2回とも、戦闘前の1回のもの");
        assert!(seraphs(&[30_000.0]).is_empty(), "戦闘が始まってからのものなら、記録にあるはず");
    }

    fn raw() -> RawFight {
        let mut actors = vec![json!({"id": 99, "name": "Boss", "type": "NPC", "subType": "Boss"})];
        let jobs = ["Paladin", "DarkKnight", "Scholar", "Sage", "Ninja", "Dragoon", "Dancer", "RedMage"];
        for (i, j) in jobs.iter().enumerate() {
            actors.push(json!({"id": i + 1, "name": format!("P{i}"), "type": "Player", "subType": j}));
        }
        actors.push(json!({"id": 50, "name": "Seraph", "type": "Pet", "subType": "Pet", "petOwner": 3}));
        let mut dmg = Vec::new();
        for t in 1..=8 {
            dmg.push(json!({"timestamp": 10_000 + t * 10, "type": "damage", "sourceID": 99, "targetID": t, "abilityGameID": 1, "unmitigatedAmount": if t == 6 { 500000 } else { 90000 }}));
        }
        dmg.push(
            json!({"timestamp": 20_000, "type": "damage", "sourceID": 99, "targetID": 2, "abilityGameID": 2, "unmitigatedAmount": 600000}),
        );
        dmg.push(
            json!({"timestamp": 21_000, "type": "damage", "sourceID": 99, "targetID": 5, "abilityGameID": 3, "unmitigatedAmount": 1000}),
        );
        dmg[0]["targetResources"] = json!({"hitPoints": 200000, "maxHitPoints": 230000});
        dmg[2]["targetResources"] = json!({"hitPoints": 100000, "maxHitPoints": 120000});
        RawFight {
            report_start_ms: 0.0,
            title: "t".into(),
            fight_name: "Test".into(),
            start: 0.0,
            end: 60_000.0,
            phase_transitions: vec![(1, 0.0), (2, 30_000.0)],
            phase_names: vec![(1, "P1: A".into()), (2, "P2: B".into())],
            friendly_players: (1..=8).collect(),
            actors,
            abilities: vec![
                json!({"gameID": 1, "name": "全体攻撃", "type": "1024"}),
                json!({"gameID": 2, "name": "強攻撃", "type": "128"}),
                json!({"gameID": 3, "name": "攻撃", "type": "128"}),
                json!({"gameID": 10, "name": "野戦治療の陣", "type": "1"}),
                json!({"gameID": 11, "name": "コンソレイション", "type": "1"}),
                json!({"gameID": 12, "name": "スプリント", "type": "1"}),
                json!({"gameID": 13, "name": "鼓舞", "type": "1"}),
                json!({"gameID": 14, "name": "展開戦術", "type": "1"}),
                json!({"gameID": 15, "name": "パンハイマの印", "type": "1"}),
                json!({"gameID": 16, "name": "パンハイマ", "type": "1"}),
            ],
            player_casts: vec![
                json!({"timestamp": 9_000, "type": "cast", "sourceID": 3, "abilityGameID": 10}),
                json!({"timestamp": 9_500, "type": "cast", "sourceID": 50, "abilityGameID": 11}),
                json!({"timestamp": 9_600, "type": "cast", "sourceID": 3, "abilityGameID": 12}),
            ],
            enemy_casts: vec![json!({"timestamp": 40_000, "type": "cast", "sourceID": 99, "abilityGameID": 1})],
            damage_taken: dmg,
            barrier_buffs: vec![
                // 学者の展開戦術（1回目・2回目）と、目印の値（除く）
                json!({"timestamp": 9_100, "type": "applybuff", "sourceID": 3, "targetID": 1, "abilityGameID": 13, "extraAbilityGameID": 14, "absorb": 30000}),
                json!({"timestamp": 9_100, "type": "applybuff", "sourceID": 3, "targetID": 2, "abilityGameID": 13, "extraAbilityGameID": 14, "absorb": 20000}),
                json!({"timestamp": 9_100, "type": "applybuff", "sourceID": 3, "targetID": 4, "abilityGameID": 13, "extraAbilityGameID": 14, "absorb": 25000}),
                json!({"timestamp": 9_200, "type": "applybuff", "sourceID": 3, "targetID": 4, "abilityGameID": 13, "extraAbilityGameID": 14, "absorb": 1000}),
                // 賢者のパンハイマ: 付与のときは目印の値だけ
                json!({"timestamp": 9_300, "type": "applybuff", "sourceID": 4, "targetID": 1, "abilityGameID": 15, "extraAbilityGameID": 16, "absorb": 1000}),
            ],
            deaths: vec![],
            barrier_absorbs: vec![
                json!({"timestamp": 10_010, "type": "absorbed", "sourceID": 4, "targetID": 1, "abilityGameID": 15, "amount": 12000}),
                json!({"timestamp": 10_020, "type": "absorbed", "sourceID": 4, "targetID": 2, "abilityGameID": 15, "amount": 12000}),
                json!({"timestamp": 10_030, "type": "absorbed", "sourceID": 4, "targetID": 3, "abilityGameID": 15, "amount": 12000}),
                json!({"timestamp": 10_040, "type": "absorbed", "sourceID": 4, "targetID": 5, "abilityGameID": 15, "amount": 3000}),
                // 付与で量が分かったバリアは、吸収の記録で上書きしない
                json!({"timestamp": 10_050, "type": "absorbed", "sourceID": 3, "targetID": 5, "abilityGameID": 13, "amount": 9000}),
            ],
        }
    }

    #[test]
    fn converts_fight() {
        let book = SkillBook::bundled();
        let r = to_plan(&raw(), &book, &Options { include_casts: true, ..Default::default() });
        let p = &r.plan;
        assert_eq!(
            p.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["ナイト", "暗黒騎士", "学者", "賢者", "忍者", "竜騎士", "踊り子", "赤魔道士"]
        );
        assert_eq!(p.phases.iter().map(|ph| (ph.name.as_str(), ph.start)).collect::<Vec<_>>(), [("P1", 0.0), ("P2", 30.0)]);
        assert!(p.events.iter().all(|e| e.logged.is_some() && !e.touched()) && p.phases.iter().all(|x| !x.touched()), "ログの値を控える");
        // 全体攻撃は1件にまとまる
        let rw = p.events.iter().find(|e| e.name == "全体攻撃" && e.time == 10.0).unwrap();
        assert!(rw.raidwide && rw.damage_type == DamageType::Magic);
        let tb = p.events.iter().find(|e| e.name == "強攻撃").unwrap();
        assert!(tb.tankbuster && !tb.raidwide);
        assert_eq!(p.takers(tb).unwrap().len(), tb.takers.len(), "受けたタンクが分かる");
        assert!(!tb.takers.is_empty() && rw.takers.is_empty());
        // HP の判定に使うダメージ: 1人だけ大きく受けた値（ギミックの失敗など）には引っぱられない
        assert_eq!(rw.max_damage, Some(500_000));
        assert_eq!(rw.party_damage, Some(90_000));
        assert_eq!(rw.tank_damage, Some(90_000));
        assert_eq!(tb.tank_damage, Some(600_000));
        assert_eq!(tb.party_damage, None);
        assert!(!p.events.iter().any(|e| e.name == "攻撃"), "オートアタックは区間にする");
        // 被弾のない詠唱
        assert!(p.events.iter().any(|e| e.time == 40.0 && e.damage_type == DamageType::Unknown));
        // ペットの使用は主人に、スプリントは対象外
        assert_eq!(r.matched_casts, 2);
        let h1 = &p.members[2];
        assert_eq!(h1.job, "SCH");
        assert!(p.placements.iter().all(|pl| pl.member_id == h1.id));
        // 最大 HP は被弾のときの値、バリアの量は中央値（目印の値は除く）
        assert_eq!(p.members[0].max_hp, Some(230_000));
        assert_eq!(p.members[2].max_hp, Some(120_000));
        assert_eq!(p.members[1].max_hp, None, "被弾の記録に HP がなければ空");
        assert_eq!(p.barriers.get("sch_deployment"), Some(&25_000));
        assert_eq!(p.barriers.get("sge_panhaima"), Some(&12_000), "吸収した量から（使い切らなかった小さい値に引っぱられない）");
    }

    /// DoT のダメージは攻撃にしない（ブロックの軽減は DoT に効かないので、入れると軽減率が違ってしまう）
    #[test]
    fn dot_ticks_are_not_attacks() {
        let mut r = raw();
        let before = to_plan(&r, &SkillBook::bundled(), &Options::default()).plan.events.len();
        r.abilities.push(json!({"gameID": 21, "name": "継続ダメージ", "type": "64"}));
        for t in [50_000, 53_000] {
            r.damage_taken.push(json!({"timestamp": t, "type": "damage", "sourceID": 99, "targetID": 1, "abilityGameID": 21, "tick": true, "unmitigatedAmount": 200_000}));
        }
        let p = to_plan(&r, &SkillBook::bundled(), &Options::default()).plan;
        assert_eq!((p.events.len(), p.events.iter().any(|e| e.name == "継続ダメージ")), (before, false));
    }

    /// 回復魔法は、頼まれたときだけ入れる。続けて唱えた分は、1回ずつ別の使用にする
    #[test]
    fn heal_spells_only_when_asked() {
        let mut r = raw();
        r.abilities.push(json!({"gameID": 20, "name": "フィジク", "type": "1"}));
        for t in [12_000, 14_500, 17_000] {
            r.player_casts.push(json!({"timestamp": t, "type": "cast", "sourceID": 3, "targetID": 1, "abilityGameID": 20}));
        }
        let uses = |heal_spells: bool| {
            let r = to_plan(&r, &SkillBook::bundled(), &Options { heal_spells, ..Default::default() });
            (r.matched_casts, r.plan.placements.iter().filter(|p| p.skill_id == "sch_physick" && p.target.is_some()).count())
        };
        assert_eq!((uses(false), uses(true)), ((2, 0), (5, 3)));
    }

    /// 続いているオートアタックは1件に。8秒あいたら分ける
    #[test]
    fn auto_attacks_become_runs() {
        let mut r = raw();
        r.damage_taken.retain(|e| e["abilityGameID"] != 3);
        let hit = |t: i64, target: i64, source: i64, dmg: i64| json!({"timestamp": t, "type": "damage", "sourceID": source, "targetID": target, "abilityGameID": 3, "unmitigatedAmount": dmg});
        // 3発（2発目は2人に当たる）、交代して1発。別の敵の同時の1発は別に数える。あいて1発
        r.damage_taken.extend([
            hit(21_000, 1, 99, 60_000),
            hit(24_000, 1, 99, 80_000),
            hit(24_050, 2, 99, 70_000),
            hit(24_060, 1, 98, 10_000),
            hit(27_000, 1, 99, 60_000),
            hit(34_900, 2, 99, 90_000),
            hit(43_000, 1, 99, 50_000),
        ]);
        let p = to_plan(&r, &SkillBook::bundled(), &Options { include_casts: true, ..Default::default() }).plan;
        let runs: Vec<_> = p.events.iter().filter(|e| e.is_autos()).collect();
        assert_eq!(runs.iter().map(|e| e.label()).collect::<Vec<_>>(), ["オートアタック（〜0:34、5回）", "オートアタック（1回）"]);
        let e = runs[0];
        assert_eq!((e.time, e.damage_type, e.raidwide || e.tankbuster), (21.0, DamageType::Physical, false));
        assert_eq!((e.max_damage, e.tank_damage, e.party_damage), (Some(90_000), Some(60_000), None));
        let name = |id: &String| p.member(id).unwrap().name.clone();
        assert_eq!(e.takers.iter().map(name).collect::<Vec<_>>(), ["ナイト", "暗黒騎士"]);
        assert_eq!(runs[1].takers.iter().map(name).collect::<Vec<_>>(), ["ナイト"]);
        assert!(runs.iter().all(|e| !e.touched()));
    }

    #[test]
    fn fight_names_drop_placeholders() {
        assert_eq!(clean_fight_name("闇の巫女 / _rsv_12809_-1_0_0_0_S64755250_E64755250 / ..."), "闇の巫女");
        assert_eq!(clean_fight_name("Futures Rewritten"), "Futures Rewritten");
        assert_eq!(clean_fight_name("_rsv_1"), "_rsv_1", "全部消えるなら元のまま");
    }
}
