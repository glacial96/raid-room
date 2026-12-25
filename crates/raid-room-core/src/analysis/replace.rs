//! 攻撃のタイムラインの差し替え（割り当ては、受けていた攻撃に合わせて動かす）。

use super::*;

/// 攻撃を差し替えた結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Replaced {
    /// 受けていた攻撃に合わせて動かした割り当ての数
    pub moved: usize,
    /// 受けていた攻撃がなくなった割り当ての数（いちばん近い攻撃と同じだけ動かす）
    pub orphaned: usize,
    /// 攻撃がなくなって、いっしょに消えたコメントの数
    pub lost_comments: usize,
}

/// 攻撃とフェーズだけを、取り込んだものに差し替える（ログを取り直したとき用）。メンバー・割り当て・コメントは残す。
///
/// - 同じ攻撃（照合と同じ結び方。`match_events`）は ID を引き継ぐ（その攻撃へのコメントも残る）
/// - T強を受ける人は、プランで決めてあればそのまま。なければログで受けていた人を、照合と同じ結び方でプランの枠に直す
/// - 割り当ては、受けていた攻撃（attack_for）からのずれを保ったまま、攻撃の新しい時刻に合わせて動かす
/// - 対応する攻撃がない古い攻撃はコメントごと消える。その攻撃を受けていた割り当てと、どの攻撃も受けていなかった割り当ては、
///   いちばん近い攻撃と同じだけ動かす（古い時刻に残すと、まわりの攻撃とずれていく）
pub fn replace_events(plan: &mut Plan, book: &SkillBook, imported: Plan) -> Replaced {
    // 差し替える前に、各割り当てが受けていた攻撃とずれを覚える
    // 前後1秒にいちばん近い攻撃があればそれ（攻撃に合わせて置いたもの）、なければ効果中に受ける攻撃
    let anchors: Vec<(String, Option<(String, f32)>)> = plan
        .placements
        .iter()
        .map(|p| {
            let near = plan
                .events
                .iter()
                .filter(|e| (e.time - p.time).abs() <= 1.05)
                .min_by(|a, b| (a.time - p.time).abs().total_cmp(&(b.time - p.time).abs()));
            (p.id.clone(), near.or_else(|| attack_for(plan, book, p)).map(|e| (e.id.clone(), p.time - e.time)))
        })
        .collect();
    let pairs = match_events(plan, &imported);
    let shifts = shifts(plan, &imported, &pairs);
    let mut same: HashMap<usize, String> = pairs.iter().map(|(li, pi, _)| (*li, plan.events[*pi].id.clone())).collect();
    let unmatched: Vec<String> = plan.events.iter().map(|e| e.id.clone()).filter(|id| !same.values().any(|s| s == id)).collect();
    let members = match_members(plan, &Plan { members: imported.members.clone(), ..Default::default() });
    // プランで決めてあり、いまも使えるものだけを残す（使えないものは、ログの値に直す）
    let mut chosen: HashMap<String, Vec<String>> =
        plan.events.iter().filter(|e| plan.chosen_takers(e).is_some()).map(|e| (e.id.clone(), e.takers.clone())).collect();
    for (li, mut e) in imported.events.into_iter().enumerate() {
        e.takers = to_plan_members(&members, &e.takers);
        match same.remove(&li) {
            Some(id) => {
                if let Some(o) = plan.event_mut(&id) {
                    if let Some(takers) = chosen.remove(&id) {
                        e.takers = takers;
                    }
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
    let comments = plan.comments.len();
    for id in &unmatched {
        plan.remove_event(id);
    }
    let lost_comments = comments - plan.comments.len();
    plan.phases = imported.phases;
    plan.sort();
    take_hp_from_log(plan, &imported.members, imported.barriers);
    let (mut moved, mut orphaned) = (0, 0);
    for (pid, anchor) in anchors {
        let attack = anchor.as_ref().and_then(|(eid, offset)| Some(plan.event(eid)?.time + offset));
        let lost = anchor.is_some() && attack.is_none();
        orphaned += usize::from(lost);
        let Some(p) = plan.placement_mut(&pid) else { continue };
        let new = ((attack.unwrap_or_else(|| to_log_time(&shifts, p.time))) * 10.0).round() / 10.0;
        if (new - p.time).abs() > 0.05 {
            p.time = new;
            moved += usize::from(!lost);
        }
    }
    Replaced { moved, orphaned, lost_comments }
}

/// ログのメンバーの ID を、結べたプランの枠の ID に直す（`members` は `match_members` の結果）。
/// 1人でも結べなければ空（受ける人が足りないまま判定しないように、決めていないことにする）
pub(super) fn to_plan_members(members: &[(String, String)], log_ids: &[String]) -> Vec<String> {
    let of = |id: &String| members.iter().find(|(_, l)| l == id).map(|(p, _)| p.clone());
    log_ids.iter().map(of).collect::<Option<_>>().unwrap_or_default()
}

/// ログから取った最大 HP とバリアの量を、プランに入れる（攻撃だけ差し替えるとき）。
/// 最大 HP は照合と同じ結び方でログのメンバーと結べた枠に。結べず、まだ値もない枠（ログと編成が違うとき）には、
/// ログの同じロールの人の値（いちばん低い人。`member_max_hp` と同じ目安）を入れる。バリアの量はログにあったスキルだけ置き換える
fn take_hp_from_log(plan: &mut Plan, log_members: &[Member], barriers: std::collections::BTreeMap<String, u32>) {
    let log = Plan { members: log_members.to_vec(), ..Default::default() };
    for (pid, aid) in match_members(plan, &log) {
        let hp = log.member(&aid).and_then(|a| a.max_hp);
        if let (Some(hp), Some(m)) = (hp, plan.members.iter_mut().find(|m| m.id == pid)) {
            m.max_hp = Some(hp);
        }
    }
    for m in plan.members.iter_mut().filter(|m| m.max_hp.is_none()) {
        m.max_hp = member_max_hp(&log, m);
    }
    plan.barriers.extend(barriers);
}
