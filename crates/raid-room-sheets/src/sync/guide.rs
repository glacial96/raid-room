//! シートを初めて開いた人が、説明を探さずに使えるようにする部品（docs/specs/sheet-layout.md の「初めて開いた人に」）。
//! 見えるところに書く短い案内、タブの並び、「担当」タブの自分の列へのリンク。

use raid_room_core::Plan;
use serde_json::{Value, json};

use super::request::*;

/// タブの並びを今の形にした、表示の作り方の版。これより前の版が作ったタブは、1度だけ並べ直す
pub(super) const ARRANGED_SINCE: u32 = 2;
/// 「担当」タブの表の見出しの行数: メンバー / 列の名前
pub(super) const DUTY_TABLE_HEAD: usize = 2;
/// 「担当」タブの表の上の、見るだけのタブだという案内の行数
const DUTY_GUIDE_ROWS: usize = 1;
/// 「担当」タブの、固定する行数
pub(super) const DUTY_HEAD_ROWS: usize = DUTY_GUIDE_ROWS + DUTY_TABLE_HEAD;
/// 「担当」タブの左の、メンバーの名前の列。右へ送っても見えるように固定する
pub(super) const DUTY_INDEX_COLS: usize = 1;
/// 「担当」タブの、1人ぶんの列の名前。列を足すときは、前の版の幅で読む分けも要る
pub(super) const DUTY_COLUMNS: [&str; 3] = ["時刻", "スキル", "攻撃"];
/// 「担当」タブの、1人ぶんの列の数
pub(super) const DUTY_WIDTH: usize = DUTY_COLUMNS.len();
/// 「担当」タブのいちばん上の案内。自分の担当を最初に見るタブなので、ここで直すものだと思われやすい
const DUTY_GUIDE: &str = "直すのは「軽減表」タブで。";

/// 軽減表の「ボスの攻撃」の見出し。見出しは3行ぶんの高さがあるので、空いているところに書き方を出す
/// （列は隠し行の印で見つけるので、見出しの文は自由に変えてよい）
const ATTACK_HEAD: &str = "ボスの攻撃";
const ATTACK_GUIDE: &str = "スキルを使い始める行に\nチェックを入れます";
/// スキルのアイコンと名前を載せるので、スクウェア・エニックスの著作物利用条件が求める権利表記を付ける（1行で。文は変えない）。
/// 共有する相手を限っていても要る
const COPYRIGHT: &str = "© SQUARE ENIX";

/// 軽減表の「ボスの攻撃」の見出しに書く文
pub(super) fn attack_head() -> String {
    format!("{ATTACK_HEAD}\n\n{ATTACK_GUIDE}\n\n{COPYRIGHT}")
}

/// [`attack_head`] の案内の部分を、小さく細い字にする
pub(super) fn attack_head_style(sheet: i64, row: usize, col: usize) -> Value {
    let small = json!({ "startIndex": utf16(ATTACK_HEAD), "format": { "bold": false, "fontSize": 9 } });
    text_runs(sheet, row, col, vec![json!({ "startIndex": 0, "format": {} }), small])
}

/// `version` の版（タブの印にある）が書いた「担当」タブの、表の始まり（メンバーの見出しの行, 左の列）。その上と左が、[`frame_duties`] の付けたもの。
/// 見出しの文字は人が書き換えられるので、文字では探さない
pub(super) fn duty_corner(version: u32) -> (usize, usize) {
    // 前の版の表には、上の案内の行と、左の名前の列がない
    if version < ARRANGED_SINCE { (0, 0) } else { (DUTY_GUIDE_ROWS, DUTY_INDEX_COLS) }
}

/// 「担当」の表（`table`）に、上の案内の行と、左の名前の列を付ける
pub(super) fn frame_duties(plan: &Plan, sheet: i64, table: Vec<Vec<Value>>) -> Vec<Vec<Value>> {
    let blank = || cell("", &Fmt::default());
    let n_cols = duty_col(plan.members.len());
    let mut rows = vec![vec![blank(); n_cols]];
    rows.extend(table.into_iter().map(|r| std::iter::once(blank()).chain(r).collect()));
    rows.resize(rows.len().max(DUTY_HEAD_ROWS + plan.members.len()), vec![blank(); n_cols]);
    if let Some(guide) = rows[0].get_mut(DUTY_INDEX_COLS) {
        *guide = cell(DUTY_GUIDE, &Fmt { fg: Some(DIM_TEXT), size: Some(9), ..Default::default() });
    }
    for (i, m) in plan.members.iter().enumerate().filter(|(_, m)| !m.name.is_empty()) {
        rows[DUTY_HEAD_ROWS + i][0] = duty_link(sheet, i, &m.name);
    }
    rows
}

