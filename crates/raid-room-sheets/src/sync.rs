//! スプレッドシートとの同期（docs/sheet-sync.md）。
//!
//! スプレッドシートの正本タブ（`_meta`・`_plans`・`_members`…。非表示）が正しいデータ。
//! 人が直すのは表示用のタブ（軽減表・コメント・メンバー。担当は読むだけ）。
//! 同期は1回で: 正本を読む → 表示用のタブの人の編集を当てる → アプリの変更と3者で合わせる → 正本と表示を書く。

use std::collections::HashMap;

use raid_room_core::job::Role;
use raid_room_core::{Plan, Schedule, SkillBook, SkillLibrary, format_time};
use serde_json::{Value, json};

use crate::Error;
use crate::api::{Sheets, quote_sheet};
use crate::canon::{self, Canon, PlanSummary, RawTab};
use crate::layout::{
    COL_DAMAGE, COL_ID, COL_MITIGATION, COL_NAME, COL_PHASE, COL_SNAP, COL_TAG, COL_TIME, COL_TYPE, COL_TYPE_ICON, COMMENT_HEADERS,
    COMMENT_SNAP_HEADERS, Cell, EVERYONE, TYPE_MAGIC, TYPE_PHYSICAL, TYPES, FIXED_COLS, FIXED_KEYS, free_label, Grid, HEADER_ROWS, KEPT_ROW_LABEL, KEY_ROW, Kept, REACH_PARTY, REACH_SELF,
    REACH_TARGET, RowKind, SheetEdits, TAG_TANKBUSTER, TAGS, Table, VISIBLE_HEADER_ROWS, apply_comment_edits, apply_grid_edits, build_table,
    comment_row, damage_type_key, duty_rows, member_label, tag_text,
};
use crate::member_view::{M_ID, M_JOB, M_NAME, M_SNAP, MEMBER_HEADERS, apply_member_edits, job_choices, snapshot as member_snapshot};
use crate::merge::{Choice, Conflict, merge_schedule, merge3};
use crate::schedule_view::{
    ROOM, S_COUNT, S_DATE, S_END, S_ID, S_MEMO, S_SNAP, S_START, S_WEEKDAY, SCHEDULE_HEADERS, apply_schedule_edits, columns, reply_text, snapshot,
};

/// 表示用のタブに付ける印（Sheets の開発者用メタデータ）の鍵。値は「プランID|種類|作り方の版」
const VIEW_META_KEY: &str = "raid-room-view";
/// 表示の作り方の版（表示の形を変えたら上げる。正本の版とは別）。
/// 上げたら、1つ前の版の表からも人の編集を読めるようにしておく（docs/sheet-sync.md の 6）
/// - 1: 最初の版
const VIEW_VERSION: u32 = 1;
/// 同期中の印の有効な長さ（秒）
const LOCK_SECS: f64 = 30.0;
/// 手で行を足せるよう、空行を残しておく
const SPARE_ROWS: usize = 40;
/// メンバーのタブの空行（枠を足す用）
const MEMBER_SPARE_ROWS: usize = 8;
/// メンバー名の見出しに付ける、書き方の案内
const HOW_TO_FILL: &str = "スキルを使い始める行にチェックを入れてください。効果が続く行は自動で色が付きます。\n\n対象を選ぶスキル（インターベンションなど）は、チェックの代わりに対象のメンバーを選んでください。\n\nメンバーの名前・ジョブ・並び順は「メンバー」タブで直せます。\n\n攻撃と関係ない時刻に入れたいときは、表の下の空いている行の「時間」に 1:23 のように書いて、チェックを入れてください。\n\n細かい時刻（何秒前か）はアプリで直せます。チェックの行を変えなければ、アプリで決めた時刻のまま残ります。\n\n同期すると、行は時刻順に並べ直されます（足した行も、その時刻の場所に移ります）。同期の直後は、行番号ではなく攻撃の名前と時間で探してください。";
/// スキルのアイコン（FF Logs の画像配信）と、物理 / 魔法のアイコン
const ICON_BASE: &str = "https://assets.rpglogs.com/img/ff/abilities/";
const PHYSICAL_ICON: &str = "https://xivapi.com/i/060000/060011.png";
const MAGIC_ICON: &str = "https://xivapi.com/i/060000/060012.png";

// ─── 色と書式 ───

fn rgb(hex: u32) -> Value {
    json!({
        "red": ((hex >> 16) & 0xff) as f64 / 255.0,
        "green": ((hex >> 8) & 0xff) as f64 / 255.0,
        "blue": (hex & 0xff) as f64 / 255.0,
    })
}

fn role_color(role: Option<Role>) -> u32 {
    match role {
        Some(Role::Tank) => 0x3a6fd8,
        Some(Role::Healer) => 0x23995a,
        Some(_) => 0xcf4848,
        None => 0x777777,
    }
}

fn role_pastel(role: Option<Role>) -> u32 {
    match role {
        Some(Role::Tank) => 0xdde7fb,
        Some(Role::Healer) => 0xd8f1e3,
        Some(_) => 0xf8dddd,
        None => 0xeeeeee,
    }
}

const HEAD_BG: u32 = 0x2b3240;
const TB_BG: u32 = 0xfde8e8;
const RAIDWIDE_BG: u32 = 0xfff4d6;
const DIM_TEXT: u32 = 0x8a91a0;

#[derive(Default, Clone)]
struct Fmt {
    bg: Option<u32>,
    fg: Option<u32>,
    bold: bool,
    size: Option<u32>,
    center: bool,
    vertical_text: bool,
    wrap: bool,
    valign_bottom: bool,
}

