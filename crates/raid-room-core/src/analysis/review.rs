//! 練習のログと予定の照合（docs/specs/practice-review.md）。

use super::*;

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

/// ログの攻撃とプランの攻撃を、名前と時刻の近さで結ぶ（ログの番号, プランの番号, 時刻の差）。ログの時刻順
pub(super) fn match_events(plan: &Plan, actual: &Plan) -> Vec<(usize, usize, f32)> {
    let mut log: Vec<(usize, &BossEvent)> = actual.events.iter().enumerate().collect();
    log.sort_by(|a, b| a.1.time.total_cmp(&b.1.time));
    let mut used = vec![false; plan.events.len()];
    let mut raw: Vec<(usize, usize, f32)> = Vec::new();
    for (li, e) in log {
        let recent = median(raw.iter().rev().take(5).map(|(_, _, d)| *d)).unwrap_or(0.0);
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
            raw.push((li, i, d));
        }
    }
    raw
}

/// ログの時刻をプランの時刻に直すためのずれ（ログの時刻, その攻撃でのずれ）。
/// フェーズの移る早さは練習ごとに違い、絶では後半が数秒ずれる。攻撃どうしを名前で結んで、その差を測る。
/// 結び違いに引っぱられないよう、前後をあわせた5件の中央値にする
fn align_log(plan: &Plan, actual: &Plan) -> Vec<(f32, f32)> {
    let raw = match_events(plan, actual);
    (0..raw.len())
        .map(|i| {
            let around = &raw[i.saturating_sub(2)..(i + 3).min(raw.len())];
            (actual.events[raw[i].0].time, median(around.iter().map(|(_, _, d)| *d)).unwrap_or(0.0))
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
    /// そこまで進んだ配置すべての回数。次の練習日と比べるために残す
    pub counts: Vec<PlacementCount>,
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
    let counts = out
        .iter()
        .filter(|h| h.reached > 0)
        .map(|h| PlacementCount { placement_id: h.placement_id.clone(), off: h.off(), reached: h.reached })
        .collect();
    out.retain(|h| h.off() >= HABIT);
    out.sort_by(|a, b| b.off().cmp(&a.off()).then(a.reached.cmp(&b.reached)).then(a.time.total_cmp(&b.time)));
    PracticeSummary { pulls: pulls.len(), deepest, unmatched_members: unmatched, habits: out, counts }
}

/// 予定の時刻を、実際に使っている時刻へ動かす案
#[derive(Debug, Clone, PartialEq)]
pub struct Retime {
    pub placement_id: String,
    /// 動かした後の時刻
    pub time: f32,
    /// その時刻なら予定どおりになる回数
    pub on_time: usize,
}

/// いつも同じだけずれている配置について、予定のほうを動かす案。動かすかは人が決める。
/// 出すのは、進んだ回の半分より多くが同じ時刻の近くで使っていて、動かしても受ける攻撃が減らず、リキャストの競合も増えないとき
/// （遅れて攻撃に間に合っていないものは、予定ではなく使い方を直すところなので出さない）
pub fn suggest_times(plan: &Plan, book: &SkillBook, habits: &[Habit]) -> Vec<Retime> {
    let conflicting = |p: &Plan| -> HashSet<String> { conflicts(p, book).into_iter().map(|c| c.placement_id).collect() };
    let already = conflicting(plan);
    habits
        .iter()
        .filter(|h| h.reached >= 3)
        .filter_map(|h| {
            let used: Vec<f32> = h.early.iter().map(|s| -s).chain(h.late.iter().copied()).collect();
            let shift = median(used.iter().copied())?;
            let on_time = used.iter().filter(|s| (*s - shift).abs() <= ON_TIME_SEC).count();
            if on_time * 2 <= h.reached {
                return None;
            }
            let time = ((h.time + shift) * 10.0).round() / 10.0;
            let skill = book.get(&h.skill_id)?;
            let after = attacks_covered(plan, skill, time);
            if !attacks_covered(plan, skill, h.time).iter().all(|e| after.contains(e)) {
                return None;
            }
            let mut moved = plan.clone();
            moved.placement_mut(&h.placement_id)?.time = time;
            conflicting(&moved).is_subset(&already).then(|| Retime { placement_id: h.placement_id.clone(), time, on_time })
        })
        .collect()
}

/// これ以上ずれたら「よくずれる」とみなす回数
const HABIT: usize = 2;

/// 1つの配置の、1晩での「ずれた回数 / そこまで進んだ回数」
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlacementCount {
    pub placement_id: String,
    pub off: usize,
    pub reached: usize,
}

/// 1日の練習の控え。次の練習日と比べるために残す。その日のプランと比べた回数なので、あとでプランを直しても変えない
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PracticeDay {
    /// レポートのコード（同じレポートをもう一度照合したときに見分ける）
    pub report: String,
    /// レポートの始まった時刻（UNIX ミリ秒）
    pub start_ms: f64,
    pub pulls: usize,
    pub counts: Vec<PlacementCount>,
}

impl PracticeDay {
    pub fn count(&self, placement_id: &str) -> Option<&PlacementCount> {
        self.counts.iter().find(|c| c.placement_id == placement_id)
    }
}

/// 残しておく練習日の数
const KEEP_DAYS: usize = 20;
/// これより近いレポートは、同じ日の続き（ログを取り直した）とみなす（12時間）
const SAME_DAY_MS: f64 = 12.0 * 3_600_000.0;

/// 練習日の控えを足す（古い順）。同じレポートは、戦闘が増えたとき（練習の途中で照合したあと）だけ入れ替える。
/// 増えていないのに入れ替えると、直したあとのプランとの比較になって、その日に何がずれていたかが消える
pub fn record_practice(days: &mut Vec<PracticeDay>, day: PracticeDay) {
    match days.iter_mut().find(|d| d.report == day.report) {
        Some(old) if day.pulls > old.pulls => *old = day,
        Some(_) => return,
        None => days.push(day),
    }
    days.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    let extra = days.len().saturating_sub(KEEP_DAYS);
    days.drain(..extra);
}

/// `start_ms` に始まったレポートの、前の練習日
pub fn previous_practice(days: &[PracticeDay], start_ms: f64) -> Option<&PracticeDay> {
    days.iter().filter(|d| d.start_ms + SAME_DAY_MS <= start_ms).max_by(|a, b| a.start_ms.total_cmp(&b.start_ms))
}

/// 前の練習日によくずれていて（2回以上で、4回に1回以上）、今回は直った配置（時刻順）。
/// 14回中2回が20回中1回になったようなものは、たまたまの差なので数えない。
/// 直ったとみなすのは、2回以上そこまで進んで一度もずれなかったとき。4回以上進んだなら1回のずれは許す
pub fn fixed_since(plan: &Plan, before: &PracticeDay, now: &PracticeSummary) -> Vec<PlacementCount> {
    let mut out: Vec<(f32, PlacementCount)> = now
        .counts
        .iter()
        .filter(|c| before.count(&c.placement_id).is_some_and(|b| b.off >= HABIT && b.off * 4 >= b.reached))
        .filter(|c| (c.off == 0 && c.reached >= 2) || (c.off == 1 && c.reached >= 4))
        .filter_map(|c| Some((plan.placements.iter().find(|p| p.id == c.placement_id)?.time, c.clone())))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, c)| c).collect()
}

/// メンバーはジョブで対応づける（同じジョブが2人なら名前が同じ人、なければ順番に）。
/// ジョブが決まっていない枠は、残っている同じロールの人と対応づける（docs/specs/party-slots.md）。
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
        downs
            .iter()
            .any(|d| d.member_id == aid && to_plan_time(&shifts, d.from) <= t && d.to.is_none_or(|to| t < to_plan_time(&shifts, to)))
    };
    let mut out = Vec::new();
    for (pid, aid) in &map {
        let mut skills: Vec<&str> = plan.placements.iter().filter(|p| &p.member_id == pid).map(|p| p.skill_id.as_str()).collect();
        skills.extend(actual.placements.iter().filter(|p| &p.member_id == aid).map(|p| p.skill_id.as_str()));
        skills.sort();
        skills.dedup();
        for sid in skills {
            let planned: Vec<_> = plan.placements.iter().filter(|p| &p.member_id == pid && p.skill_id == sid).collect();
            let mut casts: Vec<f32> = actual
                .placements
                .iter()
                .filter(|p| &p.member_id == aid && p.skill_id == sid)
                .map(|p| to_plan_time(&shifts, p.time))
                .collect();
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
