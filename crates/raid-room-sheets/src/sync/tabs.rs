//! 正本タブと、表示用のタブ（軽減表・コメント・メンバー・担当・日程）の中身を、書き込みの要求にする。通信はしない。

use raid_room_core::job::Role;
use raid_room_core::{Plan, Schedule, SkillBook, format_time};
use serde_json::{Value, json};

use super::align::Tab;
use super::guide::{
    ARRANGED_SINCE, DUTY_COLUMNS, DUTY_HEAD_ROWS, DUTY_INDEX_COLS, DUTY_TABLE_HEAD, DUTY_WIDTH, attack_head, attack_head_style, duty_col,
    duty_corner,
};
use super::paint::DutyPaints;
use super::request::*;
use crate::canon::RawTab;
use crate::layout::{
    C_AUTHOR, C_BODY, C_ID, C_MEMBER, C_REPLY, C_REPLY_TO, C_TARGET, C_TIME, COL_DAMAGE, COL_ID, COL_MITIGATION, COL_NAME, COL_PHASE,
    COL_SNAP, COL_TAG, COL_TIME, COL_TIME_WAS, COL_TYPE, COL_TYPE_ICON, COMMENT_HEADERS, COMMENT_SNAP_HEADERS, Cell, EVERYONE, FIXED_COLS,
    FIXED_KEYS, HEADER_ROWS, IN_COMMENTS, IN_MEMBERS, IN_MITIGATION, IN_SCHEDULE, KEPT_ROW_LABEL, KEY_ROW, Kept, REACH_PARTY, REACH_SELF,
    REACH_TARGET, RowKind, SheetEdits, TAG_TANKBUSTER, TAGS, TYPE_MAGIC, TYPE_PHYSICAL, TYPES, Table, VISIBLE_HEADER_ROWS, comment_row,
    damage_type_key, duty_rows, free_label, member_label, tag_text,
};
use crate::member_view::{M_ID, M_JOB, M_NAME, M_SNAP, MEMBER_HEADERS, job_choices, snapshot as member_snapshot};
use crate::schedule_view::{S_COUNT, S_DATE, S_END, S_ID, S_MEMO, S_SNAP, S_START, S_WEEKDAY, SCHEDULE_HEADERS, reply_text, snapshot};

/// 手で行を足せるよう、空行を残しておく
pub(super) const SPARE_ROWS: usize = 40;
/// メンバーのタブの空行（枠を足す用）
pub(super) const MEMBER_SPARE_ROWS: usize = 8;
/// メンバー名の見出しに付ける、書き方の案内
pub(super) const HOW_TO_FILL: &str = "対象を選ぶスキル（インターベンションなど）は、チェックの代わりに対象のメンバーを選んでください。\n\nメンバーの名前・ジョブ・並び順は「メンバー」タブで直せます。\n\n攻撃と関係ない時刻に入れたいときは、表の下の空いている行の「時間」に 1:23 のように書いて、チェックを入れてください。\n\n細かい時刻（何秒前か）はアプリで直せます。チェックの行を変えなければ、アプリで決めた時刻のまま残ります。\n\n同期すると、行は時刻順に並べ直されます（足した行も、その時刻の場所に移ります）。同期の直後は、行番号ではなく攻撃の名前と時間で探してください。";
/// スキルのアイコン（FF Logs の画像配信）と、物理 / 魔法のアイコン
pub(super) const ICON_BASE: &str = "https://assets.rpglogs.com/img/ff/abilities/";
pub(super) const PHYSICAL_ICON: &str = "https://xivapi.com/i/060000/060011.png";
pub(super) const MAGIC_ICON: &str = "https://xivapi.com/i/060000/060012.png";

/// 式で使う、行の時間。時間の欄が読めない字（「0:2b」）や空なら、書き出したときの時間を使う（取り込みでも時間は変えない）。
/// 字のまま比べると、どの数よりも大きいので、その行のスキルが後ろの攻撃すべてに効いて見える。
/// 書き出していない行（人が足した行）の時間が読めなければ `unknown`。`cells` は列の名前から番地を作る
fn shown_time(cells: impl Fn(&str) -> String, unknown: &str) -> String {
    let (time, was) = (cells(&col_name(COL_TIME)), cells(&col_name(COL_TIME_WAS)));
    format!("IF(ISNUMBER({time}),{time},IF(ISNUMBER({was}),{was},{unknown}))")
}

/// `times` に使ったスキル（効果時間 `dur` 秒）が、`now` に効いているか。あとの時間に使ったものは効かない
/// （時間を大きく直した行は、次の同期まで元の場所に残る）。同じ時刻のものが丸めの誤差で外れないよう、少しゆるめる
fn in_effect(times: &str, now: &str, dur: &str) -> String {
    format!("({times}<={now}+0.05/1440)*({times}>{now}-({dur}+{})/1440)", effect_delay())
}