fn cell(text: &str, f: &Fmt) -> Value {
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

fn formula(f: &str, fmt: Value) -> Value {
    json!({ "userEnteredValue": { "formulaValue": f }, "userEnteredFormat": fmt })
}

fn number(v: f64, fmt: Value) -> Value {
    json!({ "userEnteredValue": { "numberValue": v }, "userEnteredFormat": fmt })
}

fn boolean(v: bool) -> Value {
    json!({ "userEnteredValue": { "boolValue": v } })
}

/// 列番号（0始まり）を A1 形式の列名に
fn col_name(c: usize) -> String {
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
fn sheet_time(t: f32) -> f64 {
    t as f64 / 1440.0
}

/// 軽減率の式（その行の攻撃に、効果中の軽減を掛け合わせる。先頭の `=` は付けない）。
/// `tank`（メンバーID, 名前）があれば、そのタンク自身のスキルと、そのタンクを対象にした単体のスキルも数える（T強の行）。
/// アプリと同じく、同じスキルは何人が使っても1回分（リプライザル2つなど）
fn mitigation_formula(r: usize, first: &str, last: &str, tank: Option<(&str, &str)>) -> String {
    let d0 = HEADER_ROWS + 1;
    // 列ごとの「効いている」: 全体に効く列はチェック、本人だけの列は本人のチェック、対象を選ぶ列は対象の名前
    let hit = match tank {
        Some((id, name)) => format!(
            "((reach={REACH_PARTY})*(ck=TRUE)+(reach={REACH_SELF})*(INDEX(c,6)=\"{id}\")*(ck=TRUE)+(reach={REACH_TARGET})*(ck=\"{}\"))",
            name.replace('"', "\"\"")
        ),
        None => format!("((reach={REACH_PARTY})*(ck=TRUE))"),
    };
    // 列ごとの効いている軽減率（効いていなければ 0）と、列のスキル（列キーの「|」のあと）
    format!(
        "LET(v,BYCOL({first}$4:{last}{r},LAMBDA(c,LET(dur,INDEX(c,2),\
         rate,IF(${ty}{r}=\"{TYPE_MAGIC}\",INDEX(c,4),IF(${ty}{r}=\"{TYPE_PHYSICAL}\",INDEX(c,3),MIN(INDEX(c,3),INDEX(c,4))))/100,\
         reach,INDEX(c,5),ck,CHOOSEROWS(c,SEQUENCE(ROWS(c)-6,1,7)),\
         act,SUMPRODUCT({hit}*(${tc}${d0}:${tc}{r}>${tc}{r}-(dur+{delay})/1440))>0,\
         IF(act,rate,0)))),\
         k,BYCOL({first}$4:{last}$4,LAMBDA(c,REGEXEXTRACT(c,\"[^|]*$\"))),\
         IFERROR(1-PRODUCT(MAP(UNIQUE(TOCOL(FILTER(k,v>0))),LAMBDA(s,1-MAX(FILTER(v,k=s))))),0))",
        ty = col_name(COL_TYPE),
        tc = col_name(COL_TIME),
        delay = effect_delay(),
    )
}

/// 効果の終わりに足す秒数（シートの式用。`{:.2}` で書く）。
/// 効果が付くまでの遅れ（アプリと同じ）から、効果が切れるのと同時の攻撃を数えないための少しを引く
/// （アプリは「切れる時刻より前」だけを数える。シートの時刻は丸めの誤差があるので、ちょうどの攻撃が入ってしまう）
fn effect_delay() -> String {
    format!("{:.2}", raid_room_core::analysis::APPLY_DELAY - 0.05)
}

/// 読み取れなかった値のセル（値はそのまま、理由はメモ、目立つ色）
fn kept_cell(value: &str, reason: &str) -> Value {
    json!({ "userEnteredValue": { "stringValue": value }, "note": reason, "userEnteredFormat": { "backgroundColor": rgb(0xfde8c8) } })
}

fn grid_range(sheet: i64, r0: usize, r1: usize, c0: usize, c1: usize) -> Value {
    json!({ "sheetId": sheet, "startRowIndex": r0, "endRowIndex": r1, "startColumnIndex": c0, "endColumnIndex": c1 })
}

fn col_width(sheet: i64, c0: usize, c1: usize, px: u32) -> Value {
    json!({ "updateDimensionProperties": {
        "range": { "sheetId": sheet, "dimension": "COLUMNS", "startIndex": c0, "endIndex": c1 },
        "properties": { "pixelSize": px }, "fields": "pixelSize" } })
}

fn row_height(sheet: i64, r0: usize, r1: usize, px: u32) -> Value {
    json!({ "updateDimensionProperties": {
        "range": { "sheetId": sheet, "dimension": "ROWS", "startIndex": r0, "endIndex": r1 },
        "properties": { "pixelSize": px }, "fields": "pixelSize" } })
}

fn hide(sheet: i64, dim: &str, i0: usize, i1: usize) -> Value {
    json!({ "updateDimensionProperties": {
        "range": { "sheetId": sheet, "dimension": dim, "startIndex": i0, "endIndex": i1 },
        "properties": { "hiddenByUser": true }, "fields": "hiddenByUser" } })
}

/// 時刻の列は文字列のままにする（「1:23」が時刻として数値化されないように）
fn text_format(range: Value) -> Value {
    json!({ "repeatCell": { "range": range,
        "cell": { "userEnteredFormat": { "numberFormat": { "type": "TEXT" } } },
        "fields": "userEnteredFormat.numberFormat" } })
}

fn protect(range: Value, description: &str) -> Value {
    json!({ "addProtectedRange": { "protectedRange": {
        "range": range, "description": description, "warningOnly": true } } })
}

fn write_rows(sheet: i64, rows: Vec<Vec<Value>>) -> Value {
    json!({ "updateCells": {
        "start": { "sheetId": sheet, "rowIndex": 0, "columnIndex": 0 },
        "rows": rows.into_iter().map(|r| json!({ "values": r })).collect::<Vec<_>>(),
        "fields": "userEnteredValue,userEnteredFormat,note" } })
}

// ─── タブの準備 ───

struct TabSpec<'a> {
    title: &'a str,
    /// 並び位置（None なら動かさない）
    index: Option<usize>,
    rows: usize,
    cols: usize,
    frozen_rows: usize,
    frozen_cols: usize,
    hidden: bool,
}

/// タブを用意する（`existing` がなければ作り、あれば中身・書式・保護・入力規則を消して作り直す）。
/// シートIDは変えないので、タブへのリンクは切れない
fn prepare_tab(existing: Option<&Value>, spec: &TabSpec, next_id: &mut i64, reqs: &mut Vec<Value>) -> i64 {
    let grid = json!({
        "rowCount": spec.rows.max(1), "columnCount": spec.cols.max(1),
        "frozenRowCount": spec.frozen_rows, "frozenColumnCount": spec.frozen_cols,
    });
    let Some(sheet) = existing else {
        *next_id += 1;
        let id = *next_id;
        let mut props = json!({ "sheetId": id, "title": spec.title, "hidden": spec.hidden, "gridProperties": grid });
        if let Some(i) = spec.index {
            props["index"] = json!(i);
        }
        reqs.push(json!({ "addSheet": { "properties": props } }));
        return id;
    };
    let id = sheet["properties"]["sheetId"].as_i64().unwrap_or(0);
    let whole = json!({ "sheetId": id });
    for pr in sheet["protectedRanges"].as_array().into_iter().flatten() {
        if let Some(pid) = pr["protectedRangeId"].as_i64() {
            reqs.push(json!({ "deleteProtectedRange": { "protectedRangeId": pid } }));
        }
    }
    for _ in sheet["conditionalFormats"].as_array().into_iter().flatten() {
        reqs.push(json!({ "deleteConditionalFormatRule": { "sheetId": id, "index": 0 } }));
    }
    // 先に広げてから消す（書き込み範囲が収まるように）
    let mut props = json!({ "sheetId": id, "title": spec.title, "hidden": spec.hidden, "gridProperties": grid });
    let mut fields = "title,hidden,gridProperties(rowCount,columnCount,frozenRowCount,frozenColumnCount)".to_string();
    if let Some(i) = spec.index {
        props["index"] = json!(i);
        fields.push_str(",index");
    }
    reqs.push(json!({ "updateSheetProperties": { "properties": props, "fields": fields } }));
    reqs.push(json!({ "unmergeCells": { "range": whole } }));
    reqs.push(json!({ "setDataValidation": { "range": whole } }));
    reqs.push(json!({ "updateCells": { "range": whole, "fields": "*" } }));
    reqs.push(json!({ "updateDimensionProperties": {
        "range": { "sheetId": id, "dimension": "COLUMNS" },
        "properties": { "hiddenByUser": false, "pixelSize": 100 }, "fields": "hiddenByUser,pixelSize" } }));
    reqs.push(json!({ "updateDimensionProperties": {
        "range": { "sheetId": id, "dimension": "ROWS" },
        "properties": { "hiddenByUser": false, "pixelSize": 21 }, "fields": "hiddenByUser,pixelSize" } }));
    id
}

// ─── 書き出し ───

fn main_tab_requests(plan: &Plan, sheet: i64, t: &Table, kept: &[Kept], reqs: &mut Vec<Value>) {
    let n_cols = FIXED_COLS + t.columns.len();
    let n_rows = HEADER_ROWS + t.rows.len();
    let kept_rows: Vec<&Kept> = kept.iter().filter(|k| matches!(k, Kept::Row { .. })).collect();
    let end = n_rows + kept_rows.len() + SPARE_ROWS;
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(0xffffff), bold: true, center: true, ..Default::default() };
    let plain = Fmt::default();
    let mut fixed_heads = [""; FIXED_COLS];
    fixed_heads[COL_PHASE] = "フェーズ";
    fixed_heads[COL_TIME] = "時間";
    fixed_heads[COL_NAME] = "ボスの攻撃";
    fixed_heads[COL_TYPE_ICON] = "種類";
    fixed_heads[COL_TAG] = "区分";
    fixed_heads[COL_DAMAGE] = "ダメージ";
    fixed_heads[COL_MITIGATION] = "軽減";
    // 見出し: 1行目 メンバー名 / 2行目 アイコン / 3行目 スキル名 / 4〜9行目（非表示）列キーと式が使う値
    // 固定列の見出しは3行を結合するので、文字は結合の左上（1行目）に書く
    let mut hdr: Vec<Vec<Value>> = vec![
        fixed_heads.iter().map(|h| cell(h, &head)).collect(),
        (0..FIXED_COLS).map(|_| cell("", &head)).collect(),
        (0..FIXED_COLS).map(|_| cell("", &head)).collect(),
    ];
    hdr[0][COL_PHASE]["note"] = json!("フェーズの名前は直せます。途中の行に名前を書くと、その行から新しいフェーズになり、消すと前のフェーズに含まれます。\n始まりを動かすときは、名前を消して、始めたい行に同じ名前を書いてください。");
    hdr[0][COL_TIME]["note"] = json!("攻撃の時間を直すと、その行にチェックしたスキルも一緒に動きます。\n攻撃と関係ない時刻に入れたいときは、空いている行のこの列に時刻（例: 1:23）を書き、スキルの列にチェックを入れてください。");
    hdr[0][COL_NAME]["note"] = json!("攻撃の名前は直せます。名前を消すと、次の同期で攻撃が消えます。\n空いている行に時間と名前を書くと、攻撃が増えます（種類・区分も選べます）。");
    hdr[0][COL_TYPE_ICON]["note"] = json!("物理 / 魔法。右のプルダウンで選び直せます。");
    hdr[0][COL_TAG]["note"] = json!("全体攻撃か、タンクへの強攻撃（T強）か。選び直せます。");
    hdr[0][COL_MITIGATION]["note"] = json!("その行の攻撃に効いている軽減（全体に効くもの）。T強の行は、タンク自身のスキルと、タンクを対象にしたスキル（インターベンションなど）も含めて、よく軽減できているほうのタンクの値。\nチェックを入れ替えると計算し直します。バリアは含みません。");
    hdr[0][COL_DAMAGE]["note"] = json!("ログで一番大きかったダメージ（軽減前ではありません）");
    let mut hidden: Vec<Vec<Value>> = (0..HEADER_ROWS - VISIBLE_HEADER_ROWS).map(|_| (0..FIXED_COLS).map(|_| cell("", &plain)).collect()).collect();
    // 固定列の印（人が列を消したり動かしたりしたら、読むときに分かる）
    for (i, k) in FIXED_KEYS.iter().enumerate() {
        hidden[0][i] = cell(k, &plain);
    }
    let mut prev_member = "";
    for c in &t.columns {
        let first = c.member_id != prev_member;
        prev_member = &c.member_id;
        let mut head_cell = cell(if first { c.member_label.as_str() } else { "" }, &Fmt { bg: Some(role_color(c.role)), fg: Some(0xffffff), bold: true, center: true, ..Default::default() });
        if first {
            head_cell["note"] = json!(HOW_TO_FILL);
        }
        hdr[0].push(head_cell);
        hdr[1].push(match &c.icon {
            Some(f) => formula(&format!("=IMAGE(\"{ICON_BASE}{f}\")"), json!({ "horizontalAlignment": "CENTER", "backgroundColor": rgb(role_pastel(c.role)) })),
            None => cell("", &Fmt { bg: Some(role_pastel(c.role)), ..Default::default() }),
        });
        hdr[2].push(cell(&c.skill_name, &Fmt { bg: Some(role_pastel(c.role)), size: Some(9), vertical_text: true, center: true, valign_bottom: true, ..Default::default() }));
        hidden[0].push(cell(&c.key, &plain));
        hidden[1].push(number(c.duration as f64, json!({})));
        hidden[2].push(number(c.physical as f64, json!({})));
        hidden[3].push(number(c.magic as f64, json!({})));
        hidden[4].push(number(c.reach as f64, json!({})));
        hidden[5].push(cell(&c.member_id, &plain));
    }
    let mut rows = hdr;
    rows.extend(hidden);

    let (first, last) = (col_name(FIXED_COLS), col_name(n_cols - 1));
    let tanks: Vec<(&str, &str)> = plan.members.iter().filter(|m| m.is_tank()).map(|m| (m.id.as_str(), m.name.as_str())).collect();
    let center = json!({ "horizontalAlignment": "CENTER", "verticalAlignment": "MIDDLE" });
    let mut phase_starts = Vec::new();
    let mut strong_rows = Vec::new();
    for (ri, row) in t.rows.iter().enumerate() {
        let r = HEADER_ROWS + ri + 1; // 1始まりの行番号
        let event = match &row.kind {
            RowKind::Event(id) => plan.event(id),
            RowKind::Free => None,
        };
        let phase = &t.phases[ri];
        if !phase.id.is_empty() && ri > 0 {
            phase_starts.push(HEADER_ROWS + ri);
        }
        let strong = event.is_some_and(|e| e.raidwide || e.tankbuster);
        if strong {
            strong_rows.push(HEADER_ROWS + ri);
        }
        let bg = match event {
            Some(e) if e.tankbuster && !e.raidwide => Some(TB_BG),
            Some(e) if e.raidwide => Some(RAIDWIDE_BG),
            _ => None,
        };
        let base = Fmt { bg, ..Default::default() };
        let mut out: Vec<Value> = (0..FIXED_COLS).map(|_| cell("", &base)).collect();
        out[COL_ID] = cell(&row.id, &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
        out[COL_SNAP] = cell(&t.snapshots[ri], &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
        out[COL_PHASE] = cell(&phase.name, &Fmt { bold: true, ..base.clone() });
        let mut tfmt = json!({ "horizontalAlignment": "CENTER", "verticalAlignment": "MIDDLE", "numberFormat": { "type": "TIME", "pattern": "[h]:mm" }, "textFormat": { "foregroundColor": rgb(DIM_TEXT) } });
        if let Some(b) = bg {
            tfmt["backgroundColor"] = rgb(b);
        }
        out[COL_TIME] = number(sheet_time(row.time), tfmt);
        match event {
            Some(e) => {
                out[COL_NAME] = cell(&e.name, &Fmt { bold: strong, fg: if strong { None } else { Some(DIM_TEXT) }, ..base.clone() });
                out[COL_TAG] = cell(tag_text(e.raidwide, e.tankbuster), &Fmt { center: true, size: Some(9), ..base.clone() });
                let note: Vec<String> = [Some(e.memo.clone()).filter(|m| !m.is_empty()), e.log_summary()].into_iter().flatten().collect();
                if !note.is_empty() {
                    out[COL_NAME]["note"] = json!(note.join("\n"));
                }
                let ty = damage_type_key(e.damage_type);
                let mut icon_fmt = center.clone();
                if let Some(b) = bg {
                    icon_fmt["backgroundColor"] = rgb(b);
                }
                out[COL_TYPE] = cell(ty, &Fmt { center: true, size: Some(9), fg: Some(DIM_TEXT), ..base.clone() });
                {
                    // 種類を選び直すと、アイコンも軽減率もその場で変わる
                    let tycol = col_name(COL_TYPE);
                    out[COL_TYPE_ICON] = formula(
                        &format!("=SWITCH(${tycol}{r},\"{TYPE_PHYSICAL}\",IMAGE(\"{PHYSICAL_ICON}\"),\"{TYPE_MAGIC}\",IMAGE(\"{MAGIC_ICON}\"),\"\")"),
                        icon_fmt.clone(),
                    );
                    // 区分を選び直しても計算し直せるよう、T強だけの行かどうかは区分の欄で分ける
                    let party = mitigation_formula(r, &first, &last, None);
                    let f = if tanks.is_empty() {
                        format!("={party}")
                    } else {
                        let each: Vec<String> = tanks.iter().map(|tk| mitigation_formula(r, &first, &last, Some(*tk))).collect();
                        format!("=IF(${}{r}=\"{TAG_TANKBUSTER}\",MAX({}),{party})", col_name(COL_TAG), each.join(","))
                    };
                    let mut mfmt = json!({ "horizontalAlignment": "CENTER", "verticalAlignment": "MIDDLE", "numberFormat": { "type": "PERCENT", "pattern": "0%" } });
                    if !strong {
                        mfmt["textFormat"] = json!({ "foregroundColor": rgb(DIM_TEXT) });
                    }
                    out[COL_MITIGATION] = formula(&f, mfmt);
                }
                if let Some(d) = e.max_damage {
                    let mut dfmt = json!({ "numberFormat": { "type": "NUMBER", "pattern": "#,##0" }, "verticalAlignment": "MIDDLE" });
                    if let Some(b) = bg {
                        dfmt["backgroundColor"] = rgb(b);
                    }
                    out[COL_DAMAGE] = number(d as f64, dfmt);
                }
            }
            None => out[COL_NAME] = cell(free_label(row.time), &Fmt { fg: Some(DIM_TEXT), ..Default::default() }),
        }
        out.extend(t.cells[ri].iter().zip(&t.columns).map(|(v, c)| match v {
            Cell::Checked => boolean(true),
            Cell::Target(name) => json!({ "userEnteredValue": { "stringValue": name } }),
            Cell::Empty if c.targeted() => json!({}),
            Cell::Empty => boolean(false),
        }));
        // 読み取れなかった値は、消さずに書き戻す（理由はセルのメモに）
        for k in kept {
            if let Kept::Cell { row_id, key, value, reason } = k
                && *row_id == row.id
                && let Some(ci) = FIXED_KEYS.iter().position(|f| f == key).or_else(|| t.columns.iter().position(|c| &c.key == key).map(|i| FIXED_COLS + i))
            {
                out[ci] = kept_cell(value, reason);
            }
        }
        rows.push(out);
    }
    // 読み取れなかった行の写しを、表の下に足す
    for k in &kept_rows {
        let Kept::Row { time_text, name, phase, cells, reason } = k else { continue };
        let mut out: Vec<Value> = (0..n_cols).map(|_| json!({})).collect();
        // 印はフェーズの欄に（ボスの攻撃の欄に書くと、時間を直したときに、その名前の攻撃として足されてしまう）
        out[COL_PHASE] = json!({ "userEnteredValue": { "stringValue": if phase.is_empty() { KEPT_ROW_LABEL } else { phase } }, "note": reason,
            "userEnteredFormat": { "backgroundColor": rgb(0xfde8c8), "wrapStrategy": "CLIP" } });
        out[COL_TIME] = json!({ "userEnteredValue": { "stringValue": time_text } });
        out[COL_NAME] = json!({ "userEnteredValue": { "stringValue": name } });
        for (key, value) in cells {
            if let Some(ci) = t.columns.iter().position(|c| &c.key == key) {
                let member_name = t.columns[ci].targeted() && plan.members.iter().any(|m| &m.name == value);
                out[FIXED_COLS + ci] = if value == "TRUE" {
                    boolean(true)
                } else if member_name {
                    json!({ "userEnteredValue": { "stringValue": value } })
                } else {
                    kept_cell(value, reason)
                };
            }
        }
        rows.push(out);
    }
    reqs.push(write_rows(sheet, rows));

    // 見出しの結合（固定列は縦に3行、メンバー名は横に）
    // 種類はアイコンとプルダウンの2列で1つの見出し
    for c in (1..FIXED_COLS).filter(|c| *c != COL_TYPE) {
        let c1 = if c == COL_TYPE_ICON { COL_TYPE + 1 } else { c + 1 };
        reqs.push(json!({ "mergeCells": { "range": grid_range(sheet, 0, VISIBLE_HEADER_ROWS, c, c1), "mergeType": "MERGE_ALL" } }));
    }
    let time_col = col_name(COL_TIME);
    let d0 = HEADER_ROWS + 1;
    let mut start = 0;
    for i in 1..=t.columns.len() {
        if i == t.columns.len() || t.columns[i].member_id != t.columns[start].member_id {
            let (c0, c1) = (FIXED_COLS + start, FIXED_COLS + i);
            if i - start > 1 {
                reqs.push(json!({ "mergeCells": { "range": grid_range(sheet, 0, 1, c0, c1), "mergeType": "MERGE_ALL" } }));
            }
            // メンバーの区切り線
            reqs.push(json!({ "updateBorders": {
                "range": grid_range(sheet, 0, end, c0, c1),
                "left": { "style": "SOLID_MEDIUM", "color": rgb(0x9aa3b2) } } }));
            // チェックした行は濃く、効果が続く行は薄く塗る（条件付き書式。式は範囲の左上のセルを基準に書く）
            let role = t.columns[start].role;
            let tl = format!("{}{d0}", col_name(c0));
            let colref = col_name(c0);
            reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
                "ranges": [grid_range(sheet, HEADER_ROWS, end, c0, c1)],
                "booleanRule": {
                    "condition": { "type": "CUSTOM_FORMULA", "values": [{ "userEnteredValue": format!("=AND({tl}<>\"\",{tl}<>FALSE)") }] },
                    "format": { "backgroundColor": rgb(role_color(role)) } } } } }));
            reqs.push(json!({ "addConditionalFormatRule": { "index": 1, "rule": {
                "ranges": [grid_range(sheet, HEADER_ROWS, end, c0, c1)],
                "booleanRule": {
                    "condition": { "type": "CUSTOM_FORMULA", "values": [{ "userEnteredValue": format!(
                        "=AND(${time_col}{d0}<>\"\",SUMPRODUCT(({colref}${d0}:{tl}<>\"\")*({colref}${d0}:{tl}<>FALSE)*(${time_col}${d0}:${time_col}{d0}>${time_col}{d0}-({colref}$5+{delay})/1440))>0)", delay = effect_delay()) }] },
                    "format": { "backgroundColor": rgb(role_pastel(role)) } } } } }));
            start = i;
        }
    }
    // 軽減が足りない攻撃（全体・T強）を赤く
    if !strong_rows.is_empty() {
        reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
            "ranges": strong_rows.iter().map(|r| grid_range(sheet, *r, r + 1, COL_MITIGATION, COL_MITIGATION + 1)).collect::<Vec<_>>(),
            "booleanRule": {
                "condition": { "type": "NUMBER_LESS", "values": [{ "userEnteredValue": raid_room_core::LOW_COVERAGE.to_string() }] },
                "format": { "backgroundColor": rgb(0xf8d0d0), "textFormat": { "bold": true, "foregroundColor": rgb(0xb03030) } } } } } }));
    }
    // フェーズの区切り線
    for r in phase_starts {
        reqs.push(json!({ "updateBorders": {
            "range": grid_range(sheet, r, r + 1, 1, n_cols),
            "top": { "style": "SOLID_MEDIUM", "color": rgb(0x5b6b8c) } } }));
    }
    // 手で足す行の時刻も、同じ表示にする
    reqs.push(json!({ "repeatCell": { "range": grid_range(sheet, n_rows, end, COL_TIME, COL_TIME + 1),
        "cell": { "userEnteredFormat": { "numberFormat": { "type": "TIME", "pattern": "[h]:mm" }, "horizontalAlignment": "CENTER" } },
        "fields": "userEnteredFormat(numberFormat,horizontalAlignment)" } }));
    // チェックボックス（手で足す行にも）。対象を選ぶ列はメンバーのプルダウン
    let names: Vec<Value> = plan.members.iter().map(|m| json!({ "userEnteredValue": m.name })).collect();
    let mut c0 = 0;
    for i in 1..=t.columns.len() {
        if i == t.columns.len() || t.columns[i].targeted() != t.columns[c0].targeted() {
            let rule = if t.columns[c0].targeted() {
                json!({ "condition": { "type": "ONE_OF_LIST", "values": names }, "strict": true, "showCustomUi": true })
            } else {
                json!({ "condition": { "type": "BOOLEAN" } })
            };
            reqs.push(json!({ "setDataValidation": { "range": grid_range(sheet, HEADER_ROWS, end, FIXED_COLS + c0, FIXED_COLS + i), "rule": rule } }));
            c0 = i;
        }
    }
    // 種類・区分のプルダウン（手で足す行にも）
    for (col, values) in [(COL_TYPE, &TYPES), (COL_TAG, &TAGS)] {
        reqs.push(json!({ "setDataValidation": {
            "range": grid_range(sheet, HEADER_ROWS, end, col, col + 1),
            "rule": { "condition": { "type": "ONE_OF_LIST", "values": values.iter().map(|t| json!({ "userEnteredValue": t })).collect::<Vec<_>>() },
                      "strict": true, "showCustomUi": true } } }));
    }
    // 列幅・行の高さ・非表示
    reqs.push(col_width(sheet, COL_PHASE, COL_PHASE + 1, 60));
    reqs.push(col_width(sheet, COL_TIME, COL_TIME + 1, 48));
    reqs.push(col_width(sheet, COL_NAME, COL_NAME + 1, 200));
    reqs.push(col_width(sheet, COL_TYPE_ICON, COL_TYPE_ICON + 1, 34));
    reqs.push(col_width(sheet, COL_TYPE, COL_TYPE + 1, 48));
    reqs.push(col_width(sheet, COL_TAG, COL_TAG + 1, 56));
    reqs.push(col_width(sheet, COL_DAMAGE, COL_DAMAGE + 1, 72));
    reqs.push(col_width(sheet, COL_MITIGATION, COL_MITIGATION + 1, 52));
    reqs.push(col_width(sheet, FIXED_COLS, n_cols, 28));
    reqs.push(row_height(sheet, 1, 2, 28));
    reqs.push(row_height(sheet, 2, 3, 150));
    reqs.push(hide(sheet, "COLUMNS", COL_ID, COL_SNAP + 1));
    reqs.push(hide(sheet, "ROWS", KEY_ROW, HEADER_ROWS));
    // アプリが管理する部分は、編集時に警告を出す
    reqs.push(protect(grid_range(sheet, 0, end, COL_ID, COL_SNAP + 1), "行のID と書き出したときの値（アプリが管理します）"));
    reqs.push(protect(grid_range(sheet, 0, HEADER_ROWS, 0, n_cols), "見出し（アプリが管理します）"));
    // フェーズ、攻撃の名前・時間・種類・区分は直せる。ダメージ・軽減率はアプリが管理する
    reqs.push(protect(grid_range(sheet, HEADER_ROWS, n_rows, COL_TYPE_ICON, COL_TYPE_ICON + 1), "物理 / 魔法のアイコン（右の欄で選び直せます）"));
    reqs.push(protect(grid_range(sheet, HEADER_ROWS, n_rows, COL_DAMAGE, FIXED_COLS), "ダメージと軽減率（アプリが管理します）"));
}