/// 「担当」タブの、`i` 番目のメンバーの列
pub(super) fn duty_col(i: usize) -> usize {
    DUTY_INDEX_COLS + i * DUTY_WIDTH
}

/// 「担当」タブの左の列の、名前のリンク（押すと、その人の列へ移る）。
/// 1人3列で横に長く、開いたときに見えるのは2、3人ぶんなので。
/// 1つのセルに全員のリンクを入れると、押したときに番地だけの一覧が出て、だれのものか分からない
fn duty_link(sheet: i64, i: usize, name: &str) -> Value {
    let mut c = cell(name, &Fmt { bold: true, ..Default::default() });
    let uri = format!("#gid={sheet}&range={}{}", col_name(duty_col(i)), DUTY_HEAD_ROWS - 1);
    c["userEnteredFormat"]["textFormat"]["link"] = json!({ "uri": uri });
    c
}

/// Sheets は文字の位置を UTF-16 で数える
fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// セルの文字の一部だけの書式（値を書いたあとに送る）
fn text_runs(sheet: i64, row: usize, col: usize, runs: Vec<Value>) -> Value {
    json!({ "updateCells": {
        "start": { "sheetId": sheet, "rowIndex": row, "columnIndex": col },
        "rows": [{ "values": [{ "textFormatRuns": runs }] }],
        "fields": "textFormatRuns" } })
}

/// 新しく作ったタブ（`true`）を、`tabs` の順で1つ前にあるタブのすぐ右へ動かす。`now` は今のタブの並びで、
/// 新しいタブはその後ろにある。前からあるタブは動かさない（人が並べ替えた順を戻さない）
pub(super) fn place_new_tabs(tabs: &[(i64, bool)], mut now: Vec<i64>) -> Vec<Value> {
    let mut reqs = Vec::new();
    let mut at = 0;
    for (id, is_new) in tabs {
        if *is_new {
            now.insert(at, *id);
            reqs.push(tab_index(*id, at));
        }
        at = now.iter().position(|x| x == id).map_or(at, |i| i + 1);
    }
    reqs
}

/// タブを左からこの順に並べる
pub(super) fn arrange_tabs(ids: &[i64]) -> impl Iterator<Item = Value> {
    // 前から順に置くので、動くのは左向きだけ（右へ動かすときの番号の数え方の違いを避ける）
    ids.iter().enumerate().map(|(i, id)| tab_index(*id, i))
}

/// 軽減表のタブを、軽減表の順に並べ替える。`now` は今のタブの並びと、その軽減表の順番（軽減表のタブでなければ None）。
/// 動かすのは軽減表のタブどうしだけ。同じ軽減表のタブの並びと、ほかのタブ（日程、人が足したもの）の場所は変えない
pub(super) fn sort_plan_tabs(now: &[(i64, Option<usize>)]) -> Vec<Value> {
    let mut sorted: Vec<&(i64, Option<usize>)> = now.iter().filter(|t| t.1.is_some()).collect();
    sorted.sort_by_key(|t| t.1);
    let mut sorted = sorted.into_iter().map(|t| t.0);
    let want: Vec<i64> = now.iter().map(|(id, rank)| if rank.is_some() { sorted.next().unwrap_or(*id) } else { *id }).collect();
    let mut at: Vec<i64> = now.iter().map(|t| t.0).collect();
    let mut reqs = Vec::new();
    for (i, id) in want.iter().enumerate() {
        // 前から順に決めるので、動くのは左向きだけ（`arrange_tabs` と同じ）
        if let Some(from) = at.iter().position(|x| x == id).filter(|from| *from != i) {
            at.remove(from);
            at.insert(i, *id);
            reqs.push(tab_index(*id, i));
        }
    }
    reqs
}

fn tab_index(id: i64, index: usize) -> Value {
    json!({ "updateSheetProperties": { "properties": { "sheetId": id, "index": index }, "fields": "index" } })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 権利表記は、著作物利用条件のとおりの文で、1行に単独で出す
    #[test]
    fn mitigation_head_has_the_copyright_line() {
        assert!(attack_head().lines().any(|l| l == "© SQUARE ENIX"));
    }
}