/// 軽減率の式（その行の攻撃に、効果中の軽減を掛け合わせる。先頭の `=` は付けない）。
/// `tank`（メンバーID, 名前）があれば、そのタンク自身のスキルと、そのタンクを対象にした単体のスキルも数える（T強の行）。
/// アプリと同じく、同じスキルは何人が使っても1回分（リプライザル2つなど）。
/// 表の行（`end` まで）を全部見て時間で選ぶので、人が行を並べ替えても値は変わらない。
/// 列ごとの計算は、いちばん長い効果でも届く行（`near`。自分の行は必ず入る）だけにする（行の多い表で、直すたびに長く待たせないため）
pub(super) fn mitigation_formula(r: usize, end: usize, first: &str, last: &str, tank: Option<(&str, &str)>) -> String {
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
        "LET(all,ARRAYFORMULA({times}),cur,{cur},near,ARRAYFORMULA({near}>0),times,FILTER(all,near),\
         v,BYCOL(VSTACK({first}$4:{last}${HEADER_ROWS},FILTER({first}${d0}:{last}${end},near)),LAMBDA(c,LET(dur,INDEX(c,2),\
         rate,IF(${ty}{r}=\"{TYPE_MAGIC}\",INDEX(c,4),IF(${ty}{r}=\"{TYPE_PHYSICAL}\",INDEX(c,3),MIN(INDEX(c,3),INDEX(c,4))))/100,\
         reach,INDEX(c,5),ck,CHOOSEROWS(c,SEQUENCE(ROWS(c)-6,1,7)),\
         act,SUMPRODUCT({hit}*{active})>0,\
         IF(act,rate,0)))),\
         k,BYCOL({first}$4:{last}$4,LAMBDA(c,REGEXEXTRACT(c,\"[^|]*$\"))),\
         IFERROR(1-PRODUCT(MAP(UNIQUE(TOCOL(FILTER(k,v>0))),LAMBDA(s,1-MAX(FILTER(v,k=s))))),0))",
        ty = col_name(COL_TYPE),
        times = shown_time(|c| format!("${c}${d0}:${c}${end}"), "-1"),
        cur = shown_time(|c| format!("${c}{r}"), "-1"),
        near = in_effect("all", "cur", &format!("MAX({first}$5:{last}$5)")),
        active = in_effect("times", "cur", "dur"),
    )
}

/// スキルの列の色の式（使う行, 効果が続く行）。`c` は範囲の左端の列、`d0` は最初の行。`names` は対象を選ぶ列のときのメンバー。
/// 使うのは、チェックか、メンバーの名前のときだけ（読めない値には、残した印の色が見えるように塗らない）。
/// 表の下に残した行は時刻の順でないので、効果が続くのは、その行の時刻までに使ったものだけ。
/// 残した行の時間は文字なので、+0 で数にして比べる
fn use_colors(c: &str, d0: usize, end: usize, names: Option<&Vec<raid_room_core::Member>>) -> (String, String) {
    let used = |cells: &str| match names {
        None => format!("({cells}=TRUE)"),
        Some(ms) => {
            let any: Vec<String> =
                ms.iter().filter(|m| !m.name.is_empty()).map(|m| format!("({cells}=\"{}\")", m.name.replace('"', "\"\""))).collect();
            format!("({}>0)", [vec![format!("({cells}=TRUE)")], any].concat().join("+"))
        }
    };
    let cell = format!("{c}{d0}");
    let (time, was) = (col_name(COL_TIME), col_name(COL_TIME_WAS));
    let times = shown_time(|c| format!("${c}${d0}:${c}${end}"), "-1");
    let now = shown_time(|c| format!("${c}{d0}"), &format!("${time}{d0}+0"));
    let light = format!(
        "=AND(${time}{d0}&${was}{d0}<>\"\",OR({cell}=\"\",{cell}=FALSE),SUMPRODUCT({hit}*{active})>0)",
        hit = used(&format!("{c}${d0}:{c}${end}")),
        active = in_effect(&times, &now, &format!("{c}$5")),
    );
    (format!("={}", used(&cell)), light)
}

/// 効果の終わりに足す秒数（シートの式用。`{:.2}` で書く）。
/// 効果が付くまでの遅れ（アプリと同じ）から、効果が切れるのと同時の攻撃を数えないための少しを引く
/// （アプリは「切れる時刻より前」だけを数える。シートの時刻は丸めの誤差があるので、ちょうどの攻撃が入ってしまう）
pub(super) fn effect_delay() -> String {
    format!("{:.2}", raid_room_core::analysis::APPLY_DELAY - 0.05)
}

/// 読み取れなかった値のセル（値はそのまま、理由はメモ、目立つ色）
pub(super) fn kept_cell(value: &str, reason: &str) -> Value {
    json!({ "userEnteredValue": { "stringValue": value }, "note": reason, "userEnteredFormat": { "backgroundColor": rgb(KEPT_BG) } })
}

// ─── 書き出し ───

