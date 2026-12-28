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
    /// 違うボスのログなので、攻撃といっしょに消えたコメントの数
    pub lost_comments: usize,
    /// 違うボスのログなので消えた、人が直した・足した攻撃とフェーズの数
    pub lost_edits: usize,
    /// ログにないが残した、人の手が入った（足した・直した・コメントを付けた）攻撃とフェーズの数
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
/// - 人の手が入った攻撃（足した・直した・コメントを付けた）は、ログになくても残し、まわりの攻撃と一緒に動かす。
///   立ち位置などで出たり出なかったりする攻撃があり、消すと、次のログで戻っても直した名前は戻らない
/// - ほかの、対応する攻撃がない古い攻撃は消える。その攻撃を受けていた割り当てと、どの攻撃も受けていなかった割り当ては、
///   いちばん近い攻撃と同じだけ動かす（古い時刻に残すと、まわりの攻撃とずれていく）
/// - オートアタックの区間は、重なりで結ぶ（`match_autos`）。ログによって切れ目が違うので、余った区間は重なる区間にまとめる
/// - 違うボスのログなら（`same_boss`。アプリは先に確かめる）、人の手が入ったものも、合わなければ消す
pub fn replace_events(plan: &mut Plan, book: &SkillBook, imported: Plan) -> Replaced {
    let keep = same_boss(plan, &imported) != Some(false);
    // ジョブを変えて外れているスキルも、置いてあるものと同じに動かす（ジョブを戻したときに、正しい時刻に戻るように）
    let seats = plan.unpark_all();
    // 差し替える前に、各割り当てが受けていた攻撃とずれを覚える
    let anchors: Vec<(String, Option<(String, f32)>)> =
        plan.placements.iter().map(|p| (p.id.clone(), anchor(plan, book, p).map(|e| (e.id.clone(), p.time - e.time)))).collect();
    let pairs = match_events(plan, &imported);
    let shifts = shifts(plan, &imported, &pairs);
    let moves = Moves { attacks: pairs.iter().map(|(li, pi, _)| (plan.events[*pi].time, imported.events[*li].time)).collect(), shifts };
    let autos = if keep { match_autos(plan, &imported, &moves) } else { Vec::new() };
    let matched = pairs.iter().map(|(li, pi, _)| (*li, *pi)).chain(autos);
    let mut same: HashMap<usize, String> = matched.map(|(li, pi)| (li, plan.events[pi].id.clone())).collect();
    let unmatched: Vec<String> = plan.events.iter().map(|e| e.id.clone()).filter(|id| !same.values().any(|s| s == id)).collect();
    let members = match_members(plan, &Plan { members: imported.members.clone(), ..Default::default() });
    // プランで決めてあり、いまも使えるものだけを残す（使えないものは、ログの値に直す）
    let mut chosen: HashMap<String, Vec<String>> =
        plan.events.iter().filter(|e| !e.is_autos() && plan.chosen_takers(e).is_some()).map(|e| (e.id.clone(), e.takers.clone())).collect();

    for c in &mut plan.comments {
        if let CommentTarget::Time(t) | CommentTarget::Member { time: t, .. } = &mut c.target {
            *t = moves.at(*t);
        }
    }
    let commented: HashSet<String> =
        plan.comments.iter().filter_map(|c| if let CommentTarget::Event(id) = &c.target { Some(id.clone()) } else { None }).collect();
    // 人が長さを決めた区間（ID と、差し替えたあとの始まり・終わり）。ログの区間に始まりだけを合わせると、違う時間へ動いてしまう
    let own: Vec<(String, f32, f32)> = plan
        .events
        .iter()
        .filter(|e| keep && e.own_length())
        .map(|e| {
            let start = moves.at(e.time);
            (e.id.clone(), start, start + e.end() - e.time)
        })
        .collect();
    for (li, mut e) in imported.events.into_iter().enumerate() {
        e.takers = to_plan_members(&members, &e.takers);
        match same.remove(&li).and_then(|id| plan.event_mut(&id)) {
            Some(o) => {
                if let Some(takers) = chosen.remove(&o.id) {
                    e.takers = takers;
                }
                o.take_from_log(e);
                if let Some((_, start, _)) = own.iter().find(|(id, ..)| *id == o.id) {
                    o.time = *start;
                }
            }
            // 人がまとめた区間の中にあるもの（足すと、同じ時間の区間が二重になる）
            None if own.iter().any(|(_, from, to)| e.is_autos() && mostly_in(&e, *from, *to)) => {}
            None => {
                e.id = plan.new_id("e");
                e.mark_logged();
                plan.events.push(e);
            }
        }
    }
    let old_ids = unmatched.clone();
    let unmatched: Vec<String> = unmatched.into_iter().filter(|id| !keep || !fold_autos(plan, id, &old_ids, &moves)).collect();
    let mut done = Replaced::default();
    let comments = plan.comments.len();
    for id in &unmatched {
        let Some(e) = plan.event_mut(id) else { continue };
        if keep && (e.touched() || commented.contains(id)) {
            e.time = moves.at(e.time);
            done.kept += 1;
        } else {
            done.lost_edits += usize::from(e.touched());
            plan.remove_event(id);
        }
    }
    done.lost_comments = comments - plan.comments.len();
    replace_phases(plan, imported.phases, &moves, keep, &mut done);
    plan.sort();
    take_hp_from_log(plan, &imported.members, imported.barriers);
    for (pid, anchor) in anchors {
        let attack = anchor.as_ref().and_then(|(eid, offset)| Some(plan.event(eid)?.time + offset));
        let lost = anchor.is_some() && attack.is_none();
        done.orphaned += usize::from(lost);
        let Some(p) = plan.placement_mut(&pid) else { continue };
        let new = attack.map_or_else(|| moves.at(p.time), tenth);
        if (new - p.time).abs() > 0.05 {
            p.time = new;
            done.moved += usize::from(!lost);
        }
        // 区間は回ごとに変わるので、動いた先で届かなくなった結び付きは外す
        let Some(p) = plan.placement(&pid) else { continue };
        let linked = p.event.as_deref().and_then(|id| plan.event(id)).filter(|e| e.is_autos());
        let lost = linked.is_some_and(|e| book.get(&p.skill_id).is_some_and(|s| !crate::link::reaches(s, p.time, e)));
        if let Some(p) = plan.placement_mut(&pid).filter(|_| lost) {
            p.event = None;
        }
    }
    plan.park_again(book, &seats);
    done
}

