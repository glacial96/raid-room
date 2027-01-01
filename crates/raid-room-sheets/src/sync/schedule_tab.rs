//! 「日程」タブの中身を、書き込みの要求にする（docs/specs/schedule.md の 4）。通信はしない。

use raid_room_core::job::Role;
use raid_room_core::{Attend, Schedule};
use serde_json::{Value, json};

use super::align::Tab;
use super::request::*;
use super::tabs::{kept_lines, put_kept_cells};
use crate::layout::{IN_SCHEDULE, Kept};
use crate::schedule_view::{S_COUNT, S_DATE, S_END, S_ID, S_MEMO, S_SNAP, S_START, S_WEEKDAY, SCHEDULE_HEADERS, reply_text, snapshot};

const UNANSWERED: &str = "未回答";

/// 「参加」の式: ○ の人数。今日からの練習日で、まだ答えていない人がいれば「6（未回答 2）」。
/// `date` は日付のセル、`all` は出欠の列、`asked` はそのうち部屋のメンバーの列。
/// 読めない書き込みは答えになっていないので、アプリと同じく、まだ答えていないほうに数える
fn count_formula(date: &str, all: &str, asked: &str) -> String {
    let count = |range: &str, a: Attend| format!("COUNTIF({range},\"{}*\")", a.mark());
    let yes = count(all, Attend::Yes);
    let answered = [Attend::Yes, Attend::Maybe, Attend::No].map(|a| count(asked, a)).join("-");
    let left = format!("(COLUMNS({asked})-{answered})");
    format!("=IF({date}=\"\",\"\",IF(AND({date}>=TODAY(),{left}>0),{yes}&\"（{UNANSWERED} \"&{left}&\"）\",{yes}))")
}

/// 「日程」タブの中身（docs/specs/schedule.md の 4）。`members` は出欠の列で、先頭の `asked` 人が部屋のメンバー（あとは助っ人）
pub(super) fn schedule_tab_requests(
    schedule: &Schedule,
    (members, asked): (&[String], usize),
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
    let folded = if hidden.is_empty() { "" } else { "\n古い日は行番号の矢印で出せます" };
    // シートを開いただけで出て、下の行にかぶるので、短くしておく
    header[S_DATE]["note"] = json!(format!("出欠は自分の列で選びます{folded}"));
    header[S_MEMO]["note"] = json!("練習日は、空いている行に日付（例: 1/8）を書くと増えます。日付を消すと、その練習日も消えます。");
    header[S_START]["note"] = json!("21:00 のように書きます");
    header[S_COUNT]["note"] = json!("○ の人数");
    if let Some(first) = header.get_mut(SCHEDULE_HEADERS.len()) {
        first["note"] = json!(
            "○ 参加 / △ 未定・遅れる / × 不参加。\n印のあとに一言を書けます（例: △ 30分遅れ）。\n名前のない人（助っ人など）は、右の空いた列の1行目に名前を書いて答えてもらえます。"
        );
    }
    let last = col_name(SCHEDULE_HEADERS.len() + members.len().max(1) - 1);
    let first_member = col_name(SCHEDULE_HEADERS.len());
    // メンバーを決めていない部屋では、答えに出てくる名前の全員に聞いているとみる
    let last_asked = if asked == 0 { last.clone() } else { col_name(SCHEDULE_HEADERS.len() + asked - 1) };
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
        // 未回答の数があってもなくても ○ の人数の位置がそろうように、左に寄せる
        out[S_COUNT] = formula(
            &count_formula(
                &format!("${date_col}{r}"),
                &format!("{first_member}{r}:{last}{r}"),
                &format!("{first_member}{r}:{last_asked}{r}"),
            ),
            json!({ "horizontalAlignment": "LEFT" }),
        );
        if let Some(s) = schedule.sessions.get(i) {
            out[S_ID] = cell(&s.id, &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
            out[S_SNAP] = cell(&snapshot(s, kept), &Fmt { fg: Some(DIM_TEXT), ..Default::default() });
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
    // まだ答えていない人がいる人数に色を付け、次の練習日の行を目立たせ、過ぎた日は薄く。
    // 1つのセルに効くのは先頭に近い書式だけなので、両方に当たるセルには、両方を合わせた書式を先に置く
    let d = format!("${date_col}2");
    let next = format!("{d}<>\"\",{d}>=TODAY(),{d}=MINIFS(${date_col}$2:${date_col}${end},${date_col}$2:${date_col}${end},\">=\"&TODAY())");
    let waiting = format!("ISNUMBER(SEARCH(\"{UNANSWERED}\",${}2))", col_name(S_COUNT));
    let next_bg = rgb(role_pastel(Some(Role::Tank)));
    for (cols, when, format) in [
        (S_COUNT..S_COUNT + 1, waiting.clone(), json!({ "textFormat": { "foregroundColor": rgb(WAITING_TEXT) } })),
        (S_DATE..S_COUNT + 1, format!("AND({next})"), json!({ "backgroundColor": next_bg, "textFormat": { "bold": true } })),
        (
            S_COUNT..S_COUNT + 1,
            format!("AND({next},{waiting})"),
            json!({ "backgroundColor": next_bg, "textFormat": { "bold": true, "foregroundColor": rgb(WAITING_TEXT) } }),
        ),
    ] {
        reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
            "ranges": [grid_range(sheet, 1, end, cols.start, cols.end)],
            "booleanRule": { "condition": { "type": "CUSTOM_FORMULA", "values": [{ "userEnteredValue": format!("={when}") }] },
                "format": format } } } }));
    }
    reqs.push(json!({ "addConditionalFormatRule": { "index": 0, "rule": {
        "ranges": [grid_range(sheet, 1, end, 0, ncols)],
        "booleanRule": { "condition": { "type": "CUSTOM_FORMULA", "values": [{ "userEnteredValue": format!("=AND({d}<>\"\",{d}<TODAY())") }] },
            "format": { "textFormat": { "foregroundColor": rgb(DIM_TEXT) } } } } } }));
    reqs.push(col_width(sheet, S_DATE, S_DATE + 1, 90));
    reqs.push(col_width(sheet, S_WEEKDAY, S_WEEKDAY + 1, 40));
    reqs.push(col_width(sheet, S_START, S_END + 1, 56));
    reqs.push(col_width(sheet, S_MEMO, S_MEMO + 1, 200));
    reqs.push(col_width(sheet, S_COUNT, S_COUNT + 1, 110));
    reqs.push(col_width(sheet, SCHEDULE_HEADERS.len(), ncols.max(SCHEDULE_HEADERS.len() + 1), 88));
    reqs.push(hide(sheet, "COLUMNS", S_ID, S_SNAP + 1));
    hide_rows(sheet, (1, end), &hidden, reqs);
    reqs.push(protect(grid_range(sheet, 0, end, S_ID, S_SNAP + 1), "練習日の ID と書き出したときの値（アプリが管理します）"));
    reqs.push(protect(grid_range(sheet, 0, end, S_WEEKDAY, S_WEEKDAY + 1), "曜日（日付から計算します）"));
    reqs.push(protect(grid_range(sheet, 0, end, S_COUNT, S_COUNT + 1), "参加の人数（計算します）"));
}