pub(super) fn main_tab_requests(plan: &Plan, tab: &mut Tab, t: &Table, edits: &SheetEdits, reqs: &mut Vec<Value>) {
    let kept = &edits.kept;
    let sheet = tab.id;
    let n_cols = FIXED_COLS + t.columns.len();
    let n_rows = HEADER_ROWS + t.rows.len();
    let end = tab.end;
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(WHITE), bold: true, center: true, ..Default::default() };
    let plain = Fmt::default();
    let attack = attack_head();
    let mut fixed_heads = [""; FIXED_COLS];
    fixed_heads[COL_PHASE] = "フェーズ";
    fixed_heads[COL_TIME] = "時間";
    fixed_heads[COL_NAME] = &attack;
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
    hdr[0][COL_NAME]["userEnteredFormat"]["wrapStrategy"] = json!("WRAP");
    // フェーズの見出しにはメモを付けない。シートを開くと左上のセルが選ばれ、そのメモが開いて、書き方の案内に重なるため
    hdr[0][COL_TIME]["note"] = json!(
        "攻撃の時間を直すと、その行にチェックしたスキルも一緒に動きます。\n攻撃と関係ない時刻に入れたいときは、空いている行のこの列に時刻（例: 1:23）を書き、スキルの列にチェックを入れてください。"
    );
    hdr[0][COL_NAME]["note"] = json!(
        "名前を消すと、次の同期で攻撃も消えます。\n空いている行に時間と名前を書くと増えます。\n\nフェーズは、始まる行に名前を書きます。消すと、前のフェーズに入ります。"
    );
    hdr[0][COL_TYPE_ICON]["note"] = json!("物理 / 魔法。右のプルダウンで選び直せます。");
    hdr[0][COL_TAG]["note"] = json!("全体攻撃か、タンクへの強攻撃（T強）か。選び直せます。");
    hdr[0][COL_MITIGATION]["note"] = json!(
        "全体に効く軽減を合わせた値。バリアは含みません。\nT強は、受けるタンク本人への軽減も含めた値（2人なら低いほう）。\n受ける人は、攻撃の名前のメモに出ます。なければ、軽減の厚いタンクの値です。"
    );
    hdr[0][COL_DAMAGE]["note"] = json!("ログで一番大きかったダメージ（軽減前ではありません）");
    let mut hidden: Vec<Vec<Value>> =
        (0..HEADER_ROWS - VISIBLE_HEADER_ROWS).map(|_| (0..FIXED_COLS).map(|_| cell("", &plain)).collect()).collect();
    // 固定列の印（人が列を消したり動かしたりしたら、読むときに分かる）
    for (i, k) in FIXED_KEYS.iter().enumerate() {
        hidden[0][i] = cell(k, &plain);
    }
    let mut prev_member = "";
    for c in &t.columns {
        let first = c.member_id != prev_member;
        prev_member = &c.member_id;
        let mut head_cell = cell(
            if first { c.member_label.as_str() } else { "" },
            &Fmt { bg: Some(role_color(c.role)), fg: Some(WHITE), bold: true, center: true, ..Default::default() },
        );
        if first {
            head_cell["note"] = json!(HOW_TO_FILL);
        }
        hdr[0].push(head_cell);
        hdr[1].push(match &c.icon {
            Some(f) => formula(
                &format!("=IMAGE(\"{ICON_BASE}{f}\")"),
                json!({ "horizontalAlignment": "CENTER", "backgroundColor": rgb(role_pastel(c.role)) }),
            ),
            None => cell("", &Fmt { bg: Some(role_pastel(c.role)), ..Default::default() }),
        });
        hdr[2].push(cell(
            &c.skill_name,
            &Fmt {
                bg: Some(role_pastel(c.role)),
                size: Some(9),
                vertical_text: true,
                center: true,
                valign_bottom: true,
                ..Default::default()
            },
        ));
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
        out[COL_TIME_WAS] = number(sheet_time(row.time), json!({ "textFormat": { "foregroundColor": rgb(DIM_TEXT) } }));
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
                let takers = plan.takers(e).filter(|_| e.tankbuster && !e.raidwide);
                let taker_names = takers.as_ref().map(|t| t.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join("・"));
                let note: Vec<String> = [
                    Some(e.memo.clone()).filter(|m| !m.is_empty()),
                    e.log_summary(),
                    taker_names.filter(|_| tanks.len() > 1).map(|n| format!("受ける人: {n}")),
                ]
                .into_iter()
                .flatten()
                .collect();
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
                        &format!(
                            "=SWITCH(${tycol}{r},\"{TYPE_PHYSICAL}\",IMAGE(\"{PHYSICAL_ICON}\"),\"{TYPE_MAGIC}\",IMAGE(\"{MAGIC_ICON}\"),\"\")"
                        ),
                        icon_fmt.clone(),
                    );
                    // 区分を選び直しても計算し直せるよう、T強だけの行かどうかは区分の欄で分ける
                    let party = mitigation_formula(r, end, &first, &last, None);
                    let f = if tanks.is_empty() {
                        format!("={party}")
                    } else {
                        // 受ける人が分かれば、その中でいちばん低い値。分からなければ、いちばん高いタンク（アプリの event_coverage と同じ）
                        let known = plan.takers(e);
                        let each: Vec<String> = tanks
                            .iter()
                            .filter(|(id, _)| known.as_ref().is_none_or(|k| k.iter().any(|m| m.id == *id)))
                            .map(|tk| mitigation_formula(r, end, &first, &last, Some(*tk)))
                            .collect();
                        let pick = if known.is_some() { "MIN" } else { "MAX" };
                        format!("=IF(${}{r}=\"{TAG_TANKBUSTER}\",{pick}({}),{party})", col_name(COL_TAG), each.join(","))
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
        // 行ごと消されて戻した行に、消すときのやり方を書く（次に書くときには消える）
        if was_deleted(edits, IN_MITIGATION, &row.id) {
            mark_returned(&mut out[COL_NAME], if event.is_some() { DELETE_ATTACK } else { DELETE_FREE_ROW });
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
                && let Some(ci) = FIXED_KEYS
                    .iter()
                    .position(|f| f == key)
                    .or_else(|| t.columns.iter().position(|c| &c.key == key).map(|i| FIXED_COLS + i))
            {
                out[ci] = kept_cell(value, reason);
            }
        }
        rows.push(out);
    }
    // 読み取れなかった行を、表の下の、書かれていた場所に
    for k in kept {
        let Kept::Row { row, time_text, name, phase, cells, reason } = k else { continue };
        let mut out: Vec<Value> = (0..n_cols).map(|_| json!({})).collect();
        // 印はフェーズの欄に（ボスの攻撃の欄に書くと、時間を直したときに、その名前の攻撃として足されてしまう）
        out[COL_PHASE] = json!({ "userEnteredValue": { "stringValue": if phase.is_empty() { KEPT_ROW_LABEL } else { phase } }, "note": reason,
            "userEnteredFormat": { "backgroundColor": rgb(KEPT_BG), "wrapStrategy": "CLIP" } });
        out[COL_TIME] = json!({ "userEnteredValue": { "stringValue": time_text } });
        out[COL_NAME] = json!({ "userEnteredValue": { "stringValue": name } });
        for (key, value) in cells {
            if let Some(ci) = FIXED_KEYS.iter().position(|k| k == key) {
                out[ci] = json!({ "userEnteredValue": { "stringValue": value } });
            } else if let Some(ci) = t.columns.iter().position(|c| &c.key == key) {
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
        put_row(&mut rows, tab.place(*row), out);
    }
    tab.write(rows, reqs);
    reqs.push(attack_head_style(sheet, 0, COL_NAME));

    // 見出しの結合（固定列は縦に3行、メンバー名は横に）
    // 種類はアイコンとプルダウンの2列で1つの見出し
    for c in (1..FIXED_COLS).filter(|c| *c != COL_TYPE) {
        let c1 = if c == COL_TYPE_ICON { COL_TYPE + 1 } else { c + 1 };
        reqs.push(json!({ "mergeCells": { "range": grid_range(sheet, 0, VISIBLE_HEADER_ROWS, c, c1), "mergeType": "MERGE_ALL" } }));
    }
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
            // 使う行は濃く、効果が続く行は薄く塗る（条件付き書式。式は範囲の左上のセルを基準に書くので、
            // 対象を選ぶ列とチェックの列で式を分け、同じ種類が並ぶところごとに付ける）
            let role = t.columns[start].role;
            let mut c = c0;
            for run in t.columns[start..i].chunk_by(|a, b| a.targeted() == b.targeted()) {
                let (dark, light) = use_colors(&col_name(c), d0, end, run[0].targeted().then_some(&plan.members));
                for (at, formula, color) in [(0, dark, role_color(role)), (1, light, role_pastel(role))] {
                    reqs.push(json!({ "addConditionalFormatRule": { "index": at, "rule": {
                        "ranges": [grid_range(sheet, HEADER_ROWS, end, c, c + run.len())],
                        "booleanRule": {
                            "condition": { "type": "CUSTOM_FORMULA", "values": [{ "userEnteredValue": formula }] },
                            "format": { "backgroundColor": rgb(color) } } } } }));
                }
                c += run.len();
            }
            start = i;
        }
    }
    // 軽減が足りない攻撃（全体・T強）を赤く
    if !strong_rows.is_empty() {
        reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
            "ranges": strong_rows.iter().map(|r| grid_range(sheet, *r, r + 1, COL_MITIGATION, COL_MITIGATION + 1)).collect::<Vec<_>>(),
            "booleanRule": {
                "condition": { "type": "NUMBER_LESS", "values": [{ "userEnteredValue": raid_room_core::LOW_COVERAGE.to_string() }] },
                "format": { "backgroundColor": rgb(LOW_BG), "textFormat": { "bold": true, "foregroundColor": rgb(LOW_TEXT) } } } } } }));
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
    reqs.push(hide(sheet, "COLUMNS", COL_ID, COL_TIME_WAS + 1));
    reqs.push(hide(sheet, "ROWS", KEY_ROW, HEADER_ROWS));
    // アプリが管理する部分は、編集時に警告を出す
    reqs.push(protect(grid_range(sheet, 0, end, COL_ID, COL_TIME_WAS + 1), "行のID と書き出したときの値（アプリが管理します）"));
    reqs.push(protect(grid_range(sheet, 0, HEADER_ROWS, 0, n_cols), "見出し（アプリが管理します）"));
    // フェーズ、攻撃の名前・時間・種類・区分は直せる。ダメージ・軽減率はアプリが管理する
    reqs.push(protect(
        grid_range(sheet, HEADER_ROWS, n_rows, COL_TYPE_ICON, COL_TYPE_ICON + 1),
        "物理 / 魔法のアイコン（右の欄で選び直せます）",
    ));
    reqs.push(protect(grid_range(sheet, HEADER_ROWS, n_rows, COL_DAMAGE, FIXED_COLS), "ダメージと軽減率（アプリが管理します）"));
}

