//! スキル定義（skills.toml）を、実際のログと見比べる（パッチのあとの点検用。docs/runbooks/skills-update.md）。
//!
//! - 効果時間: ログのバフの付与（`duration`）と、定義の `duration` が合うか
//! - リキャスト: 同じ人が続けて使った間隔が、定義（`recast_min` か `recast` と `charges`）より短くないか
//! - 定義にないスキル: ほかの人に効果を付けたのに、定義にないもの（新しいスキル・名前が変わったスキルの候補）

use std::collections::{BTreeMap, BTreeSet, HashMap};

use raid_room_core::SkillBook;
use raid_room_core::job::job_from_fflogs;

use crate::api::RawFight;

/// 効果時間・リキャストの合う / 合わないを決める幅（秒）
const TOLERANCE: f64 = 1.0;

#[derive(Debug, Default)]
pub struct Audit {
    /// スキル ID → ログで見た効果時間（0.1 秒単位）
    durations: BTreeMap<String, BTreeSet<i64>>,
    /// スキル ID → 「チャージ数 + 1 回を続けて使った」いちばん短い間隔（秒）
    spans: BTreeMap<String, f64>,
    /// スキル ID → 使った回数
    uses: BTreeMap<String, usize>,
    /// （ジョブ, 使ったスキルの名前, 付いた効果の名前）→ 回数
    unknown: BTreeMap<(String, String, String), usize>,
    fights: usize,
}

impl Audit {
    /// 1戦闘ぶんを足す
    pub fn add(&mut self, raw: &RawFight, book: &SkillBook) {
        self.fights += 1;
        let abilities: HashMap<i64, String> =
            raw.abilities.iter().filter_map(|a| Some((a["gameID"].as_i64()?, a["name"].as_str()?.to_string()))).collect();
        let owner: HashMap<i64, i64> = raw.actors.iter().filter_map(|a| Some((a["id"].as_i64()?, a["petOwner"].as_i64()?))).collect();
        let job: HashMap<i64, &'static str> = raw
            .actors
            .iter()
            .filter(|a| a["type"] == "Player")
            .filter_map(|a| Some((a["id"].as_i64()?, job_from_fflogs(a["subType"].as_str()?)?)))
            .filter(|(id, _)| raw.friendly_players.contains(id))
            .collect();
        let player = |id: Option<i64>| id.map(|i| owner.get(&i).copied().unwrap_or(i)).filter(|i| job.contains_key(i));

        // リキャスト: 人ごと・リキャストを共有する単位ごとの使った時刻
        let mut times: HashMap<(i64, String), Vec<f64>> = HashMap::new();
        for e in raw.player_casts.iter().filter(|e| e["type"] == "cast") {
            let Some(src) = player(e["sourceID"].as_i64()) else { continue };
            let Some(name) = e["abilityGameID"].as_i64().and_then(|a| abilities.get(&a)) else { continue };
            let Some(skill) = book.for_job(job[&src]).into_iter().find(|s| &s.name == name) else { continue };
            if skill.gcd || skill.recast <= 0.0 {
                continue;
            }
            let t = e["timestamp"].as_f64().unwrap_or(0.0) / 1000.0;
            let v = times.entry((src, skill.id.clone())).or_default();
            // 1回の使用にまとめるもの（取り込みと同じ扱い。Skill::same_use_window）
            let window = skill.same_use_window() as f64;
            if v.last().is_some_and(|&l| t - l < window) {
                continue;
            }
            v.push(t);
            *self.uses.entry(skill.id.clone()).or_default() += 1;
        }
        for ((_, id), v) in times {
            let charges = book.get(&id).map(|s| s.charges.max(1) as usize).unwrap_or(1);
            for w in v.windows(charges + 1) {
                let span = w[charges] - w[0];
                let e = self.spans.entry(id.clone()).or_insert(f64::INFINITY);
                *e = e.min(span);
            }
        }

        // 効果時間と、定義にないスキル
        for e in &raw.barrier_buffs {
            if e["type"] != "applybuff" {
                continue;
            }
            let Some(src) = player(e["sourceID"].as_i64()) else { continue };
            let action = e["extraAbilityGameID"].as_i64().and_then(|a| abilities.get(&a)).cloned().unwrap_or_default();
            let buff = e["abilityGameID"].as_i64().and_then(|a| abilities.get(&a)).cloned().unwrap_or_default();
            let skills = book.for_job(job[&src]);
            let skill = skills.iter().find(|s| s.is_barrier_named(&action) || s.is_barrier_named(&buff));
            match skill {
                Some(s) => {
                    if let Some(d) = e["duration"].as_f64().filter(|d| *d > 0.0) {
                        self.durations.entry(s.id.clone()).or_default().insert((d / 100.0).round() as i64);
                    }
                }
                None => {
                    let target = e["targetID"].as_i64();
                    let to_other = target.is_some_and(|t| t != src && job.contains_key(&t));
                    if to_other && !action.is_empty() {
                        *self.unknown.entry((job[&src].to_string(), action, buff)).or_default() += 1;
                    }
                }
            }
        }
    }

