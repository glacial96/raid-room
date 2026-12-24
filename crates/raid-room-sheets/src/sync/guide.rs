//! シートを初めて開いた人が、説明を探さずに使えるようにする部品（docs/specs/sheet-layout.md の「初めて開いた人に」）。
//! 見えるところに書く短い案内、タブの並び、「担当」タブの自分の列へのリンク。

use serde_json::{Value, json};

use super::request::*;

/// タブの並びを今の形にした、表示の作り方の版。これより前の版が作ったタブは、1度だけ並べ直す
pub(super) const ARRANGED_SINCE: u32 = 2;
/// 「担当」タブの見出しの行数: 見るだけのタブだという案内 / メンバー / 列の名前
pub(super) const DUTY_HEAD_ROWS: usize = 3;
/// 「担当」タブの左の、メンバーの名前の列。右へ送っても見えるように固定する
pub(super) const DUTY_INDEX_COLS: usize = 1;
/// 「担当」タブのいちばん上の案内。自分の担当を最初に見るタブなので、ここで直すものだと思われやすい
pub(super) const DUTY_GUIDE: &str =
    "見るだけの一覧です。直すのは「軽減表」タブで。左の自分の名前を押し、出てきたリンクを押すと、自分の列へ移れます。";

/// 軽減表の「ボスの攻撃」の見出し。見出しは3行ぶんの高さがあるので、空いているところに書き方を出す
/// （列は隠し行の印で見つけるので、見出しの文は自由に変えてよい）
const ATTACK_HEAD: &str = "ボスの攻撃";
const ATTACK_GUIDE: &str =
    "スキルを使い始める行に\nチェックを入れます。\n効果が続く行は、自動で\n色が付きます。\n\n自分が使う順は、\n「担当」タブにあります。";

/// 軽減表の「ボスの攻撃」の見出しに書く文
pub(super) fn attack_head() -> String {
    format!("{ATTACK_HEAD}\n\n{ATTACK_GUIDE}")
}

/// [`attack_head`] の案内の部分を、小さく細い字にする
pub(super) fn attack_head_style(sheet: i64, row: usize, col: usize) -> Value {
    let small = json!({ "startIndex": utf16(ATTACK_HEAD), "format": { "bold": false, "fontSize": 9 } });
    text_runs(sheet, row, col, vec![json!({ "startIndex": 0, "format": {} }), small])
}

/// 「担当」タブの、`i` 番目のメンバーの列（1人3列）
pub(super) fn duty_col(i: usize) -> usize {
    DUTY_INDEX_COLS + i * 3
}

/// 「担当」タブの左の列の、名前のリンク（押すと、その人の列へ移る）。
/// 1人3列で横に長く、開いたときに見えるのは2、3人ぶんなので。
/// 1つのセルに全員のリンクを入れると、押したときに番地だけの一覧が出て、だれのものか分からない
pub(super) fn duty_link(sheet: i64, i: usize, name: &str) -> Value {
    let mut c = cell(name, &Fmt { center: true, bold: true, ..Default::default() });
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

/// タブを左からこの順に並べる
pub(super) fn arrange_tabs(ids: &[i64]) -> impl Iterator<Item = Value> {
    // 前から順に置くので、動くのは左向きだけ（右へ動かすときの番号の数え方の違いを避ける）
    ids.iter()
        .enumerate()
        .map(|(i, id)| json!({ "updateSheetProperties": { "properties": { "sheetId": id, "index": i }, "fields": "index" } }))
}
