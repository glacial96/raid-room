//! 攻撃のタイムラインの差し替え（割り当ては、受けていた攻撃に合わせて動かす）。

use super::*;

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
            .filter_map(|id| {
                plan.event(id).filter(|o| o.name == e.name && (o.time - e.time).abs() <= 5.0).map(|o| (id.clone(), (o.time - e.time).abs()))
            })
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
