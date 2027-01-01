//! Google Sheets API の `batchUpdate` の要求を組み立てる部品（セル・書式・範囲・タブ）。何を書くかは [`super::tabs`]。

use raid_room_core::job::Role;
use serde_json::{Value, json};

use super::paint::Paint;

// ─── 色と書式 ───

pub(super) fn rgb(hex: u32) -> Value {
    json!({
        "red": ((hex >> 16) & 0xff) as f64 / 255.0,
        "green": ((hex >> 8) & 0xff) as f64 / 255.0,
        "blue": (hex & 0xff) as f64 / 255.0,
    })
}

pub(super) fn role_color(role: Option<Role>) -> u32 {
    match role {
        Some(Role::Tank) => 0x3a6fd8,
        Some(Role::Healer) => 0x23995a,
        Some(_) => 0xcf4848,
        None => 0x777777,
    }
}

pub(super) fn role_pastel(role: Option<Role>) -> u32 {
    match role {
        Some(Role::Tank) => 0xdde7fb,
        Some(Role::Healer) => 0xd8f1e3,
        Some(_) => 0xf8dddd,
        None => 0xeeeeee,
    }
}

/// 見出しの文字
pub(super) const WHITE: u32 = 0xffffff;
pub(super) const HEAD_BG: u32 = 0x2b3240;
pub(super) const TB_BG: u32 = 0xfde8e8;
pub(super) const RAIDWIDE_BG: u32 = 0xfff4d6;
pub(super) const DIM_TEXT: u32 = 0x8a91a0;
/// 読み取れなかった書き込み
pub(super) const KEPT_BG: u32 = 0xfde8c8;
/// 軽減が足りない攻撃
pub(super) const LOW_BG: u32 = 0xf8d0d0;
pub(super) const LOW_TEXT: u32 = 0xb03030;
/// まだ答えていない人の数（アプリのライトの注意の色と同じ）
pub(super) const WAITING_TEXT: u32 = 0x8f6100;

/// アプリが塗る色か。これ以外の色は、人が付けたものとして残す（[`super::paint`]）。
/// 塗る色を変えても前の色はここに残す（前の版が塗った色が、人の色として残り続けないように）
pub(super) fn is_app_color(c: u32) -> bool {
    let roles = [Some(Role::Tank), Some(Role::Healer), Some(Role::Melee), None];
    [HEAD_BG, TB_BG, RAIDWIDE_BG, DIM_TEXT, KEPT_BG, LOW_BG, LOW_TEXT, WAITING_TEXT].contains(&c)
        || roles.iter().any(|r| c == role_color(*r) || c == role_pastel(*r))
}

#[derive(Default, Clone)]
pub(super) struct Fmt {
    pub(super) bg: Option<u32>,
    pub(super) fg: Option<u32>,
    pub(super) bold: bool,
    pub(super) size: Option<u32>,
    pub(super) center: bool,
    pub(super) vertical_text: bool,
    pub(super) wrap: bool,
    pub(super) valign_bottom: bool,
}

pub(super) fn cell(text: &str, f: &Fmt) -> Value {
    let mut text_format = json!({ "bold": f.bold });
    if let Some(fg) = f.fg {
        text_format["foregroundColor"] = rgb(fg);
    }
    if let Some(sz) = f.size {
        text_format["fontSize"] = json!(sz);
    }
    let mut fmt = json!({ "textFormat": text_format, "verticalAlignment": if f.valign_bottom { "BOTTOM" } else { "MIDDLE" } });
    if let Some(bg) = f.bg {
        fmt["backgroundColor"] = rgb(bg);
    }
    if f.center {
        fmt["horizontalAlignment"] = json!("CENTER");
    }
    if f.vertical_text {
        fmt["textRotation"] = json!({ "vertical": true });
    }
    // 縦書きの見出しも折り返す。縦書きを描かない表示（公開リンクの htmlview など）でも、
    // 細い列の中で名前が数文字ずつ折り返されて最後まで読めるようにするため。
    fmt["wrapStrategy"] = json!(if f.wrap || f.vertical_text { "WRAP" } else { "CLIP" });
    json!({ "userEnteredValue": { "stringValue": text }, "userEnteredFormat": fmt })
}