// 行ごと消されて戻した行に書く、消すときのやり方
const DELETE_ATTACK: &str = "行を戻しました。攻撃は、名前を消すと消えます";
const DELETE_FREE_ROW: &str = "行を戻しました。スキルは、チェックを外すと消えます";
const DELETE_MEMBER: &str = "行を戻しました。枠は、名前を消すと消えます";

fn was_deleted(edits: &SheetEdits, tab: &str, id: &str) -> bool {
    edits.deleted_rows.iter().any(|(t, r)| *t == tab && r == id)
}

/// 戻した行に、消すときのやり方を書く（次に書くときに消える。色は付けない: 白い字のロールの色や、攻撃の色とまぎれる）
fn mark_returned(cell: &mut Value, how: &str) {
    let note = [cell["note"].as_str(), Some(how)].into_iter().flatten().collect::<Vec<_>>().join("\n");
    cell["note"] = json!(note);
}

/// 行ごと消されて戻した行を、アプリで知らせる文（書く表にある行だけ。アプリでも消したものは戻らない）
pub(super) fn deleted_row_notes(plan: &Plan, t: &Table, edits: &SheetEdits) -> Vec<String> {
    let (mut attacks, mut free) = (Vec::new(), Vec::new());
    for r in t.rows.iter().filter(|r| was_deleted(edits, IN_MITIGATION, &r.id)) {
        match &r.kind {
            RowKind::Event(id) => attacks.push(format!("「{}」（{}）", plan.event(id).map_or("", |e| &e.name), format_time(r.time))),
            RowKind::Free => free.push(format!(" {}", format_time(r.time))),
        }
    }
    let members = plan.members.iter().filter(|m| was_deleted(edits, IN_MEMBERS, &m.id)).map(|m| format!("「{}」", m.name)).collect();
    let note = |(tab, names, how): (&str, Vec<String>, &str)| {
        let more = if names.len() > 3 { format!(" ほか {}件", names.len() - 3) } else { String::new() };
        let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join("、");
        (!names.is_empty()).then(|| format!("{tab}の{shown}{more}: {how}"))
    };
    let all = [("軽減表", attacks, DELETE_ATTACK), ("軽減表", free, DELETE_FREE_ROW), ("メンバー", members, DELETE_MEMBER)];
    all.into_iter().filter_map(note).collect()
}