/// 割り当てを合わせて動かす攻撃。オートアタックの区間は、始まりも切れ目も回ごとに違うので使わない
/// （区間に結び付けた割り当ては、結び付けていないものと同じく、効果中に来るほかの攻撃と動かす）
fn anchor<'a>(plan: &'a Plan, book: &SkillBook, p: &crate::plan::Placement) -> Option<&'a BossEvent> {
    let event = p.event.clone().filter(|id| plan.event(id).is_some_and(|e| !e.is_autos()));
    attack_for(plan, book, &crate::plan::Placement { event, ..p.clone() }).filter(|e| !e.is_autos())
}

/// オートアタックの区間どうしの重なり（秒）。`old` は前の時刻なので、`moves` で新しい時刻に直して比べる。
/// 人が長さを直した区間は、ログでの長さで比べる（延ばした先にある、別の区間と結ばないように）。
/// 離れていれば None。短い区間でも、近ければ同じとみなせるように、前後に少し広げる
fn autos_overlap(moves: &Moves, old: &BossEvent, new: &BossEvent) -> Option<f32> {
    const NEAR_SEC: f32 = 2.0;
    let start = moves.at(old.time);
    let secs = old.logged.as_ref().and_then(|l| l.autos).or(old.autos).map_or(0.0, |a| a.secs);
    let len = (start + secs).min(new.end()) - start.max(new.time) + NEAR_SEC;
    (len > 0.0).then_some(len)
}

/// 区間の半分以上が `from`〜`to` に入るか
fn mostly_in(e: &BossEvent, from: f32, to: f32) -> bool {
    let inside = e.end().min(to) - e.time.max(from);
    inside >= 0.0 && inside * 2.0 >= e.end() - e.time
}