pub(super) fn formula(f: &str, fmt: Value) -> Value {
    json!({ "userEnteredValue": { "formulaValue": f }, "userEnteredFormat": fmt })
}

pub(super) fn number(v: f64, fmt: Value) -> Value {
    json!({ "userEnteredValue": { "numberValue": v }, "userEnteredFormat": fmt })
}

pub(super) fn boolean(v: bool) -> Value {
    json!({ "userEnteredValue": { "boolValue": v } })
}

/// 列番号（0始まり）を A1 形式の列名に
pub(super) fn col_name(c: usize) -> String {
    let mut s = String::new();
    let mut c = c + 1;
    while c > 0 {
        let r = (c - 1) % 26;
        s.insert(0, (b'A' + r as u8) as char);
        c = (c - 1) / 26;
    }
    s
}

/// シートに書く時刻の値。「1:23」と手で打つと、シートは 1時間23分（83/1440 日）として数値にする。
/// それと同じ単位（秒 / 1440）にそろえ、表示は「[h]:mm」にする（1:23 と見える）
pub(super) fn sheet_time(t: f32) -> f64 {
    t as f64 / 1440.0
}

pub(super) fn grid_range(sheet: i64, r0: usize, r1: usize, c0: usize, c1: usize) -> Value {
    json!({ "sheetId": sheet, "startRowIndex": r0, "endRowIndex": r1, "startColumnIndex": c0, "endColumnIndex": c1 })
}

pub(super) fn col_width(sheet: i64, c0: usize, c1: usize, px: u32) -> Value {
    json!({ "updateDimensionProperties": {
        "range": { "sheetId": sheet, "dimension": "COLUMNS", "startIndex": c0, "endIndex": c1 },
        "properties": { "pixelSize": px }, "fields": "pixelSize" } })
}

pub(super) fn row_height(sheet: i64, r0: usize, r1: usize, px: u32) -> Value {
    json!({ "updateDimensionProperties": {
        "range": { "sheetId": sheet, "dimension": "ROWS", "startIndex": r0, "endIndex": r1 },
        "properties": { "pixelSize": px }, "fields": "pixelSize" } })
}

pub(super) fn hide(sheet: i64, dim: &str, i0: usize, i1: usize) -> Value {
    json!({ "updateDimensionProperties": {
        "range": { "sheetId": sheet, "dimension": dim, "startIndex": i0, "endIndex": i1 },
        "properties": { "hiddenByUser": true }, "fields": "hiddenByUser" } })
}

/// `from` から `end` の行のうち、`hidden` に入れた行だけを隠す。ほかの行は出す（行が動いて、別の行が隠れたままにならないように）
pub(super) fn hide_rows(sheet: i64, (from, end): (usize, usize), hidden: &[usize], reqs: &mut Vec<Value>) {
    let mut show = hide(sheet, "ROWS", from, end);
    show["updateDimensionProperties"]["properties"]["hiddenByUser"] = json!(false);
    reqs.push(show);
    reqs.extend(hidden.chunk_by(|a, b| a + 1 == *b).map(|run| hide(sheet, "ROWS", run[0], run[run.len() - 1] + 1)));
}

/// 時刻の列は文字列のままにする（「1:23」が時刻として数値化されないように）
pub(super) fn text_format(range: Value) -> Value {
    json!({ "repeatCell": { "range": range,
        "cell": { "userEnteredFormat": { "numberFormat": { "type": "TEXT" } } },
        "fields": "userEnteredFormat.numberFormat" } })
}

/// 行の高さを、折り返した文が全部見えるように合わせる（列の幅を決めたあとに送る）
pub(super) fn fit_rows(sheet: i64, start: usize, end: usize) -> Value {
    json!({ "autoResizeDimensions": { "dimensions": { "sheetId": sheet, "dimension": "ROWS", "startIndex": start, "endIndex": end } } })
}

pub(super) fn protect(range: Value, description: &str) -> Value {
    json!({ "addProtectedRange": { "protectedRange": {
        "range": range, "description": description, "warningOnly": true } } })
}