fn put_row(rows: &mut Vec<Vec<Value>>, at: usize, row: Vec<Value>) {
    if rows.len() <= at {
        rows.resize(at + 1, Vec::new());
    }
    rows[at] = row;
}

/// 読み取れなかった値を、行（ID）の書かれていた欄に書き戻す（1行目が見出しのタブ）
fn put_kept_cells(row: &mut [Value], kept: &[Kept], id: &str, headers: &[&str]) {
    for k in kept {
        if let Kept::Cell { row_id, key, value, reason } = k
            && row_id == id
            && let Some(c) = headers.iter().position(|h| h == key)
        {
            row[c] = kept_cell(value, reason);
        }
    }
}

/// 読み取れなかった行（1行目が見出しのタブの、表の下。書く場所と中身）
fn kept_lines(kept: &[Kept], tab: &Tab, name: &str, headers: &[&str]) -> Vec<(usize, Vec<Value>)> {
    kept.iter()
        .filter_map(|k| match k {
            Kept::Line { row: at, tab: t, cells, reason } if *t == name => {
                let mut row = vec![json!({}); headers.len()];
                for (h, v) in cells {
                    if let Some(c) = headers.iter().position(|x| x == h) {
                        row[c] = kept_cell(v, reason);
                    }
                }
                Some((tab.place(*at), row))
            }
            _ => None,
        })
        .collect()
}

/// コメントを、タブに書く順に: 時刻の順に並べ、返信は返信先のすぐ後ろに置く
pub(super) fn comments_in_order<'a>(plan: &'a Plan, book: &SkillBook) -> Vec<&'a raid_room_core::Comment> {
    let mut roots: Vec<_> = plan.comments.iter().filter(|c| c.reply_to.is_none()).collect();
    let sort_time = |c: &&raid_room_core::Comment| crate::layout::parse_time(&comment_row(plan, book, c)[C_TIME]).unwrap_or(-1.0);
    roots.sort_by(|a, b| sort_time(a).total_cmp(&sort_time(b)));
    roots.into_iter().flat_map(|r| std::iter::once(r).chain(plan.replies_to(&r.id))).collect()
}