fn comment_tab_requests(plan: &Plan, book: &SkillBook, sheet: i64, reqs: &mut Vec<Value>) {
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(0xffffff), bold: true, ..Default::default() };
    let mut rows = vec![COMMENT_HEADERS.iter().chain(COMMENT_SNAP_HEADERS.iter()).map(|h| cell(h, &head)).collect::<Vec<_>>()];
    rows[0][2]["note"] = json!("メンバー名か「全体」。新しい行を足すときは、時刻・メンバー・内容を書いてください。");
    rows[0][4]["note"] = json!("新しいコメントは、空いている行に時刻・メンバー・内容を書きます（ID は空のまま）。\nメンバーを書くとその人へのメモ、「全体」なら近い時刻のボスの攻撃へのコメントになります。\n行を消すとコメントも削除されます。");
    // 時刻の順に並べ、返信は返信先のすぐ後ろに置く
    let mut roots: Vec<_> = plan.comments.iter().filter(|c| c.reply_to.is_none()).collect();
    let sort_time = |c: &&raid_room_core::Comment| crate::layout::parse_time(&comment_row(plan, book, c)[1]).unwrap_or(-1.0);
    roots.sort_by(|a, b| sort_time(a).total_cmp(&sort_time(b)));
    let comments: Vec<_> = roots
        .iter()
        .flat_map(|r| std::iter::once(*r).chain(plan.comments.iter().filter(|c| c.reply_to.as_deref() == Some(r.id.as_str()))))
        .collect();
    for c in &comments {
        let r = comment_row(plan, book, c);
        let row: Vec<Value> = vec![
            cell(&r[0], &Fmt { fg: Some(DIM_TEXT), ..Default::default() }),
            cell(&r[1], &Fmt { center: true, ..Default::default() }),
            cell(&r[2], &Fmt::default()),
            cell(&r[3], &Fmt { fg: Some(DIM_TEXT), ..Default::default() }),
            cell(&r[4], &Fmt { wrap: true, ..Default::default() }),
            cell(&r[5], &Fmt::default()),
            cell(&r[6], &Fmt { fg: Some(DIM_TEXT), ..Default::default() }),
            // 書き出したときの値（非表示。読むときに比べる）
            cell(&r[1], &Fmt::default()),
            cell(&r[2], &Fmt::default()),
            cell(&r[4], &Fmt::default()),
            cell(&r[5], &Fmt::default()),
        ];
        rows.push(row);
    }
    let n = rows.len();
    reqs.push(write_rows(sheet, rows));
    reqs.push(text_format(grid_range(sheet, 1, n + SPARE_ROWS, 1, 2)));
    reqs.push(col_width(sheet, 1, 2, 60));
    reqs.push(col_width(sheet, 2, 3, 80));
    reqs.push(col_width(sheet, 3, 4, 170));
    reqs.push(col_width(sheet, 4, 5, 380));
    reqs.push(col_width(sheet, 5, 6, 90));
    reqs.push(hide(sheet, "COLUMNS", 0, 1));
    reqs.push(hide(sheet, "COLUMNS", 6, 11));
    let mut names = vec![json!({ "userEnteredValue": EVERYONE })];
    names.extend(plan.members.iter().map(|m| json!({ "userEnteredValue": m.name })));
    reqs.push(json!({ "setDataValidation": { "range": grid_range(sheet, 1, n + SPARE_ROWS, 2, 3),
        "rule": { "condition": { "type": "ONE_OF_LIST", "values": names }, "strict": false, "showCustomUi": true } } }));
    reqs.push(protect(grid_range(sheet, 0, n + SPARE_ROWS, 0, 1), "コメントのID（アプリが管理します）"));
    reqs.push(protect(grid_range(sheet, 0, n + SPARE_ROWS, 3, 4), "対象（アプリが表示します）"));
    reqs.push(protect(grid_range(sheet, 0, n + SPARE_ROWS, 6, 11), "返信先のID と書き出したときの値（アプリが管理します）"));
}

