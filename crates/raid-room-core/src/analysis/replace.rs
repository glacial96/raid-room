//! 攻撃のタイムラインの差し替え（割り当ては、受けていた攻撃に合わせて動かす）。

use super::*;
use crate::link::tenth;
use crate::plan::{CommentTarget, Phase};

/// 攻撃を差し替えた結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Replaced {
    /// 受けていた攻撃に合わせて動かした割り当ての数
    pub moved: usize,
    /// 受けていた攻撃がなくなった割り当ての数（いちばん近い攻撃と同じだけ動かす）
    pub orphaned: usize,
    /// 攻撃がなくなって、いっしょに消えたコメントの数
    pub lost_comments: usize,
    /// ログにないので消えた、人が直した・足した攻撃とフェーズの数
    pub lost_edits: usize,
    /// ログにないが残した、人が足した攻撃とフェーズの数
    pub kept: usize,
}

/// 控えのないフェーズ（人が足したものなど）を、ログのフェーズと同じとみなす始まりの差（秒。まわりのずれを引いたあと）
const SAME_PHASE_SEC: f32 = 6.0;

/// 攻撃とフェーズだけを、取り込んだものに差し替える（ログを取り直したとき用）。メンバー・割り当て・コメントは残す。
///
/// - 同じ攻撃（照合と同じ結び方。`match_events`）は ID を引き継ぐ（その攻撃へのコメントも残る）。
///   人が直した名前・種類・印も残す（`BossEvent::take_from_log`）
/// - T強を受ける人は、プランで決めてあればそのまま。なければログで受けていた人を、照合と同じ結び方でプランの枠に直す
/// - 割り当ては、受けていた攻撃（attack_for）からのずれを保ったまま、攻撃の新しい時刻に合わせて動かす
/// - 人が足した攻撃は、ログになくても残し、いちばん近い攻撃と同じだけ動かす。時刻に付けたコメントも動かす
/// - ほかの、対応する攻撃がない古い攻撃はコメントごと消える。その攻撃を受けていた割り当てと、どの攻撃も受けていなかった割り当ては、
///   いちばん近い攻撃と同じだけ動かす（古い時刻に残すと、まわりの攻撃とずれていく）
/// - 違うボスのログなら（`same_boss`。アプリは先に確かめる）、人が足したものも、合わなければ消す
pub fn replace_events(plan: &mut Plan, book: &SkillBook, imported: Plan) -> Replaced {
    let keep_added = same_boss(plan, &imported) != Some(false);
    // 差し替える前に、各割り当てが受けていた攻撃とずれを覚える
    let anchors: Vec<(String, Option<(String, f32)>)> =
        plan.placements.iter().map(|p| (p.id.clone(), attack_for(plan, book, p).map(|e| (e.id.clone(), p.time - e.time)))).collect();
    // コメントを付けた時刻も、重なる攻撃があれば、その攻撃からのずれで覚える
    let pinned: Vec<Option<(String, f32)>> = plan.comments.iter().map(|c| pin(plan, comment_time(&c.target)?)).collect();
    let pairs = match_events(plan, &imported);
    let shifts = shifts(plan, &imported, &pairs);
    let mut same: HashMap<usize, String> = pairs.iter().map(|(li, pi, _)| (*li, plan.events[*pi].id.clone())).collect();
    let unmatched: Vec<String> = plan.events.iter().map(|e| e.id.clone()).filter(|id| !same.values().any(|s| s == id)).collect();
    let members = match_members(plan, &Plan { members: imported.members.clone(), ..Default::default() });
    // プランで決めてあり、いまも使えるものだけを残す（使えないものは、ログの値に直す）
    let mut chosen: HashMap<String, Vec<String>> =
        plan.events.iter().filter(|e| plan.chosen_takers(e).is_some()).map(|e| (e.id.clone(), e.takers.clone())).collect();

    // コメントは、攻撃と一緒に消える前に動かす
    let times: HashMap<String, f32> = same.iter().map(|(li, id)| (id.clone(), imported.events[*li].time)).collect();
    for (c, pin) in plan.comments.iter_mut().zip(pinned) {
        if let CommentTarget::Time(t) | CommentTarget::Member { time: t, .. } = &mut c.target {
            let new = pin.and_then(|(id, offset)| Some(times.get(&id)? + offset));
            *t = tenth(new.unwrap_or_else(|| to_log_time(&shifts, *t)));
        }
    }
    for (li, mut e) in imported.events.into_iter().enumerate() {
        e.takers = to_plan_members(&members, &e.takers);
        match same.remove(&li).and_then(|id| plan.event_mut(&id)) {
            Some(o) => {
                if let Some(takers) = chosen.remove(&o.id) {
                    e.takers = takers;
                }
                o.take_from_log(e);
            }
            None => {
                e.id = plan.new_id("e");
                e.mark_logged();
                plan.events.push(e);
            }
        }
    }
    let mut done = Replaced::default();
    let comments = plan.comments.len();
    for id in &unmatched {
        let Some(e) = plan.event_mut(id) else { continue };
        if keep_added && e.added_by_hand() {
            e.time = tenth(to_log_time(&shifts, e.time));
            done.kept += 1;
        } else {
            done.lost_edits += usize::from(e.touched());
            plan.remove_event(id);
        }
    }
    done.lost_comments = comments - plan.comments.len();
    replace_phases(plan, imported.phases, &shifts, keep_added, &mut done);
    plan.sort();
    take_hp_from_log(plan, &imported.members, imported.barriers);
    for (pid, anchor) in anchors {
        let attack = anchor.as_ref().and_then(|(eid, offset)| Some(plan.event(eid)?.time + offset));
        let lost = anchor.is_some() && attack.is_none();
        done.orphaned += usize::from(lost);
        let Some(p) = plan.placement_mut(&pid) else { continue };
        let new = tenth(attack.unwrap_or_else(|| to_log_time(&shifts, p.time)));
        if (new - p.time).abs() > 0.05 {
            p.time = new;
            done.moved += usize::from(!lost);
        }
    }
    done
}