pub(super) fn comment_tab_requests(plan: &Plan, book: &SkillBook, tab: &mut Tab, kept: &[Kept], reqs: &mut Vec<Value>) {
    let (sheet, end) = (tab.id, tab.end);
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(WHITE), bold: true, ..Default::default() };
    let mut rows = vec![COMMENT_HEADERS.iter().chain(COMMENT_SNAP_HEADERS.iter()).map(|h| cell(h, &head)).collect::<Vec<_>>()];
    // 開いたときに選ばれるセルなので、このメモは開いた人に最初から見える
    rows[0][C_TIME]["note"] = json!("空いている行の「内容」に書くと増えます。\n攻撃のことなら、時刻（例: 1:23）も書きます。");
    rows[0][C_MEMBER]["note"] = json!("メンバーを選ぶとその人へのメモ、「全体」なら近い時刻のボスの攻撃へのコメントになります。");
    rows[0][C_BODY]["note"] = json!("内容か行を消すと、コメントも削除されます。");
    rows[0][C_REPLY]["note"] = json!("次の同期で、下の行に移ります。\n名前は、移ったあとに「書いた人」で直せます。");
    for c in comments_in_order(plan, book) {
        let r = comment_row(plan, book, c);
        let dim = Fmt { fg: Some(DIM_TEXT), ..Default::default() };
        let mut row: Vec<Value> = r.iter().map(|v| cell(v, &Fmt::default())).collect();
        for c in [C_ID, C_TARGET, C_REPLY_TO] {
            row[c] = cell(&r[c], &dim);
        }
        row[C_TIME] = cell(&r[C_TIME], &Fmt { center: true, ..Default::default() });
        for c in [C_BODY, C_REPLY] {
            row[c] = cell(&r[c], &Fmt { wrap: true, ..Default::default() });
        }
        // 書き出したときの値（非表示。読むときに比べる）
        row.extend([C_TIME, C_MEMBER, C_BODY, C_AUTHOR].map(|c| cell(&r[c], &Fmt::default())));
        put_kept_cells(&mut row, kept, &c.id, &COMMENT_HEADERS);
        rows.push(row);
    }
    for (at, row) in kept_lines(kept, tab, IN_COMMENTS, &COMMENT_HEADERS) {
        put_row(&mut rows, at, row);
    }
    tab.write(rows, reqs);
    // 「2:15」とだけ書いた返信も、時刻の数に変えられず、書いたとおりに読めるように
    reqs.extend([C_TIME, C_BODY, C_REPLY].map(|c| text_format(grid_range(sheet, 1, end, c, c + 1))));
    for (c, px) in [(C_TIME, 60), (C_MEMBER, 80), (C_TARGET, 170), (C_BODY, 380), (C_AUTHOR, 125), (C_REPLY, 260)] {
        reqs.push(col_width(sheet, c, c + 1, px));
    }
    reqs.push(fit_rows(sheet, 1, end));
    let n_cols = COMMENT_HEADERS.len() + COMMENT_SNAP_HEADERS.len();
    reqs.push(hide(sheet, "COLUMNS", C_ID, C_ID + 1));
    reqs.push(hide(sheet, "COLUMNS", C_REPLY_TO, n_cols));
    let mut names = vec![json!({ "userEnteredValue": EVERYONE })];
    names.extend(plan.members.iter().map(|m| json!({ "userEnteredValue": m.name })));
    reqs.push(json!({ "setDataValidation": { "range": grid_range(sheet, 1, end, C_MEMBER, C_MEMBER + 1),
        "rule": { "condition": { "type": "ONE_OF_LIST", "values": names }, "strict": false, "showCustomUi": true } } }));
    reqs.push(protect(grid_range(sheet, 0, end, C_ID, C_ID + 1), "コメントのID（アプリが管理します）"));
    reqs.push(protect(grid_range(sheet, 0, end, C_TARGET, C_TARGET + 1), "対象（アプリが表示します）"));
    reqs.push(protect(grid_range(sheet, 0, end, C_REPLY_TO, n_cols), "返信先のID と書き出したときの値（アプリが管理します）"));
}

/// メンバーのタブ: 1行 = 1つの枠（名前とジョブ）
pub(super) fn member_tab_requests(plan: &Plan, tab: &mut Tab, edits: &SheetEdits, reqs: &mut Vec<Value>) {
    let kept = &edits.kept;
    let (sheet, end) = (tab.id, tab.end);
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(WHITE), bold: true, center: true, ..Default::default() };
    let mut header: Vec<Value> = MEMBER_HEADERS.iter().map(|h| cell(h, &head)).collect();
    header[M_NAME]["note"] = json!(
        "名前は直せます。空いている行に名前を書くと枠が増え、名前を消すと枠が消えます（その枠のスキルとメモも消えます）。\n行の順が、軽減表の並び順になります。"
    );
    header[M_JOB]["note"] = json!(
        "ジョブを選び直すと、新しいジョブで使えないスキルは、次の同期で軽減表から外れます。\n決まっていない枠は「タンク（未定）」や「空き」を選んでください。"
    );
    let dim = Fmt { fg: Some(DIM_TEXT), ..Default::default() };
    let mut rows = vec![header];
    for (i, m) in plan.members.iter().enumerate() {
        let mut out = vec![json!({}); MEMBER_HEADERS.len()];
        out[M_ID] = cell(&m.id, &dim);
        out[M_SNAP] = cell(&member_snapshot(i, m), &dim);
        out[M_NAME] =
            cell(&m.name, &Fmt { bg: Some(role_color(m.role())), fg: Some(WHITE), bold: true, center: true, ..Default::default() });
        out[M_JOB] = cell(&m.job_label(), &Fmt { bg: Some(role_pastel(m.role())), center: true, ..Default::default() });
        put_kept_cells(&mut out, kept, &m.id, &MEMBER_HEADERS);
        if was_deleted(edits, IN_MEMBERS, &m.id) {
            mark_returned(&mut out[M_NAME], DELETE_MEMBER);
        }
        rows.push(out);
    }
    for (at, row) in kept_lines(kept, tab, IN_MEMBERS, &MEMBER_HEADERS) {
        put_row(&mut rows, at, row);
    }
    tab.write(rows, reqs);
    reqs.push(text_format(grid_range(sheet, 1, end, M_NAME, M_JOB + 1)));
    let jobs: Vec<Value> = job_choices().iter().map(|j| json!({ "userEnteredValue": j })).collect();
    reqs.push(json!({ "setDataValidation": { "range": grid_range(sheet, 1, end, M_JOB, M_JOB + 1),
        "rule": { "condition": { "type": "ONE_OF_LIST", "values": jobs }, "strict": true, "showCustomUi": true } } }));
    reqs.push(col_width(sheet, M_NAME, M_NAME + 1, 160));
    reqs.push(col_width(sheet, M_JOB, M_JOB + 1, 160));
    reqs.push(hide(sheet, "COLUMNS", M_ID, M_SNAP + 1));
    reqs.push(protect(grid_range(sheet, 0, end, M_ID, M_SNAP + 1), "枠の ID と書き出したときの値（アプリが管理します）"));
}