/// メンバーのタブ: 1行 = 1つの枠（名前とジョブ）
fn member_tab_requests(plan: &Plan, sheet: i64, kept: &[Kept], reqs: &mut Vec<Value>) {
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(0xffffff), bold: true, center: true, ..Default::default() };
    let mut header: Vec<Value> = MEMBER_HEADERS.iter().map(|h| cell(h, &head)).collect();
    header[M_NAME]["note"] = json!("名前は直せます。空いている行に名前を書くと枠が増え、名前を消すと枠が消えます（その枠のスキルとメモも消えます）。\n行の順が、軽減表の並び順になります。");
    header[M_JOB]["note"] = json!("ジョブを選び直すと、新しいジョブで使えないスキルは、次の同期で軽減表から外れます。\n決まっていない枠は「タンク（未定）」や「空き」を選んでください。");
    let dim = Fmt { fg: Some(DIM_TEXT), ..Default::default() };
    let mut rows = vec![header];
    for (i, m) in plan.members.iter().enumerate() {
        let mut out = vec![json!({}); MEMBER_HEADERS.len()];
        out[M_ID] = cell(&m.id, &dim);
        out[M_SNAP] = cell(&member_snapshot(i, m), &dim);
        out[M_NAME] = cell(&m.name, &Fmt { bg: Some(role_color(m.role())), fg: Some(0xffffff), bold: true, center: true, ..Default::default() });
        out[M_JOB] = cell(&m.job_label(), &Fmt { bg: Some(role_pastel(m.role())), center: true, ..Default::default() });
        for k in kept {
            if let Kept::Cell { row_id, key, value, reason } = k
                && *row_id == m.id
                && let Some(c) = MEMBER_HEADERS.iter().position(|h| h == key)
            {
                out[c] = kept_cell(value, reason);
            }
        }
        rows.push(out);
    }
    let end = rows.len() + MEMBER_SPARE_ROWS;
    reqs.push(write_rows(sheet, rows));
    reqs.push(text_format(grid_range(sheet, 1, end, M_NAME, M_JOB + 1)));
    let jobs: Vec<Value> = job_choices().iter().map(|j| json!({ "userEnteredValue": j })).collect();
    reqs.push(json!({ "setDataValidation": { "range": grid_range(sheet, 1, end, M_JOB, M_JOB + 1),
        "rule": { "condition": { "type": "ONE_OF_LIST", "values": jobs }, "strict": true, "showCustomUi": true } } }));
    reqs.push(col_width(sheet, M_NAME, M_NAME + 1, 160));
    reqs.push(col_width(sheet, M_JOB, M_JOB + 1, 160));
    reqs.push(hide(sheet, "COLUMNS", M_ID, M_SNAP + 1));
    reqs.push(protect(grid_range(sheet, 0, end, M_ID, M_SNAP + 1), "枠の ID と書き出したときの値（アプリが管理します）"));
}

/// 担当タブ: メンバーごとに「時刻・スキル・攻撃」の3列を横に並べる（読むだけ。読み込みでは使わない）
fn duty_tab_requests(plan: &Plan, book: &SkillBook, sheet: i64, reqs: &mut Vec<Value>) -> usize {
    let duties = duty_rows(plan, book);
    let n_rows = duties.iter().map(|(_, r)| r.len()).max().unwrap_or(0);
    let mut grid: Vec<Vec<Value>> = vec![Vec::new(), Vec::new()];
    for _ in 0..n_rows {
        grid.push(Vec::new());
    }
    let sub = Fmt { fg: Some(DIM_TEXT), size: Some(9), ..Default::default() };
    for (mid, rows) in &duties {
        let role = plan.member(mid).and_then(|m| m.role());
        let head = Fmt { bg: Some(role_color(role)), fg: Some(0xffffff), bold: true, center: true, ..Default::default() };
        grid[0].push(cell(&member_label(plan, mid), &head));
        grid[0].push(cell("", &head));
        grid[0].push(cell("", &head));
        grid[1].push(cell("時刻", &sub));
        grid[1].push(cell("スキル", &sub));
        grid[1].push(cell("攻撃", &sub));
        for i in 0..n_rows {
            let r = rows.get(i);
            grid[2 + i].push(cell(&r.map(|r| format_time(r.time)).unwrap_or_default(), &Fmt { center: true, ..Default::default() }));
            grid[2 + i].push(cell(r.map(|r| r.skill.as_str()).unwrap_or(""), &Fmt { bold: true, ..Default::default() }));
            grid[2 + i].push(cell(r.map(|r| r.attack.as_str()).unwrap_or(""), &Fmt { fg: Some(DIM_TEXT), ..Default::default() }));
        }
    }
    reqs.push(write_rows(sheet, grid));
    for (i, _) in duties.iter().enumerate() {
        let c = i * 3;
        reqs.push(json!({ "mergeCells": { "range": grid_range(sheet, 0, 1, c, c + 3), "mergeType": "MERGE_ALL" } }));
        reqs.push(col_width(sheet, c, c + 1, 52));
        // 最長のスキル名（「エウクラシア・プログノシスII」など）が切れない幅
        reqs.push(col_width(sheet, c + 1, c + 2, 200));
        reqs.push(col_width(sheet, c + 2, c + 3, 170));
        reqs.push(json!({ "updateBorders": {
            "range": grid_range(sheet, 0, n_rows + 2, c, c + 3),
            "left": { "style": "SOLID_MEDIUM", "color": rgb(0x9aa3b2) } } }));
    }
    reqs.push(text_format(grid_range(sheet, 2, n_rows + 2, 0, duties.len() * 3)));
    reqs.push(protect(json!({ "sheetId": sheet }), "アプリが作る一覧です（編集は「軽減表」タブで）"));
    n_rows
}

// ─── 正本タブ ───

/// 正本タブを書く（中身を作り直す。非表示・保護つき）。値はすべて書式なしテキスト
fn canon_tab_requests(existing: Option<&Value>, title: &str, tab: &RawTab, next_id: &mut i64, reqs: &mut Vec<Value>) {
    let grid = tab.to_grid();
    let cols = grid.iter().map(Vec::len).max().unwrap_or(1);
    let id = prepare_tab(existing, &TabSpec { title, index: None, rows: grid.len() + 1, cols, frozen_rows: 1, frozen_cols: 0, hidden: true }, next_id, reqs);
    reqs.push(text_format(grid_range(id, 0, grid.len() + 1, 0, cols)));
    let plain = Fmt::default();
    let rows: Vec<Vec<Value>> = grid.iter().map(|r| r.iter().map(|v| cell(v, &plain)).collect()).collect();
    reqs.push(write_rows(id, rows));
    reqs.push(protect(json!({ "sheetId": id }), "アプリのデータ（編集しないでください。直すのは表示用のタブで）"));
}

