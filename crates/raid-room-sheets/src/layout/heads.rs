//! 軽減表の1行目の、枠の見出し（「ナイト」「忍者2」）。選び直すと、その枠のジョブが変わる（docs/specs/sheet-sync.md の 4）。
//! 枠への当て方は [`crate::slots`]。

use super::*;

/// 枠を足す列の印（いちばん右）と、見出しの文字
pub const ADD_KEY: &str = "add";
pub const ADD_LABEL: &str = "＋ ジョブ";
/// 前の版が書いた文字
const OLD_ADD_LABEL: &str = "＋ 参加者";

/// 人が選び直した見出し
#[derive(Debug, Clone, PartialEq)]
pub struct HeadEdit {
    /// 枠の ID。枠を足す列なら None
    pub member: Option<String>,
    pub col: usize,
    /// 書かれている文字。空なら消した
    pub text: String,
}

/// 見出しのうち、書き出したとき（`plan` は人の編集を当てる前の正本）から変わったもの。枠を足す列のない、前の版の表なら空
pub fn head_edits(plan: &Plan, book: &SkillBook, grid: &Grid) -> Vec<HeadEdit> {
    let text = |r: usize, c: usize| grid.get(r).and_then(|x| x.get(c)).map(cell_str).unwrap_or_default();
    let keys: Vec<String> = grid.get(KEY_ROW).map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
    let Some(add) = keys.iter().position(|k| k == ADD_KEY) else { return Vec::new() };
    let mut out = Vec::new();
    for m in &plan.members {
        let cols: Vec<usize> =
            (0..keys.len()).filter(|c| keys[*c].split_once('|').is_some_and(|k| k.0 == m.id) || keys[*c] == note_key(&m.id)).collect();
        let Some(first) = cols.first() else { continue };
        let written = cols.iter().find(|c| !text(0, **c).is_empty());
        let now = written.map(|c| text(0, *c)).unwrap_or_default();
        // 見出しは左端の列にあるので、その列を消すと一緒に消える。枠を外したのとは違う
        let intact = book.for_member(m).first().map_or_else(|| note_key(&m.id), |s| column_key(&m.id, &s.id)) == keys[*first];
        if now != member_label(plan, &m.id) && (intact || !now.is_empty()) {
            out.push(HeadEdit { member: Some(m.id.clone()), col: *written.unwrap_or(first), text: now });
        }
    }
    let now = text(0, add);
    if !now.is_empty() && now != ADD_LABEL && now != OLD_ADD_LABEL {
        out.push(HeadEdit { member: None, col: add, text: now });
    }
    out
}
