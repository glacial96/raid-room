//! 軽減表のフェーズの欄の、人の編集をプランに当てる（docs/specs/sheet-sync.md の 5.2）。

use super::*;

/// フェーズの欄で人が直したもの
#[derive(Debug, Default)]
pub(super) struct PhaseEdits {
    /// 名前を直した（フェーズの ID, 新しい名前）
    pub renamed: Vec<(String, String)>,
    /// 名前を消した（フェーズの ID）
    pub cleared: Vec<String>,
    /// 始まりでない行に書いた（攻撃の行ならその ID, 行の時刻, 名前）
    pub typed: Vec<(Option<String>, f32, String)>,
}

/// フェーズの編集を当てる。攻撃の時刻の編集のあとに呼ぶ（書いた行の、直したあとの時刻から始めるため）
pub(super) fn apply_phase_edits(plan: &mut Plan, edits: PhaseEdits, out: &mut SheetEdits) {
    let before = plan.phases.clone();
    for (id, name) in edits.renamed {
        if let Some(p) = plan.phases.iter_mut().find(|p| p.id == id) {
            p.name = name;
        }
    }
    // 消した名前が別の行に書いてあれば、同じフェーズを動かしたとみなす
    let (mut cleared, rest): (Vec<Phase>, Vec<Phase>) =
        std::mem::take(&mut plan.phases).into_iter().partition(|p| edits.cleared.contains(&p.id));
    plan.phases = rest;
    // (始まり, 名前, 人が足した行に書いたか)
    let mut typed: Vec<(f32, String, bool)> = edits
        .typed
        .into_iter()
        .map(|(id, t, name)| (id.as_ref().and_then(|id| plan.event(id)).map_or(t, |e| e.time), name, id.is_none()))
        .collect();
    typed.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (start, name, on_new_row) in typed {
        // もうそのフェーズの中（下の行まで同じ名前で埋めたときなど）
        if plan.phase_at(start).is_some_and(|p| p.name == name) {
            continue;
        }
        if let Some(i) = cleared.iter().position(|p| p.name == name) {
            plan.phases.push(Phase { start, ..cleared.remove(i) });
            continue;
        }
        // すぐ次のフェーズと同じ名前なら、その始まりを早めた
        let next = plan.phases.iter_mut().filter(|p| p.start > start).min_by(|a, b| a.start.total_cmp(&b.start));
        if let Some(p) = next.filter(|p| p.name == name) {
            p.start = start;
            continue;
        }
        if on_new_row {
            out.notes.push(format!("軽減表の足した行から、フェーズ「{name}」を {} から始めました", format_time(start)).into());
        }
        let id = plan.new_id("ph");
        plan.phases.push(Phase { id, name, start, logged: None });
    }
    for p in &plan.phases {
        match before.iter().find(|b| b.id == p.id) {
            None => out.added += 1,
            Some(b) if b.name != p.name || b.start != p.start => out.changed += 1,
            Some(_) => {}
        }
    }
    out.removed += before.iter().filter(|b| plan.phases.iter().all(|p| p.id != b.id)).count();
}