// ─── 同期 ───

/// 表示用のタブの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewKind {
    Mitigation,
    Comments,
    Duties,
    Members,
    /// 部屋に1つ（プランごとでない）。`ALL` には入れない
    Schedule,
}

impl ViewKind {
    const ALL: [ViewKind; 4] = [ViewKind::Mitigation, ViewKind::Comments, ViewKind::Duties, ViewKind::Members];
    fn key(self) -> &'static str {
        match self {
            ViewKind::Mitigation => "mitigation",
            ViewKind::Comments => "comments",
            ViewKind::Duties => "duties",
            ViewKind::Members => "members",
            ViewKind::Schedule => "schedule",
        }
    }
    fn label(self) -> &'static str {
        match self {
            ViewKind::Mitigation => "軽減表",
            ViewKind::Comments => "コメント",
            ViewKind::Duties => "担当",
            ViewKind::Members => "メンバー",
            ViewKind::Schedule => "日程",
        }
    }
}

/// どのプランと同期するか
#[derive(Debug, Clone, PartialEq)]
pub enum PlanChoice {
    /// シートのこのプラン
    Existing(String),
    /// 新しいプランとして足す（ID はこれ）
    New(String),
    /// まだ決まっていない。シートにプランがなければ新しく足し（ID はこれ）、あれば選んでもらう
    Unknown(String),
}

pub struct SyncRequest<'a> {
    /// アプリの今のプラン
    pub local: &'a Plan,
    /// 前回の同期の控え（このプランをこの PC で同期したことがなければ None）
    pub base: Option<&'a Plan>,
    pub plan: PlanChoice,
    /// ぶつかりの選んだ結果（`Conflict::key` → どちら）
    pub choices: &'a HashMap<String, Choice>,
    /// 同期する人・PC の名前（同期中の印に書く）
    pub client: &'a str,
    /// 今の時刻（UNIX 秒）。同期中の印の期限に使う
    pub now: f64,
    /// アプリの今の、部屋の日程（docs/schedule.md）
    pub schedule: &'a Schedule,
    /// 前回の同期の、部屋の日程の控え（この部屋をこの PC で同期したことがなければ None）
    pub schedule_base: Option<&'a Schedule>,
}

#[derive(Debug)]
pub enum SyncOutcome {
    Done(Box<SyncReport>),
    /// 両方で同じところを違う内容に直している。選んでもらってから、もう一度同期する（シートには何も書いていない）
    Conflicts(Vec<Conflict>),
    /// シートにプランがあり、どれと同期するか決まっていない
    ChoosePlan(Vec<PlanSummary>),
    /// ほかの人が同期している（その人の名前）。少し待ってもう一度
    Busy(String),
}

#[derive(Debug)]
pub struct SyncReport {
    pub plan_id: String,
    /// 同期した結果（シートと同じ内容）。次の同期の控えにもする
    pub plan: Plan,
    /// シートでの人の編集を当てた数と、読み取れなかったもの
    pub sheet_edits: SheetEdits,
    /// 知らせること（読めなかったタブを残した、消されたが直していたので残した、など）
    pub notes: Vec<String>,
    /// 同期した部屋の日程（シートと同じ内容）。次の同期の控えにもする
    pub schedule: Schedule,
    /// スプレッドシートの名前（部屋の名前）
    pub sheet_title: String,
}

/// シートの今の状態（読んだもの）
struct Fetched {
    /// スプレッドシートの情報（タブ・印・書式）
    info: Value,
    canon: Canon,
    /// 表示用のタブ（sheetId → グリッド）
    views: HashMap<i64, Grid>,
}

fn sheets_of(info: &Value) -> impl Iterator<Item = &Value> {
    info["sheets"].as_array().into_iter().flatten()
}

fn sheet_title(s: &Value) -> &str {
    s["properties"]["title"].as_str().unwrap_or_default()
}

fn sheet_id_of(s: &Value) -> i64 {
    s["properties"]["sheetId"].as_i64().unwrap_or(0)
}

/// 表示用のタブの印（プランID, 種類, 版）とメタデータの ID
fn view_mark(s: &Value) -> Option<(String, String, u32, i64)> {
    s["developerMetadata"].as_array().into_iter().flatten().find_map(|m| {
        if m["metadataKey"].as_str() != Some(VIEW_META_KEY) {
            return None;
        }
        let v = m["metadataValue"].as_str()?;
        let mut it = v.split('|');
        let (plan, kind, ver) = (it.next()?.to_string(), it.next()?.to_string(), it.next()?.parse().ok()?);
        Some((plan, kind, ver, m["metadataId"].as_i64()?))
    })
}

/// プランの、その種類の表示用のタブ
fn find_view<'a>(info: &'a Value, plan_id: &str, kind: ViewKind) -> Option<&'a Value> {
    sheets_of(info).find(|s| view_mark(s).is_some_and(|(p, k, _, _)| p == plan_id && k == kind.key()))
}

async fn fetch(sheets: &Sheets) -> Result<Fetched, Error> {
    let info = sheets
        .get("properties(title),sheets(properties(sheetId,title,index,hidden),developerMetadata(metadataId,metadataKey,metadataValue),conditionalFormats(ranges),protectedRanges(protectedRangeId))")
        .await?;
    let titles: Vec<&str> = sheets_of(&info).map(sheet_title).collect();
    let canon_names: Vec<&str> = canon::TABS.iter().map(|(n, _)| *n).filter(|n| titles.contains(n)).collect();
    let view_sheets: Vec<(i64, String)> = sheets_of(&info)
        .filter(|s| view_mark(s).is_some_and(|(_, k, _, _)| k != ViewKind::Duties.key()))
        .map(|s| (sheet_id_of(s), sheet_title(s).to_string()))
        .collect();
    let ranges: Vec<String> = canon_names.iter().map(|n| quote_sheet(n)).chain(view_sheets.iter().map(|(_, t)| quote_sheet(t))).collect();
    let grids = sheets.values_batch(&ranges).await?;
    let mut canon = Canon::default();
    for (name, g) in canon_names.iter().zip(grids.iter()) {
        canon.tabs.insert(name.to_string(), RawTab::from_grid(g));
    }
    let views = view_sheets.iter().map(|(id, _)| *id).zip(grids.into_iter().skip(canon_names.len())).collect();
    Ok(Fetched { info, canon, views })
}

/// シートにあるプランの一覧（どれと同期するか選んでもらうとき用）
pub async fn list_plans(sheets: &Sheets) -> Result<Vec<PlanSummary>, Error> {
    Ok(fetch(sheets).await?.canon.plans())
}

/// プランの表示用のタブの人の編集を、正本から読んだプランに当てる。読めなかったタブ（sheetId・種類・理由）を返す
fn apply_views(f: &Fetched, plan_id: &str, skills: &SkillLibrary, plan: &mut Plan, edits: &mut SheetEdits) -> Result<Vec<(i64, ViewKind, String)>, Error> {
    let book = book_for(skills, plan)?;
    let mut broken = Vec::new();
    // メンバーは最後（軽減表の対象とコメントは、書き出したときの名前でメンバーを指しているため）
    for kind in [ViewKind::Mitigation, ViewKind::Comments, ViewKind::Members] {
        let Some(id) = find_view(&f.info, plan_id, kind).map(sheet_id_of) else { continue };
        let Some(grid) = f.views.get(&id) else { continue };
        let result = match kind {
            ViewKind::Mitigation => apply_grid_edits(plan, grid),
            ViewKind::Comments => apply_comment_edits(plan, grid),
            _ => apply_member_edits(plan, book, grid),
        };
        match result {
            Ok(e) => edits.merge(e),
            Err(reason) => broken.push((id, kind, reason)),
        }
    }
    Ok(broken)
}

/// シートのプランを、表示用のタブの人の編集を当てた形で読む（書かない。確かめる用）
pub async fn preview(sheets: &Sheets, skills: &SkillLibrary, plan_id: &str) -> Result<(Plan, SheetEdits), Error> {
    let f = fetch(sheets).await?;
    let mut warnings = Vec::new();
    let mut plan = f.canon.read_plan(plan_id, &mut warnings).ok_or_else(|| Error::Format(format!("シートにプラン {plan_id} がありません")))?;
    let mut edits = SheetEdits { warnings, ..Default::default() };
    let broken = apply_views(&f, plan_id, skills, &mut plan, &mut edits)?;
    edits.warnings.extend(broken.iter().map(|(_, kind, r)| format!("{}: {r}", kind.label())));
    Ok((plan, edits))
}

/// 同期する（docs/sheet-sync.md の 5.1）。ぶつかりがあれば何も書かずに返す
/// 同期する。スキル定義はプランのパッチ（`Plan::game_version`）の版を `skills` から選ぶ
pub async fn sync(sheets: &Sheets, skills: &SkillLibrary, req: &SyncRequest<'_>) -> Result<SyncOutcome, Error> {
    for _attempt in 0..3 {
        let f = fetch(sheets).await?;
        if f.canon.schema() > canon::SCHEMA {
            return Err(Error::Format("新しい版のアプリで作られたシートです。アプリを新しい版にしてから同期してください".into()));
        }
        // 同期中の印（ほかの人が同期していれば待ってもらう）
        if let Some(lock) = f.canon.meta("lock").filter(|l| !l.is_empty()) {
            let (holder, until) = lock.rsplit_once('|').unwrap_or((lock.as_str(), "0"));
            if holder != req.client && until.parse::<f64>().unwrap_or(0.0) > req.now {
                return Ok(SyncOutcome::Busy(holder.to_string()));
            }
        }
        let planned = match plan_sync(&f, skills, req)? {
            Planned::Write(w) => w,
            Planned::Outcome(o) => return Ok(o),
        };
        if f.canon.exists() {
            let mut lock = f.canon.clone();
            lock.set_meta("lock", &format!("{}|{}", req.client, req.now + LOCK_SECS));
            sheets.update_values(&format!("{}!A1", quote_sheet(canon::META)), lock.tab(canon::META).to_grid()).await?;
            // 印を書くあいだに、ほかの人が書き込んでいたら、読み直す
            let now_rev = Canon { tabs: HashMap::from([(canon::META.to_string(), RawTab::from_grid(&sheets.values(&quote_sheet(canon::META)).await?))]) }.revision();
            if now_rev != f.canon.revision() {
                continue;
            }
        }
        sheets.batch_update(planned.requests).await?;
        return Ok(SyncOutcome::Done(planned.report));
    }
    Ok(SyncOutcome::Busy("ほかの人".into()))
}

struct Write {
    requests: Vec<Value>,
    report: Box<SyncReport>,
}

enum Planned {
    Write(Write),
    Outcome(SyncOutcome),
}

/// 読んだ状態から、書くもの（または、書かずに返す結果）を決める。通信しない
/// 知らないパッチ（このアプリより新しい）のプランは書かない
fn book_for<'a>(skills: &'a SkillLibrary, plan: &Plan) -> Result<&'a SkillBook, Error> {
    skills.for_plan(plan).ok_or_else(|| {
        Error::Format(format!("このプランは新しいパッチ（{}）のスキル定義で作られています。アプリを新しい版にしてから同期してください", plan.game_version))
    })
}