/// 「担当」タブの中身（[`duty_tab_requests`] で書く。人が書いたものを見分けるのにも使う）
pub(super) fn duty_cells(plan: &Plan, book: &SkillBook) -> Vec<Vec<Value>> {
    let duties = duty_rows(plan, book);
    let n_rows = duties.iter().map(|(_, r)| r.len()).max().unwrap_or(0);
    let mut grid: Vec<Vec<Value>> = vec![Vec::new(); DUTY_TABLE_HEAD + n_rows];
    let sub = Fmt { fg: Some(DIM_TEXT), size: Some(9), ..Default::default() };
    for (mid, rows) in &duties {
        let role = plan.member(mid).and_then(|m| m.role());
        let head = Fmt { bg: Some(role_color(role)), fg: Some(WHITE), bold: true, center: true, ..Default::default() };
        grid[0].push(cell(&member_label(plan, mid), &head));
        grid[0].push(cell("", &head));
        grid[0].push(cell("", &head));
        grid[1].extend(DUTY_COLUMNS.iter().map(|h| cell(h, &sub)));
        for i in 0..n_rows {
            let r = rows.get(i);
            grid[DUTY_TABLE_HEAD + i]
                .push(cell(&r.map(|r| format_time(r.time)).unwrap_or_default(), &Fmt { center: true, ..Default::default() }));
            grid[DUTY_TABLE_HEAD + i].push(cell(r.map(|r| r.skill.as_str()).unwrap_or(""), &Fmt { bold: true, ..Default::default() }));
            grid[DUTY_TABLE_HEAD + i]
                .push(cell(r.map(|r| r.attack.as_str()).unwrap_or(""), &Fmt { fg: Some(DIM_TEXT), ..Default::default() }));
        }
    }
    grid
}

/// 担当タブ: メンバーごとに「時刻・スキル・攻撃」の3列を横に並べる（読むだけ。読み込みでは使わない）。
/// 毎回作り直すので、人が付けた色やメモ（`paints`）は、同じ担当の行に付け直す
/// `grid` は案内の行と名前の列まで付けたもの（[`frame_duties`]）
pub(super) fn duty_tab_requests(plan: &Plan, mut grid: Vec<Vec<Value>>, sheet: i64, paints: &DutyPaints, reqs: &mut Vec<Value>) {
    let (n_rows, n_cols) = (grid.len(), duty_col(plan.members.len()));
    paints.put_on(&mut grid, duty_corner(ARRANGED_SINCE));
    reqs.push(write_rows(sheet, grid));
    if n_cols > DUTY_INDEX_COLS {
        reqs.push(json!({ "mergeCells": { "range": grid_range(sheet, 0, 1, DUTY_INDEX_COLS, n_cols), "mergeType": "MERGE_ALL" } }));
    }
    reqs.push(col_width(sheet, 0, DUTY_INDEX_COLS, 136));
    for c in (0..plan.members.len()).map(duty_col) {
        reqs.push(json!({ "mergeCells": { "range": grid_range(sheet, 1, 2, c, c + DUTY_WIDTH), "mergeType": "MERGE_ALL" } }));
        reqs.push(col_width(sheet, c, c + 1, 52));
        // 最長のスキル名（「エウクラシア・プログノシスII」など）が切れない幅
        reqs.push(col_width(sheet, c + 1, c + 2, 200));
        reqs.push(col_width(sheet, c + 2, c + 3, 170));
        reqs.push(json!({ "updateBorders": {
            "range": grid_range(sheet, 1, n_rows, c, c + DUTY_WIDTH),
            "left": { "style": "SOLID_MEDIUM", "color": rgb(0x9aa3b2) } } }));
    }
    reqs.push(text_format(grid_range(sheet, DUTY_HEAD_ROWS, n_rows, 0, n_cols)));
    reqs.push(protect(json!({ "sheetId": sheet }), "アプリが作る一覧です（編集は「軽減表」タブで）"));
}

// ─── 正本タブ ───

/// 正本タブを書く（中身を作り直す。非表示・保護つき）。値はすべて書式なしテキスト
pub(super) fn canon_tab_requests(existing: Option<&Value>, title: &str, tab: &RawTab, next_id: &mut i64, reqs: &mut Vec<Value>) {
    let grid = tab.to_grid();
    let cols = grid.iter().map(Vec::len).max().unwrap_or(1);
    let id =
        prepare_tab(existing, &TabSpec { title, rows: grid.len() + 1, cols, frozen_rows: 1, frozen_cols: 0, hidden: true }, next_id, reqs);
    reqs.push(text_format(grid_range(id, 0, grid.len() + 1, 0, cols)));
    let plain = Fmt::default();
    let rows: Vec<Vec<Value>> = grid.iter().map(|r| r.iter().map(|v| cell(v, &plain)).collect()).collect();
    reqs.push(write_rows(id, rows));
    reqs.push(protect(json!({ "sheetId": id }), "アプリのデータ（編集しないでください。直すのは表示用のタブで）"));
}