/// 時刻に付けたコメントの時刻
fn comment_time(target: &CommentTarget) -> Option<f32> {
    match target {
        CommentTarget::Time(t) | CommentTarget::Member { time: t, .. } => Some(*t),
        CommentTarget::Event(_) | CommentTarget::Placement(_) | CommentTarget::Plan => None,
    }
}

/// 時刻 `t` に重なる攻撃（前後1秒）と、そこからのずれ
fn pin(plan: &Plan, t: f32) -> Option<(String, f32)> {
    let id = plan.event_at(t)?;
    let offset = t - plan.event(&id)?.time;
    Some((id, offset))
}

/// フェーズを差し替える。同じフェーズ（名前か、ログでの名前が同じもの。控えがなければ、始まりが近いものも）は、
/// ID と人が直した名前を残して、始まりだけをログに合わせる。人が足したフェーズは、ログになくても残す
fn replace_phases(plan: &mut Plan, logged: Vec<Phase>, shifts: &[Shift], keep_added: bool, done: &mut Replaced) {
    let mut old = std::mem::take(&mut plan.phases);
    old.iter_mut().for_each(|p| p.start = tenth(to_log_time(shifts, p.start)));
    let mut rest = Vec::new();
    for mut new in logged {
        match old.iter().position(|p| p.called(&new.name)) {
            Some(i) => plan.phases.push(same_phase(old.remove(i), new)),
            None => {
                new.mark_logged();
                rest.push(new);
            }
        }
    }
    for new in rest {
        let gap = |p: &Phase| (p.start - new.start).abs();
        let near = old.iter().enumerate().filter(|(_, p)| keep_added && p.logged.is_none() && gap(p) <= SAME_PHASE_SEC);
        match near.min_by(|a, b| gap(a.1).total_cmp(&gap(b.1))).map(|(i, _)| i) {
            Some(i) => plan.phases.push(same_phase(old.remove(i), new)),
            None => {
                let id = plan.new_id("ph");
                plan.phases.push(Phase { id, ..new });
            }
        }
    }
    for p in old {
        if keep_added && p.logged.is_none() {
            done.kept += 1;
            plan.phases.push(p);
        } else {
            done.lost_edits += usize::from(p.touched());
        }
    }
}

/// プランのフェーズの始まりを、ログの同じフェーズに合わせる。人が足したものは、足したもののまま
/// （ログでの名前を控えると、次のログになかったときに消えてしまう）
fn same_phase(old: Phase, new: Phase) -> Phase {
    Phase { start: new.start, ..old }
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