/// 3者のパッチをそろえる（docs/skills-update.md）。片方がパッチを変えていたら、ほかの2つも同じように移してから合わせる。
/// 移し方は決まっているので、控えとシートの同じ配置は同じように移り、本当の編集だけが違いとして残る。
/// 両方が別のパッチに変えていたら、アプリの側にそろえて知らせる
fn align_versions(skills: &SkillLibrary, base: &mut Plan, local: &mut Plan, remote: &mut Plan, notes: &mut Vec<String>) -> Result<(), Error> {
    for p in [&*base, &*local, &*remote] {
        book_for(skills, p)?;
    }
    let target = if local.game_version != base.game_version { local.game_version.clone() } else { remote.game_version.clone() };
    if local.game_version != base.game_version && remote.game_version != base.game_version && remote.game_version != local.game_version {
        notes.push(format!("アプリとシートで別のパッチに変えていたので、アプリの側（{}）にそろえました", local.game_version));
    }
    for p in [base, local, remote] {
        if p.game_version != target {
            raid_room_core::change_version(p, skills, &target).map_err(Error::Format)?;
        }
    }
    Ok(())
}

fn plan_sync(f: &Fetched, skills: &SkillLibrary, req: &SyncRequest<'_>) -> Result<Planned, Error> {
    let plans = f.canon.plans();
    let (plan_id, is_new) = match &req.plan {
        PlanChoice::Existing(id) if plans.iter().any(|p| &p.id == id) => (id.clone(), false),
        PlanChoice::Existing(_) => return Ok(Planned::Outcome(SyncOutcome::ChoosePlan(plans))),
        PlanChoice::New(id) => (id.clone(), true),
        PlanChoice::Unknown(id) if plans.is_empty() => (id.clone(), true),
        PlanChoice::Unknown(_) => return Ok(Planned::Outcome(SyncOutcome::ChoosePlan(plans))),
    };
    let mut notes = Vec::new();
    let mut edits = SheetEdits::default();
    // 読めなかった表示用のタブ（sheetId と理由）
    let mut broken: Vec<(i64, String)> = Vec::new();
    // ぶつかり（プランと日程の両方。どちらかにあれば何も書かずに選んでもらう）
    let mut conflicts_all: Vec<Conflict> = Vec::new();
    let merged = if is_new {
        book_for(skills, req.local)?;
        let mut p = req.local.clone();
        p.sort();
        p
    } else {
        let mut warnings = Vec::new();
        let mut remote = f.canon.read_plan(&plan_id, &mut warnings).unwrap_or_default();
        remote.id_salt = req.local.id_salt.clone();
        notes.extend(warnings);
        broken.extend(apply_views(f, &plan_id, skills, &mut remote, &mut edits)?.into_iter().map(|(id, _, reason)| (id, reason)));
        notes.append(&mut edits.notes);
        match req.base {
            None => {
                book_for(skills, &remote)?;
                remote
            }
            Some(base) => {
                let (mut base, mut local) = (base.clone(), req.local.clone());
                align_versions(skills, &mut base, &mut local, &mut remote, &mut notes)?;
                let (p, conflicts, mnotes) = merge3(&base, &local, &remote, book_for(skills, &local)?, req.choices);
                conflicts_all.extend(conflicts);
                notes.extend(mnotes.kept_edited);
                p
            }
        }
    };
    let book = book_for(skills, &merged)?;
    // 部屋の日程（プランとは別に、部屋に1つ）
    let schedule = sync_schedule(f, req, &mut edits, &mut broken, &mut conflicts_all, &mut notes);
    if !conflicts_all.is_empty() {
        return Ok(Planned::Outcome(SyncOutcome::Conflicts(conflicts_all)));
    }
    // 版を持たない古いプランは、読んだ版（最初の版）をはっきり書く
    let mut merged = merged;
    if merged.game_version.is_empty() {
        merged.game_version = book.game_version.clone();
    }

    let mut reqs = Vec::new();
    let mut next_id = sheets_of(&f.info).map(sheet_id_of).max().unwrap_or(0).max(1000);
    let mut taken: Vec<String> = sheets_of(&f.info).map(|s| sheet_title(s).to_string()).collect();
    // 読めなかった表示用のタブは、上書きせずに名前を変えて残す（印も外して、次から読まない）
    for (id, reason) in &broken {
        let Some(s) = sheets_of(&f.info).find(|s| sheet_id_of(s) == *id) else { continue };
        let new_title = unique_title(&format!("{}（読めなかった分）", sheet_title(s)), &taken);
        taken.push(new_title.clone());
        reqs.push(rename(*id, &new_title));
        if let Some((_, _, _, mid)) = view_mark(s) {
            reqs.push(json!({ "deleteDeveloperMetadata": { "dataFilter": { "developerMetadataLookup": { "metadataId": mid } } } }));
        }
        notes.push(format!("「{}」が読めなかったので（{reason}）、「{new_title}」として残し、新しく作り直しました。そこで直したものがあれば、新しいタブに移してください", sheet_title(s)));
    }

    // 正本
    let mut canon = f.canon.clone();
    let short = plans.iter().find(|p| p.id == plan_id).map(|p| p.short.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| merged.title.clone());
    canon.write_plan(&plan_id, &merged, &short);
    canon.write_schedule(&schedule);
    canon.set_meta("schema", &canon::SCHEMA.to_string());
    canon.set_meta("revision", &(f.canon.revision() + 1).to_string());
    canon.set_meta("lock", "");
    for (name, _) in canon::TABS {
        let existing = sheets_of(&f.info).find(|s| sheet_title(s) == name);
        if existing.is_none() {
            taken.push(name.to_string());
        }
        canon_tab_requests(existing, name, &canon.tab(name), &mut next_id, &mut reqs);
    }

    // 表示用のタブ（プランが1つならタブ名に短い名前を付けない）
    let single = canon.plans().len() <= 1;
    for (i, kind) in ViewKind::ALL.iter().enumerate() {
        let title = if single { kind.label().to_string() } else { format!("{short} {}", kind.label()) };
        let existing = find_view(&f.info, &plan_id, *kind).filter(|s| !broken.iter().any(|(id, _)| *id == sheet_id_of(s)));
        // 同じ名前のタブがほかにあれば（人が作ったもの）、そちらの名前を変えて残す
        if let Some(other) = sheets_of(&f.info).find(|s| sheet_title(s) == title && existing.is_none_or(|e| sheet_id_of(e) != sheet_id_of(s)))
        {
            let new_title = unique_title(&format!("{title}（前のもの）"), &taken);
            taken.push(new_title.clone());
            reqs.push(rename(sheet_id_of(other), &new_title));
        }
        let index = single.then_some(i);
        let id = match kind {
            ViewKind::Mitigation => {
                let table = build_table(&merged, book);
                let kept_rows = edits.kept.iter().filter(|k| matches!(k, Kept::Row { .. })).count();
                let spec = TabSpec {
                    title: &title,
                    index,
                    rows: HEADER_ROWS + table.rows.len() + kept_rows + SPARE_ROWS,
                    cols: FIXED_COLS + table.columns.len(),
                    frozen_rows: VISIBLE_HEADER_ROWS,
                    frozen_cols: COL_NAME + 1,
                    hidden: false,
                };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                main_tab_requests(&merged, id, &table, &edits.kept, &mut reqs);
                id
            }
            ViewKind::Comments => {
                let spec = TabSpec { title: &title, index, rows: merged.comments.len() + 1 + SPARE_ROWS, cols: COMMENT_HEADERS.len() + COMMENT_SNAP_HEADERS.len(), frozen_rows: 1, frozen_cols: 0, hidden: false };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                comment_tab_requests(&merged, book, id, &mut reqs);
                id
            }
            ViewKind::Duties => {
                let n = merged.members.iter().map(|m| merged.placements.iter().filter(|p| p.member_id == m.id).count()).max().unwrap_or(0);
                // 見出しの2行を固定するので、最低でも1行は余分に持つ（全部の行を固定すると API が拒否する）
                let spec = TabSpec { title: &title, index, rows: n + 3, cols: (merged.members.len() * 3).max(1), frozen_rows: 2, frozen_cols: 0, hidden: false };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                duty_tab_requests(&merged, book, id, &mut reqs);
                id
            }
            ViewKind::Members => {
                let spec = TabSpec { title: &title, index, rows: merged.members.len() + 1 + MEMBER_SPARE_ROWS, cols: MEMBER_HEADERS.len(), frozen_rows: 1, frozen_cols: 0, hidden: false };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                member_tab_requests(&merged, id, &edits.kept, &mut reqs);
                id
            }
            ViewKind::Schedule => continue,
        };
        view_mark_requests(existing, id, &plan_id, *kind, &mut reqs);
    }
    // 部屋の「日程」タブ（部屋に1つ。プランの名前は付けない）
    {
        let kind = ViewKind::Schedule;
        let title = kind.label();
        let existing = find_view(&f.info, ROOM, kind).filter(|s| !broken.iter().any(|(id, _)| *id == sheet_id_of(s)));
        if let Some(other) = sheets_of(&f.info).find(|s| sheet_title(s) == title && existing.is_none_or(|e| sheet_id_of(e) != sheet_id_of(s))) {
            let new_title = unique_title(&format!("{title}（前のもの）"), &taken);
            taken.push(new_title.clone());
            reqs.push(rename(sheet_id_of(other), &new_title));
        }
        let members = columns(&schedule, &canon.member_names());
        let spec = TabSpec {
            title,
            index: None,
            rows: schedule.sessions.len() + 1 + SPARE_ROWS,
            cols: SCHEDULE_HEADERS.len() + members.len(),
            frozen_rows: 1,
            frozen_cols: S_WEEKDAY + 1,
            hidden: false,
        };
        let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
        schedule_tab_requests(&schedule, &members, id, &mut reqs);
        view_mark_requests(existing, id, ROOM, kind, &mut reqs);
    }
    let mut plan = merged;
    plan.id_salt = req.local.id_salt.clone();
    Ok(Planned::Write(Write { requests: reqs, report: Box::new(SyncReport { plan_id, plan, sheet_edits: edits, notes, schedule, sheet_title: f.info["properties"]["title"].as_str().unwrap_or_default().to_string() }) }))
}

/// 表示用のタブの印（なければ作り、版が違えば直す）
fn view_mark_requests(existing: Option<&Value>, id: i64, plan_id: &str, kind: ViewKind, reqs: &mut Vec<Value>) {
    let value = format!("{plan_id}|{}|{VIEW_VERSION}", kind.key());
    match existing.and_then(view_mark) {
        Some((_, _, ver, mid)) if ver != VIEW_VERSION => {
            reqs.push(json!({ "updateDeveloperMetadata": {
                "dataFilters": [{ "developerMetadataLookup": { "metadataId": mid } }],
                "developerMetadata": { "metadataValue": value }, "fields": "metadataValue" } }));
        }
        Some(_) => {}
        None => reqs.push(json!({ "createDeveloperMetadata": { "developerMetadata": {
            "metadataKey": VIEW_META_KEY, "metadataValue": value,
            "location": { "sheetId": id }, "visibility": "DOCUMENT" } } })),
    }
}