    /// 人が読む報告（気になるものだけ）
    pub fn report(&self, book: &SkillBook) -> String {
        let mut out = vec![format!("{} 戦闘を見ました。", self.fights)];
        let mut dur = Vec::new();
        for (id, seen) in &self.durations {
            let Some(s) = book.get(id) else { continue };
            let seen_s: Vec<f64> = seen.iter().map(|d| *d as f64 / 10.0).collect();
            if !seen_s.iter().any(|d| (d - s.duration as f64).abs() <= TOLERANCE) {
                let list: Vec<String> = seen_s.iter().map(|d| format!("{d}")).collect();
                dur.push(format!("  {}（{}）: 定義 {}秒 / ログ {}秒", s.name, s.job, s.duration, list.join("・")));
            }
        }
        out.push(format!(
            "\n■ 効果時間が定義と合わないもの（{}件。ログの効果は、スキルが付ける効果のどれか。別の効果の時間のこともある）",
            dur.len()
        ));
        out.extend(dur);
        let mut rec = Vec::new();
        for (id, span) in &self.spans {
            let Some(s) = book.get(id) else { continue };
            let recast = s.recast_min.unwrap_or(s.recast) as f64;
            if *span < recast - TOLERANCE {
                rec.push(format!(
                    "  {}（{}）: 定義 リキャスト{}秒・チャージ{} / ログ {}回続けて {:.1}秒（{}回使用）",
                    s.name,
                    s.job,
                    recast,
                    s.charges,
                    s.charges + 1,
                    span,
                    self.uses.get(id).copied().unwrap_or(0)
                ));
            }
        }
        out.push(format!("\n■ 定義より短い間隔で使われているもの（{}件。リキャストかチャージの数が違う疑い）", rec.len()));
        out.extend(rec);
        let mut unknown: Vec<_> = self.unknown.iter().collect();
        unknown.sort_by(|a, b| b.1.cmp(a.1));
        out.push(format!(
            "\n■ ほかの人に効果を付けたのに、定義にないスキル（{}件。新しいスキル・名前が変わったスキルの候補。攻撃のバフなども混ざる）",
            unknown.len()
        ));
        for ((job, action, buff), n) in unknown.iter().take(40) {
            out.push(format!("  {job}: {action} → {buff}（{n}回）"));
        }
        out.join("\n")
    }

    /// 気になるものの件数（効果時間, リキャスト）。テスト用
    pub fn counts(&self, book: &SkillBook) -> (usize, usize) {
        let r = self.report(book);
        let n = |head: &str| r.split("\n■ ").find(|s| s.starts_with(head)).map(|s| s.lines().count() - 1).unwrap_or(0);
        (n("効果時間"), n("定義より短い"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn raw() -> RawFight {
        RawFight {
            report_start_ms: 0.0,
            title: "t".into(),
            fight_name: "f".into(),
            start: 0.0,
            end: 600_000.0,
            phase_transitions: vec![],
            phase_names: vec![],
            friendly_players: vec![1, 2],
            actors: vec![
                json!({"id": 1, "name": "A", "type": "Player", "subType": "Paladin"}),
                json!({"id": 2, "name": "B", "type": "Player", "subType": "Scholar"}),
            ],
            abilities: vec![
                json!({"gameID": 10, "name": "ランパート"}),
                json!({"gameID": 11, "name": "ランパート"}),
                json!({"gameID": 20, "name": "新しいスキル"}),
                json!({"gameID": 21, "name": "新しい効果"}),
            ],
            player_casts: vec![
                // ランパート（90秒）を60秒あけて2回 → 定義より短い
                json!({"timestamp": 10_000, "type": "cast", "sourceID": 1, "abilityGameID": 10}),
                json!({"timestamp": 70_000, "type": "cast", "sourceID": 1, "abilityGameID": 10}),
            ],
            enemy_casts: vec![],
            damage_taken: vec![],
            barrier_buffs: vec![
                // ランパートの効果が 15秒（定義は 20秒）
                json!({"timestamp": 10_000, "type": "applybuff", "sourceID": 1, "targetID": 1, "abilityGameID": 11, "extraAbilityGameID": 10, "duration": 15000}),
                // 学者がナイトに、定義にない効果を付けた
                json!({"timestamp": 20_000, "type": "applybuff", "sourceID": 2, "targetID": 1, "abilityGameID": 21, "extraAbilityGameID": 20, "duration": 10000}),
            ],
            barrier_absorbs: vec![],
            deaths: vec![],
        }
    }

    #[test]
    fn finds_duration_recast_and_unknown_skills() {
        let book = SkillBook::bundled();
        let mut a = Audit::default();
        a.add(&raw(), &book);
        assert_eq!(a.counts(&book), (1, 1));
        let r = a.report(&book);
        assert!(r.contains("ランパート（tank）: 定義 20秒 / ログ 15秒"), "{r}");
        assert!(r.contains("SCH: 新しいスキル → 新しい効果（1回）"), "{r}");
    }
}