/// オートアタックの区間を、重なりの大きい順に1つずつ結ぶ（ログの番号, プランの番号）。
/// 人が直した区間は、直したものが1つの区間に残るように先に結ぶ
fn match_autos(plan: &Plan, log: &Plan, moves: &Moves) -> Vec<(usize, usize)> {
    let of = |p: &Plan| -> Vec<usize> { (0..p.events.len()).filter(|i| p.events[*i].is_autos()).collect() };
    let mut all: Vec<(bool, f32, usize, usize)> = Vec::new();
    for pi in of(plan) {
        for li in of(log) {
            let old = &plan.events[pi];
            all.extend(autos_overlap(moves, old, &log.events[li]).map(|len| (!old.touched(), len, li, pi)));
        }
    }
    all.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)).then((a.2, a.3).cmp(&(b.2, b.3))));
    let (mut logs, mut plans, mut out) = (HashSet::new(), HashSet::new(), Vec::new());
    for (_, _, li, pi) in all {
        if !logs.contains(&li) && !plans.contains(&pi) {
            logs.insert(li);
            plans.insert(pi);
            out.push((li, pi));
        }
    }
    out
}

/// 結べなかった古い区間 `id` を、重なる新しい区間にまとめる（ログによって1つの区間が2つに割れたり、つながったりするので、
/// 残すと同じ時間の区間が二重になる）。コメントと結び付きは移す。人が直した区間と、重なる区間がないものは、まとめない
fn fold_autos(plan: &mut Plan, id: &str, unmatched: &[String], moves: &Moves) -> bool {
    let Some(old) = plan.event(id).filter(|e| e.is_autos() && !e.touched()) else { return false };
    let new = plan.events.iter().filter(|e| e.is_autos() && !unmatched.contains(&e.id));
    let best = new.filter_map(|e| Some((autos_overlap(moves, old, e)?, e.id.clone()))).max_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, to)) = best else { return false };
    for c in plan.comments.iter_mut().filter(|c| c.target == CommentTarget::Event(id.to_string())) {
        c.target = CommentTarget::Event(to.clone());
    }
    for p in plan.placements.iter_mut().filter(|p| p.event.as_deref() == Some(id)) {
        p.event = Some(to.clone());
    }
    plan.remove_event(id)
}

/// プランの時刻を、差し替えたあとの時刻に直すもの。攻撃に合わせて書いたもの（コメント・フェーズの始まりなど）が、
/// 攻撃とずれないように、重なる攻撃（前後1秒）があればそれと、なければ近くの攻撃と同じだけ動かす
struct Moves {
    /// 結べた攻撃の（前の時刻, 新しい時刻）
    attacks: Vec<(f32, f32)>,
    shifts: Vec<Shift>,
}

impl Moves {
    fn at(&self, t: f32) -> f32 {
        let gap = |a: &&(f32, f32)| (a.0 - t).abs();
        let on = self.attacks.iter().filter(|a| gap(a) <= 1.0 + EPS).min_by(|a, b| gap(a).total_cmp(&gap(b)));
        tenth(on.map_or_else(|| to_log_time(&self.shifts, t), |(old, new)| t + new - old))
    }
}

/// フェーズを差し替える。同じフェーズ（名前か、ログでの名前が同じもの。控えがなければ、始まりが近いものも）は、
/// ID と人が直した名前を残して、始まりだけをログに合わせる。人が足した・名前を直したフェーズは、ログになくても残す
fn replace_phases(plan: &mut Plan, logged: Vec<Phase>, moves: &Moves, keep: bool, done: &mut Replaced) {
    let mut old = std::mem::take(&mut plan.phases);
    old.iter_mut().for_each(|p| p.start = moves.at(p.start));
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
        let near = old.iter().enumerate().filter(|(_, p)| keep && p.logged.is_none() && gap(p) <= SAME_PHASE_SEC);
        match near.min_by(|a, b| gap(a.1).total_cmp(&gap(b.1))).map(|(i, _)| i) {
            Some(i) => plan.phases.push(same_phase(old.remove(i), new)),
            None => {
                let id = plan.new_id("ph");
                plan.phases.push(Phase { id, ..new });
            }
        }
    }
    for p in old {
        if keep && p.touched() {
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