/// 部屋の日程を合わせる（docs/schedule.md）。シートの正本に「日程」タブの人の編集を当て、アプリの変更と3者で合わせる。
/// 控えがなければ（この部屋をこの PC で初めて同期する）、シートに日程があればシートの、なければアプリの日程を取る
fn sync_schedule(f: &Fetched, req: &SyncRequest<'_>, edits: &mut SheetEdits, broken: &mut Vec<(i64, String)>, conflicts: &mut Vec<Conflict>, notes: &mut Vec<String>) -> Schedule {
    let mut remote = f.canon.read_schedule(notes);
    if let Some(sheet) = find_view(&f.info, ROOM, ViewKind::Schedule) {
        let id = sheet_id_of(sheet);
        if let Some(grid) = f.views.get(&id) {
            match apply_schedule_edits(&mut remote, grid, &req.local.id_salt) {
                Ok(e) => edits.merge(e),
                Err(reason) => broken.push((id, reason)),
            }
        }
    }
    match req.schedule_base {
        Some(base) => {
            let (s, c, n) = merge_schedule(base, req.schedule, &remote, req.choices);
            conflicts.extend(c);
            notes.extend(n.kept_edited);
            s
        }
        None if remote.sessions.is_empty() => req.schedule.clone(),
        None => remote,
    }
}

/// 「日程」タブの中身（docs/schedule.md の 4）
fn schedule_tab_requests(schedule: &Schedule, members: &[String], sheet: i64, reqs: &mut Vec<Value>) {
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(0xffffff), bold: true, center: true, ..Default::default() };
    let mut header: Vec<Value> = SCHEDULE_HEADERS.iter().map(|h| cell(h, &head)).chain(members.iter().map(|m| cell(m, &head))).collect();
    header[S_DATE]["note"] = json!("空いている行に日付（例: 2027/1/8）を書くと、練習日が増えます。日付を消すと、その練習日は消えます。\n同期すると、日付の順に並べ直されます。");
    header[S_START]["note"] = json!("21:00 のように書きます");
    header[S_COUNT]["note"] = json!("○ の人数");
    if let Some(first) = header.get_mut(SCHEDULE_HEADERS.len()) {
        first["note"] = json!("○ 参加 / △ 未定・遅れる / × 不参加。\n印のあとに一言を書けます（例: △ 30分遅れ）。\n名前のない人（野良・助っ人）は、右の空いた列の1行目に名前を書いて答えてもらえます。");
    }
    let last = col_name(SCHEDULE_HEADERS.len() + members.len().max(1) - 1);
    let first_member = col_name(SCHEDULE_HEADERS.len());
    let date_col = col_name(S_DATE);
    let mut rows = vec![header];
    let total = schedule.sessions.len() + SPARE_ROWS;
    for i in 0..total {
        let r = i + 2;
        let mut out: Vec<Value> = (0..SCHEDULE_HEADERS.len() + members.len()).map(|_| json!({})).collect();
        out[S_WEEKDAY] = formula(&format!("=IF(${date_col}{r}=\"\",\"\",CHOOSE(WEEKDAY(${date_col}{r}),\"日\",\"月\",\"火\",\"水\",\"木\",\"金\",\"土\"))"), json!({ "horizontalAlignment": "CENTER" }));
        out[S_COUNT] = formula(&format!("=IF(${date_col}{r}=\"\",\"\",COUNTIF({first_member}{r}:{last}{r},\"○*\"))"), json!({ "horizontalAlignment": "CENTER" }));
        if let Some(s) = schedule.sessions.get(i) {
            out[S_ID] = cell(&s.id, &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
            out[S_SNAP] = cell(&snapshot(s), &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
            if let Some(serial) = raid_room_core::schedule::serial_from_date(&s.date) {
                out[S_DATE] = number(serial, json!({ "numberFormat": { "type": "DATE", "pattern": "yyyy/m/d" }, "horizontalAlignment": "CENTER" }));
            }
            out[S_START] = cell(&s.start, &Fmt { center: true, ..Default::default() });
            out[S_END] = cell(&s.end, &Fmt { center: true, ..Default::default() });
            out[S_MEMO] = cell(&s.memo, &Fmt { wrap: true, ..Default::default() });
            for (j, m) in members.iter().enumerate() {
                out[SCHEDULE_HEADERS.len() + j] = cell(&s.replies.get(m).map(reply_text).unwrap_or_default(), &Fmt { center: true, ..Default::default() });
            }
        }
        rows.push(out);
    }
    reqs.push(write_rows(sheet, rows));
    let end = total + 1;
    let ncols = SCHEDULE_HEADERS.len() + members.len();
    // 手で足す行の日付と時刻の書式（時刻は文字のまま。「21:00」が時刻の数にならないように）
    reqs.push(json!({ "repeatCell": { "range": grid_range(sheet, 1 + schedule.sessions.len(), end, S_DATE, S_DATE + 1),
        "cell": { "userEnteredFormat": { "numberFormat": { "type": "DATE", "pattern": "yyyy/m/d" }, "horizontalAlignment": "CENTER" } },
        "fields": "userEnteredFormat(numberFormat,horizontalAlignment)" } }));
    reqs.push(text_format(grid_range(sheet, 1, end, S_START, S_END + 1)));
    // 出欠のプルダウン（書いた値も受け付ける: 「△ 30分遅れ」のように一言を足せる）
    if !members.is_empty() {
        let marks: Vec<Value> = ["○", "△", "×"].iter().map(|m| json!({ "userEnteredValue": m })).collect();
        reqs.push(json!({ "setDataValidation": { "range": grid_range(sheet, 1, end, SCHEDULE_HEADERS.len(), ncols),
            "rule": { "condition": { "type": "ONE_OF_LIST", "values": marks }, "strict": false, "showCustomUi": true } } }));
        for (mark, color) in [("○", 0xd8f1e3), ("△", 0xfff4d6), ("×", 0xf8dddd)] {
            reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
                "ranges": [grid_range(sheet, 1, end, SCHEDULE_HEADERS.len(), ncols)],
                "booleanRule": { "condition": { "type": "TEXT_STARTS_WITH", "values": [{ "userEnteredValue": mark }] },
                    "format": { "backgroundColor": rgb(color) } } } } }));
        }
    }
    // 次の練習日の行を目立たせ、過ぎた日は薄く
    let d = format!("${date_col}2");
    reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
        "ranges": [grid_range(sheet, 1, end, S_DATE, S_COUNT + 1)],
        "booleanRule": { "condition": { "type": "CUSTOM_FORMULA", "values": [{ "userEnteredValue":
            format!("=AND({d}<>\"\",{d}>=TODAY(),{d}=MINIFS(${date_col}$2:${date_col}${end},${date_col}$2:${date_col}${end},\">=\"&TODAY()))") }] },
            "format": { "backgroundColor": rgb(0xdde7fb), "textFormat": { "bold": true } } } } } }));
    reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
        "ranges": [grid_range(sheet, 1, end, 0, ncols)],
        "booleanRule": { "condition": { "type": "CUSTOM_FORMULA", "values": [{ "userEnteredValue": format!("=AND({d}<>\"\",{d}<TODAY())") }] },
            "format": { "textFormat": { "foregroundColor": rgb(DIM_TEXT) } } } } } }));
    reqs.push(col_width(sheet, S_DATE, S_DATE + 1, 90));
    reqs.push(col_width(sheet, S_WEEKDAY, S_WEEKDAY + 1, 40));
    reqs.push(col_width(sheet, S_START, S_END + 1, 56));
    reqs.push(col_width(sheet, S_MEMO, S_MEMO + 1, 200));
    reqs.push(col_width(sheet, S_COUNT, S_COUNT + 1, 48));
    reqs.push(col_width(sheet, SCHEDULE_HEADERS.len(), ncols.max(SCHEDULE_HEADERS.len() + 1), 88));
    reqs.push(hide(sheet, "COLUMNS", S_ID, S_SNAP + 1));
    reqs.push(protect(grid_range(sheet, 0, end, S_ID, S_SNAP + 1), "練習日の ID と書き出したときの値（アプリが管理します）"));
    reqs.push(protect(grid_range(sheet, 0, end, S_WEEKDAY, S_WEEKDAY + 1), "曜日（日付から計算します）"));
    reqs.push(protect(grid_range(sheet, 0, end, S_COUNT, S_COUNT + 1), "参加の人数（計算します）"));
}

fn rename(sheet: i64, title: &str) -> Value {
    json!({ "updateSheetProperties": { "properties": { "sheetId": sheet, "title": title }, "fields": "title" } })
}