pub(super) fn write_rows(sheet: i64, rows: Vec<Vec<Value>>) -> Value {
    json!({ "updateCells": {
        "start": { "sheetId": sheet, "rowIndex": 0, "columnIndex": 0 },
        "rows": rows.into_iter().map(|r| json!({ "values": r })).collect::<Vec<_>>(),
        "fields": "userEnteredValue,userEnteredFormat,note" } })
}

// ─── タブの準備 ───

pub(super) struct TabSpec<'a> {
    pub(super) title: &'a str,
    pub(super) rows: usize,
    pub(super) cols: usize,
    pub(super) frozen_rows: usize,
    pub(super) frozen_cols: usize,
    pub(super) hidden: bool,
}

/// タブを用意する（`existing` がなければ作り、あれば中身・書式・保護・入力規則を消して作り直す）。
/// シートIDは変えないので、タブへのリンクは切れない
pub(super) fn prepare_tab(existing: Option<&Value>, spec: &TabSpec, next_id: &mut i64, reqs: &mut Vec<Value>) -> i64 {
    let grid = json!({
        "rowCount": spec.rows.max(1), "columnCount": spec.cols.max(1),
        "frozenRowCount": spec.frozen_rows, "frozenColumnCount": spec.frozen_cols,
    });
    let Some(sheet) = existing else {
        *next_id += 1;
        let id = *next_id;
        let props = json!({ "sheetId": id, "title": spec.title, "hidden": spec.hidden, "gridProperties": grid });
        reqs.push(json!({ "addSheet": { "properties": props } }));
        return id;
    };
    let id = sheet["properties"]["sheetId"].as_i64().unwrap_or(0);
    let whole = json!({ "sheetId": id });
    delete_rules(sheet, id, reqs);
    // 先に広げてから消す（書き込み範囲が収まるように）
    let props = json!({ "sheetId": id, "title": spec.title, "hidden": spec.hidden, "gridProperties": grid });
    let fields = "title,hidden,gridProperties(rowCount,columnCount,frozenRowCount,frozenColumnCount)";
    // 固定する列の境目をまたぐ結合があると、固定できない
    reqs.push(json!({ "unmergeCells": { "range": whole } }));
    reqs.push(json!({ "updateSheetProperties": { "properties": props, "fields": fields } }));
    reqs.push(json!({ "setDataValidation": { "range": whole } }));
    reqs.push(json!({ "updateCells": { "range": whole, "fields": "*" } }));
    reset_sizes(id, None, reqs);
    id
}

/// アプリの作った条件付き書式か（アプリの色で塗るもの）。人が作ったものは残す
fn is_app_rule(rule: &Value) -> bool {
    let p = Paint::of(&json!({ "userEnteredFormat": rule["booleanRule"]["format"] }));
    p != Paint::default() && p.by_people() == Paint::default()
}

/// タブの保護と、アプリの作った条件付き書式を消す
pub(super) fn delete_rules(sheet: &Value, id: i64, reqs: &mut Vec<Value>) {
    for pr in sheet["protectedRanges"].as_array().into_iter().flatten() {
        if let Some(pid) = pr["protectedRangeId"].as_i64() {
            reqs.push(json!({ "deleteProtectedRange": { "protectedRangeId": pid } }));
        }
    }
    let rules = sheet["conditionalFormats"].as_array().into_iter().flatten().enumerate().collect::<Vec<_>>();
    for (i, _) in rules.into_iter().rev().filter(|(_, r)| is_app_rule(r)) {
        reqs.push(json!({ "deleteConditionalFormatRule": { "sheetId": id, "index": i } }));
    }
}

/// 行の高さ・列の幅（`cols` があれば左からその数だけ）・非表示を、もとに戻す
pub(super) fn reset_sizes(id: i64, cols: Option<usize>, reqs: &mut Vec<Value>) {
    let mut columns = json!({ "sheetId": id, "dimension": "COLUMNS" });
    if let Some(n) = cols {
        columns["startIndex"] = json!(0);
        columns["endIndex"] = json!(n);
    }
    for (range, px) in [(columns, 100), (json!({ "sheetId": id, "dimension": "ROWS" }), 21)] {
        reqs.push(json!({ "updateDimensionProperties": {
            "range": range, "properties": { "hiddenByUser": false, "pixelSize": px }, "fields": "hiddenByUser,pixelSize" } }));
    }
}