/// 「日程」タブの中身（docs/specs/schedule.md の 4）
pub(super) fn schedule_tab_requests(
    schedule: &Schedule,
    members: &[String],
    tab: &mut Tab,
    kept: &[Kept],
    today: &str,
    reqs: &mut Vec<Value>,
) {
    // 古い練習日の行は隠す。読めない値を書いた行は、直してもらえるように出しておく
    let unread = |id: &str| kept.iter().any(|k| matches!(k, Kept::Cell { row_id, .. } if row_id == id));
    let old = schedule.sessions.iter().take(schedule.folded(today)).enumerate();
    let hidden: Vec<usize> = old.filter(|(_, s)| !unread(&s.id)).map(|(i, _)| i + 1).collect();
    let (sheet, end) = (tab.id, tab.end);
    let head = Fmt { bg: Some(HEAD_BG), fg: Some(WHITE), bold: true, center: true, ..Default::default() };
    let mut header: Vec<Value> = SCHEDULE_HEADERS.iter().map(|h| cell(h, &head)).chain(members.iter().map(|m| cell(m, &head))).collect();
    let folded = if hidden.is_empty() {
        ""
    } else {
        "\n古い練習日は隠れています。左の行番号のあいだの矢印で出せます。"
    };
    header[S_DATE]["note"] = json!(format!("出欠は、自分の名前の列で選びます。{folded}"));
    header[S_MEMO]["note"] = json!("練習日は、空いている行に日付（例: 1/8）を書くと増えます。日付を消すと、その練習日も消えます。");
    header[S_START]["note"] = json!("21:00 のように書きます");
    header[S_COUNT]["note"] = json!("○ の人数");
    if let Some(first) = header.get_mut(SCHEDULE_HEADERS.len()) {
        first["note"] = json!(
            "○ 参加 / △ 未定・遅れる / × 不参加。\n印のあとに一言を書けます（例: △ 30分遅れ）。\n名前のない人（野良・助っ人）は、右の空いた列の1行目に名前を書いて答えてもらえます。"
        );
    }
    let last = col_name(SCHEDULE_HEADERS.len() + members.len().max(1) - 1);
    let first_member = col_name(SCHEDULE_HEADERS.len());
    let date_col = col_name(S_DATE);
    let mut rows = vec![header];
    let headers: Vec<&str> = SCHEDULE_HEADERS.iter().copied().chain(members.iter().map(String::as_str)).collect();
    let lines: std::collections::HashMap<usize, Vec<Value>> = kept_lines(kept, tab, IN_SCHEDULE, &headers).into_iter().collect();
    for i in 0..end - 1 {
        let r = i + 2;
        let mut out: Vec<Value> = (0..SCHEDULE_HEADERS.len() + members.len()).map(|_| json!({})).collect();
        out[S_WEEKDAY] = formula(
            &format!("=IF(${date_col}{r}=\"\",\"\",CHOOSE(WEEKDAY(${date_col}{r}),\"日\",\"月\",\"火\",\"水\",\"木\",\"金\",\"土\"))"),
            json!({ "horizontalAlignment": "CENTER" }),
        );
        out[S_COUNT] = formula(
            &format!("=IF(${date_col}{r}=\"\",\"\",COUNTIF({first_member}{r}:{last}{r},\"○*\"))"),
            json!({ "horizontalAlignment": "CENTER" }),
        );
        if let Some(s) = schedule.sessions.get(i) {
            out[S_ID] = cell(&s.id, &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
            out[S_SNAP] = cell(&snapshot(s), &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
            if let Some(serial) = raid_room_core::schedule::serial_from_date(&s.date) {
                out[S_DATE] =
                    number(serial, json!({ "numberFormat": { "type": "DATE", "pattern": "yyyy/m/d" }, "horizontalAlignment": "CENTER" }));
            }
            out[S_START] = cell(&s.start, &Fmt { center: true, ..Default::default() });
            out[S_END] = cell(&s.end, &Fmt { center: true, ..Default::default() });
            out[S_MEMO] = cell(&s.memo, &Fmt { wrap: true, ..Default::default() });
            for (j, m) in members.iter().enumerate() {
                out[SCHEDULE_HEADERS.len() + j] =
                    cell(&s.replies.get(m).map(reply_text).unwrap_or_default(), &Fmt { center: true, ..Default::default() });
            }
            put_kept_cells(&mut out, kept, &s.id, &headers);
        } else if let Some(line) = lines.get(&(i + 1)) {
            for (c, v) in line.iter().enumerate().filter(|(_, v)| v.get("userEnteredValue").is_some()) {
                out[c] = v.clone();
            }
        }
        rows.push(out);
    }
    tab.write(rows, reqs);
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
        for (mark, color) in [("○", role_pastel(Some(Role::Healer))), ("△", RAIDWIDE_BG), ("×", role_pastel(Some(Role::Melee)))] {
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
            "format": { "backgroundColor": rgb(role_pastel(Some(Role::Tank))), "textFormat": { "bold": true } } } } } }));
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
    hide_rows(sheet, (1, end), &hidden, reqs);
    reqs.push(protect(grid_range(sheet, 0, end, S_ID, S_SNAP + 1), "練習日の ID と書き出したときの値（アプリが管理します）"));
    reqs.push(protect(grid_range(sheet, 0, end, S_WEEKDAY, S_WEEKDAY + 1), "曜日（日付から計算します）"));
    reqs.push(protect(grid_range(sheet, 0, end, S_COUNT, S_COUNT + 1), "参加の人数（計算します）"));
}