/// ほかのタブとぶつからない名前
fn unique_title(want: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == want) {
        return want.to_string();
    }
    (2..).map(|n| format!("{want}{n}")).find(|t| !taken.contains(t)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::{DamageType, Member};

    fn local() -> Plan {
        let mut p = Plan { title: "1層".into(), ..Default::default() };
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.add_event("全体攻撃", 20.0, DamageType::Magic);
        p.add_placement("m1", "reprisal", 19.0);
        p
    }

    fn fetched(info: Value, canon: Canon) -> Fetched {
        Fetched { info, canon, views: HashMap::new() }
    }

    fn req<'a>(local: &'a Plan, base: Option<&'a Plan>, plan: PlanChoice, choices: &'a HashMap<String, Choice>) -> SyncRequest<'a> {
        SyncRequest { local, base, plan, choices, client: "me", now: 1000.0, schedule: Box::leak(Box::default()), schedule_base: None }
    }

    #[test]
    fn new_sheet_gets_canonical_and_view_tabs() {
        let p = local();
        let c = HashMap::new();
        let f = fetched(json!({ "sheets": [{ "properties": { "sheetId": 0, "title": "シート1" } }] }), Canon::default());
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &req(&p, None, PlanChoice::Unknown("pa".into()), &c)).unwrap() else { panic!() };
        let titles: Vec<&str> = w.requests.iter().filter_map(|r| r["addSheet"]["properties"]["title"].as_str()).collect();
        for t in ["_meta", "_plans", "_members", "_events", "_placements", "_comments", "_schedule", "_attendance", "軽減表", "コメント", "担当", "メンバー", "日程"] {
            assert!(titles.contains(&t), "{t} がない: {titles:?}");
        }
        let marks = w.requests.iter().filter(|r| r["createDeveloperMetadata"].is_object()).count();
        assert_eq!(marks, 5, "プランの4つのタブと、部屋の日程のタブ");
        assert!(w.requests.iter().all(|r| r["deleteSheet"].is_null()), "人のタブ（シート1）は消さない");
        assert_eq!(w.report.plan_id, "pa");
    }

    #[test]
    fn existing_plans_must_be_chosen_and_conflicts_write_nothing() {
        let p = local();
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let f = fetched(json!({ "sheets": [] }), canon);
        let c = HashMap::new();
        let book = SkillLibrary::bundled();
        assert!(matches!(plan_sync(&f, &book, &req(&p, None, PlanChoice::Unknown("x".into()), &c)).unwrap(), Planned::Outcome(SyncOutcome::ChoosePlan(v)) if v.len() == 1));
        // シートとアプリで同じ攻撃の名前を違うものに
        let mut sheet = p.clone();
        sheet.events[0].name = "シート".into();
        let mut canon = Canon::default();
        canon.write_plan("pa", &sheet, "1層");
        let f = fetched(json!({ "sheets": [] }), canon);
        let mut mine = p.clone();
        mine.events[0].name = "アプリ".into();
        match plan_sync(&f, &book, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() {
            Planned::Outcome(SyncOutcome::Conflicts(v)) => assert_eq!(v.len(), 1),
            _ => panic!("ぶつかりのはず"),
        }
        // 選べば書く
        let key = format!("events:{}:name", p.events[0].id);
        let c = HashMap::from([(key, Choice::Local)]);
        let Planned::Write(w) = plan_sync(&f, &book, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() else { panic!() };
        assert_eq!(w.report.plan.events[0].name, "アプリ");
    }

    #[test]
    fn tabs_people_made_with_the_same_name_are_kept() {
        let p = local();
        let c = HashMap::new();
        let info = json!({ "sheets": [
            { "properties": { "sheetId": 1, "title": "軽減表" } },
            { "properties": { "sheetId": 2, "title": "メモ" } },
        ] });
        let Planned::Write(w) = plan_sync(&fetched(info, Canon::default()), &SkillLibrary::bundled(), &req(&p, None, PlanChoice::Unknown("pa".into()), &c)).unwrap() else { panic!() };
        let renamed: Vec<&str> = w.requests.iter().filter_map(|r| r["updateSheetProperties"]["properties"]["title"].as_str()).collect();
        assert_eq!(renamed, ["軽減表（前のもの）"], "人が作った同じ名前のタブは、消さずに名前を変えて残す");
        assert!(w.requests.iter().all(|r| r["deleteSheet"].is_null()));
    }

    /// 部屋の日程: シートの正本と「日程」タブを書き、シートで足した練習日・出欠を取り込み、アプリの変更と合わせる
    #[test]
    fn schedule_is_synced_with_the_plan() {
        use raid_room_core::Attend;
        let p = local();
        let c = HashMap::new();
        let mut mine = Schedule::default();
        let a = mine.add("2027-01-08", "21:00", "24:00", "x");
        // 新しいシート: アプリの日程を書く。「日程」タブと印ができる
        let f = fetched(json!({ "sheets": [] }), Canon::default());
        let r = SyncRequest { schedule: &mine, ..req(&p, None, PlanChoice::Unknown("pa".into()), &c) };
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &r).unwrap() else { panic!() };
        assert_eq!(w.report.schedule, mine);
        assert!(w.requests.iter().any(|r| r["addSheet"]["properties"]["title"] == "日程"));
        assert!(w.requests.iter().any(|r| r["createDeveloperMetadata"]["developerMetadata"]["metadataValue"] == "_room|schedule|1"));
        // シートの正本では ST が不参加、アプリでは MT が参加: 両方取る
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let mut sheet = mine.clone();
        sheet.set_reply(&a, "ST", Some(Attend::No));
        canon.write_schedule(&sheet);
        let f = fetched(json!({ "sheets": [] }), canon);
        let mut now = mine.clone();
        now.set_reply(&a, "MT", Some(Attend::Yes));
        let r = SyncRequest { schedule: &now, schedule_base: Some(&mine), ..req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c) };
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &r).unwrap() else { panic!() };
        let s = w.report.schedule.get(&a).unwrap();
        assert_eq!((s.replies["MT"].status, s.replies["ST"].status), (Attend::Yes, Attend::No));
        // 同じ人の答えが両方で違えば、プランと同じく選んでもらう
        let mut other = mine.clone();
        other.set_reply(&a, "ST", Some(Attend::Yes));
        let r = SyncRequest { schedule: &other, schedule_base: Some(&mine), ..req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c) };
        assert!(matches!(plan_sync(&f, &SkillLibrary::bundled(), &r).unwrap(), Planned::Outcome(SyncOutcome::Conflicts(v)) if v.len() == 1));
    }

    /// 同梱の定義に、ランパートの名前が変わった次のパッチ（テスト用の 99.0）を足したもの
    fn two_patches() -> SkillLibrary {
        let mut src = raid_room_core::skill::BUNDLED_SKILLS[0].replacen("game_version = \"7.5\"", "game_version = \"99.0\"", 1);
        src = src.replacen("id = \"rampart\"", "id = \"rampart2\"\nreplaces = [\"rampart\"]", 1);
        SkillLibrary::from_books(vec![SkillBook::from_toml(raid_room_core::skill::BUNDLED_SKILLS[0]).unwrap(), SkillBook::from_toml(&src).unwrap()]).unwrap()
    }

    /// シートでほかの人がパッチを変えていたら、アプリの側も同じように移してから合わせる（アプリの編集は残る）
    #[test]
    fn a_patch_change_on_the_sheet_is_followed() {
        let skills = two_patches();
        let mut p = local();
        p.game_version = "7.5".into();
        let rampart = p.add_placement(&p.members[0].id.clone(), "rampart", 10.0);
        let mut sheet = p.clone();
        raid_room_core::change_version(&mut sheet, &skills, "99.0").unwrap();
        let mut canon = Canon::default();
        canon.write_plan("pa", &sheet, "1層");
        canon.set_meta("schema", "1");
        let f = fetched(json!({ "sheets": [] }), canon);
        // アプリでは、パッチを変える前のプランでランパートを動かした
        let mut mine = p.clone();
        mine.placement_mut(&rampart).unwrap().time = 12.0;
        let c = HashMap::new();
        let Planned::Write(w) = plan_sync(&f, &skills, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() else { panic!("ぶつからない") };
        let merged = &w.report.plan;
        assert_eq!(merged.game_version, "99.0");
        let r = merged.placement(&rampart).unwrap();
        assert_eq!((r.skill_id.as_str(), r.time), ("rampart2", 12.0));
        // このアプリの知らないパッチのプランは書かない
        let mut newer = sheet.clone();
        newer.game_version = "100.0".into();
        let mut canon = Canon::default();
        canon.write_plan("pa", &newer, "1層");
        let f = fetched(json!({ "sheets": [] }), canon);
        assert!(plan_sync(&f, &skills, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).is_err());
    }

    /// 読み取れなかった書き込みは、作り直した表にメモつきで書き戻す
    #[test]
    fn unreadable_cells_are_written_back() {
        let p = local();
        let book = SkillBook::bundled();
        let table = build_table(&p, &book);
        let key = table.columns[0].key.clone();
        let kept = vec![
            Kept::Cell { row_id: p.events[0].id.clone(), key: key.clone(), value: "-2".into(), reason: "理由".into() },
            Kept::Row { time_text: "あとで".into(), name: String::new(), phase: String::new(), cells: vec![(key.clone(), "TRUE".into())], reason: "時間".into() },
        ];
        let mut reqs = Vec::new();
        main_tab_requests(&p, 1, &table, &kept, &mut reqs);
        let rows = reqs[0]["updateCells"]["rows"].as_array().unwrap();
        let ev_row = &rows[HEADER_ROWS + 1]["values"][FIXED_COLS]; // 先頭は戦闘前の行
        assert_eq!(ev_row["userEnteredValue"]["stringValue"], "-2");
        assert_eq!(ev_row["note"], "理由");
        let last = &rows[rows.len() - 1]["values"];
        assert_eq!(last[COL_TIME]["userEnteredValue"]["stringValue"], "あとで");
        assert_eq!(last[FIXED_COLS]["userEnteredValue"]["boolValue"], true);
        assert_eq!(last[COL_PHASE]["note"], "時間");
    }

    /// 「メンバー」タブで直した名前・ジョブを、同じ同期で軽減表に反映する。軽減表の対象は、書き出したときの名前で読む
    #[test]
    fn member_edits_reach_the_plan() {
        let mut p = local();
        p.members.push(Member::with_job("m2", "ST", "PLD"));
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let mark = |sheet: i64, title: &str, kind: &str| json!({ "properties": { "sheetId": sheet, "title": title },
            "developerMetadata": [{ "metadataId": sheet, "metadataKey": VIEW_META_KEY, "metadataValue": format!("pa|{kind}|1") }] });
        let info = json!({ "sheets": [mark(7, "軽減表", "mitigation"), mark(8, "メンバー", "members")] });
        let mut f = fetched(info, canon);
        // アプリが書く中身を、そのまま読んだ形（数・真偽・文字）にする
        let values = |reqs: &[Value]| -> Grid {
            let rows = reqs.iter().find_map(|r| r["updateCells"]["rows"].as_array()).unwrap();
            // Sheets は、きりのよい数を整数で返す
            let value = |c: &Value| match c["userEnteredValue"].as_object().and_then(|v| v.values().next().cloned()) {
                Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x.fract() == 0.0) => json!(n.as_f64().unwrap() as i64),
                v => v.unwrap_or(Value::Null),
            };
            rows.iter().map(|r| r["values"].as_array().unwrap().iter().map(value).collect()).collect()
        };
        let table = build_table(&p, &SkillBook::bundled());
        let mut reqs = Vec::new();
        main_tab_requests(&p, 7, &table, &[], &mut reqs);
        let mut grid = values(&reqs);
        let cover = table.columns.iter().position(|c| c.member_id == "m1" && c.targeted()).unwrap();
        grid[HEADER_ROWS + 1][FIXED_COLS + cover] = json!("ST");
        f.views.insert(7, grid);
        let mut reqs = Vec::new();
        member_tab_requests(&p, 8, &[], &mut reqs);
        let mut grid = values(&reqs);
        grid[2][M_NAME] = json!("サブ");
        grid[2][M_JOB] = json!("戦士");
        f.views.insert(8, grid);
        let c = HashMap::new();
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() else { panic!() };
        let e = &w.report.sheet_edits;
        assert_eq!((e.added, e.changed, e.removed, e.warnings.len()), (1, 2, 0, 0), "{e:?}");
        let m = w.report.plan.member("m2").unwrap();
        assert_eq!((m.name.as_str(), m.job.as_str()), ("サブ", "WAR"));
        assert!(w.report.plan.placements.iter().any(|x| x.target.as_deref() == Some("m2")));
    }

    #[test]
    fn unreadable_view_is_kept_under_another_name() {
        let p = local();
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let info = json!({ "sheets": [{ "properties": { "sheetId": 7, "title": "軽減表" },
            "developerMetadata": [{ "metadataId": 70, "metadataKey": VIEW_META_KEY, "metadataValue": "pa|mitigation|1" }] }] });
        let mut f = fetched(info, canon);
        f.views.insert(7, vec![vec![json!("こわれた")]]);
        let c = HashMap::new();
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() else { panic!() };
        assert!(w.requests.iter().any(|r| r["updateSheetProperties"]["properties"]["title"] == "軽減表（読めなかった分）"));
        assert!(w.requests.iter().any(|r| r["deleteDeveloperMetadata"].is_object()));
        assert!(w.requests.iter().any(|r| r["addSheet"]["properties"]["title"] == "軽減表"), "新しく作り直す");
        assert_eq!(w.report.notes.len(), 1);
    }
}
