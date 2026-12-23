//! リキャストの判定: 間に合わない配置と、その時刻に使えるか。

use super::*;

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

fn group_uses<'a>(plan: &'a Plan, book: &'a SkillBook) -> HashMap<(&'a str, &'a str), Vec<(f32, &'a str)>> {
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
    Ready {
        charges_left: u32,
    },
    /// まだリキャスト中（使用可能時刻）
    Recasting {
        ready_at: f32,
    },
    /// 置くと後ろの使用が間に合わなくなる（その使用の時刻）
    BreaksLater {
        later_use: f32,
    },
}

/// `exclude` の配置を除いた状態で、`member_id` が `time` に `skill_id` を使えるか。
pub fn availability(plan: &Plan, book: &SkillBook, member_id: &str, skill_id: &str, time: f32, exclude: Option<&str>) -> Availability {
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
