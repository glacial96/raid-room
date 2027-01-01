//! 「日程」タブ（部屋に1つ。docs/specs/schedule.md）。行 ＝ 練習日、列 ＝ メンバー、セル ＝ ○ / △ / ×（あとに一言を書ける）。
//!
//! 人の編集は、軽減表と同じく「書き出したときの値」（隠し列の JSON）と今の値を比べて取り出す。

use std::collections::BTreeMap;

use raid_room_core::schedule::{
    clock_from_fraction, date_from_serial, day_label, next_year_if_long_past, parse_clock, read_date, serial_from_date,
};
use raid_room_core::{Attend, Reply, Schedule};
use serde::{Deserialize, Serialize};

use crate::layout::{
    Block, Columns, Grid, IN_SCHEDULE, Kept, Line, Notice, Restored, SheetEdits, block_notice, cell_str, dropped_names, kept_line, rehomed,
    unsort_blocks, whose,
};

/// 固定の列（1行目の見出し）。メンバーの列はこのあと
pub const SCHEDULE_HEADERS: [&str; 8] = ["ID", "書き出し", "日付", "曜日", "開始", "終了", "メモ", "参加"];
pub const S_ID: usize = 0;
pub const S_SNAP: usize = 1;
pub const S_DATE: usize = 2;
pub const S_WEEKDAY: usize = 3;
pub const S_START: usize = 4;
pub const S_END: usize = 5;
pub const S_MEMO: usize = 6;
pub const S_COUNT: usize = 7;
/// 部屋のタブの印に使う、プランの ID の代わり
pub const ROOM: &str = "_room";

/// 行ごとの「書き出したときの値」
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSnap {
    #[serde(rename = "d")]
    pub date: String,
    #[serde(rename = "s", default)]
    pub start: String,
    #[serde(rename = "e", default)]
    pub end: String,
    #[serde(rename = "m", default)]
    pub memo: String,
    /// メンバーの名前 → 書いた値（「○」「△ 遅れる」）
    #[serde(rename = "a", default)]
    pub replies: BTreeMap<String, String>,
    /// メンバーの名前 → 残してある読めない出欠。次の同期で、新しく書かれたものと見分ける。
    /// `replies` に混ぜると、この欄を知らない前の版が「変わっていない」と読み、字を消してしまう
    #[serde(rename = "u", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unread: BTreeMap<String, String>,
}

/// 答えのセルの値（「○」「△ 遅れます」）
pub fn reply_text(r: &Reply) -> String {
    if r.note.is_empty() { r.status.mark().to_string() } else { format!("{} {}", r.status.mark(), r.note) }
}

/// 答えのセルを読む。空なら Some(None)、読めなければ None。
/// 英字の o・x は、あとに英字があれば印とみなさない（「OFF」「O.K.」「X'mas」が参加・不参加になり、文字も欠けるため）
pub fn parse_reply(s: &str) -> Option<Option<Reply>> {
    let s = s.trim();
    let Some(first) = s.chars().next() else { return Some(None) };
    let status = Attend::from_mark(&first.to_string())?;
    let rest = &s[first.len_utf8()..];
    if first.is_ascii_alphabetic() && rest.contains(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(Some(Reply { status, note: rest.trim().to_string() }))
}

/// 列の見出しに使うメンバー: 部屋のメンバーの名前と、答えにだけ出てくる名前
pub fn columns(schedule: &Schedule, members: &[String]) -> Vec<String> {
    let mut out: Vec<String> = members.to_vec();
    for s in &schedule.sessions {
        for name in s.replies.keys() {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
    }
    out
}

/// 練習日の「書き出したときの値」。`kept` は残してある読めない出欠
pub fn snapshot(s: &raid_room_core::Session, kept: &[Kept]) -> String {
    let snap = SessionSnap {
        date: s.date.clone(),
        start: s.start.clone(),
        end: s.end.clone(),
        memo: s.memo.clone(),
        replies: s.replies.iter().map(|(k, r)| (k.clone(), reply_text(r))).collect(),
        unread: kept
            .iter()
            .filter_map(unread_reply)
            .filter(|(_, id, ..)| *id == s.id)
            .map(|(_, _, name, value)| (name.to_string(), value.to_string()))
            .collect(),
    };
    serde_json::to_string(&snap).unwrap_or_default()
}

/// 日付のセル（シートの日付の数か、「2027/1/8」「1/8」の文字。年がなければ `today` に近い日）
fn date_value(v: Option<&serde_json::Value>, today: &str) -> Option<String> {
    match v? {
        serde_json::Value::Number(n) => n.as_f64().map(date_from_serial),
        v => read_date(&cell_str(v), today),
    }
}

/// 時刻のセル（「21:00」の文字か、シートの時刻の数）。空は Some("")、読めなければ None
fn clock_value(v: Option<&serde_json::Value>) -> Option<String> {
    match v {
        None | Some(serde_json::Value::Null) => Some(String::new()),
        Some(serde_json::Value::Number(n)) => n.as_f64().map(clock_from_fraction),
        Some(v) => {
            let t = cell_str(v);
            if t.is_empty() { Some(String::new()) } else { parse_clock(&t) }
        }
    }
}

/// 一部の列だけが並べ替えられていたら、元に戻した表と、その知らせ。`fixed` は日付・開始・終了・メモの列
fn unsort_schedule(
    grid: &Grid,
    lines: &[Line],
    fixed: [usize; 4],
    members: &[(usize, String)],
) -> Result<Option<(Restored, Notice)>, String> {
    let at: Vec<Option<usize>> = fixed.into_iter().chain(members.iter().map(|m| m.0)).map(Some).collect();
    let written = |r: usize, k: usize| lines[r].was.as_ref().map(|w| w[k].clone()).into();
    let odd = |r: usize, k: usize| {
        let now = &lines[r].now[k];
        match k {
            0 => !now.is_empty() && serial_from_date(now).is_none(),
            1 | 2 => !now.is_empty() && parse_clock(now).is_none(),
            3 => false,
            _ => parse_reply(now).is_none(),
        }
    };
    // どの日も同じ向きに動いたのは、並べ替えではなく、練習日を延ばした（早めた）もの
    let shifted = |rows: &[usize]| {
        let days = |r: &usize| Some(serial_from_date(&lines[*r].now[0])? - serial_from_date(&lines[*r].was.as_ref()?[0])?);
        let days: Vec<f64> = rows.iter().filter_map(days).collect();
        days.iter().all(|d| *d >= 0.0) || days.iter().all(|d| *d <= 0.0)
    };
    let columns = Columns { at: &at, free: &[], written: &written, odd: &odd };
    let rule = Block { name: 0, alone: 1, lone: &[], shifted: &shifted };
    let Some(x) = unsort_blocks(grid, lines, &columns, &rule)? else { return Ok(None) };
    // アプリの日程と同じ「1/8（金）」。開始の時刻は、並べ替えた表ではほかの日のもののことがある
    let row = |r: usize| day_label(&lines[r].now[0]);
    let item = |r: usize, k: usize| {
        let now = &lines[r].now[k];
        match k.checked_sub(4).map(|m| &members[m].1) {
            Some(name) if now.is_empty() => format!("{name}（消した）"),
            // 名前と印のあいだで折り返さない
            Some(name) => format!("{name}\u{a0}{now}"),
            None if k == 0 => format!("日付「{}」", day_label(now)),
            None => format!("{}「{now}」", ["日付", "開始", "終了", "メモ"][k]),
        }
    };
    let dropped: Vec<String> = dropped_names(&x, lines, &rule, fixed[0]).iter().map(|d| day_label(d)).collect();
    let notice = block_notice(("日程", "練習日"), "「日付」から右", &x.unclear, &dropped, row, item);
    Ok(Some((x, notice)))
}

const UNREAD_REPLY: &str = "出欠が読めないので、まだ答えていないことにしています。○・△・× のどれかで始めてください（例: △ 30分遅れ）";

/// 残してある読めない出欠なら、書かれていた行・練習日の ID・名前・書かれた字
fn unread_reply(k: &Kept) -> Option<(Option<usize>, &str, &str, &str)> {
    match k {
        Kept::Cell { tab: IN_SCHEDULE, row, row_id, key, value, .. } if !SCHEDULE_HEADERS.contains(&key.as_str()) => {
            Some((*row, row_id, key, value))
        }
        _ => None,
    }
}

/// 前の同期でも残した、読めない出欠のある列
pub(crate) fn held_columns(edits: &SheetEdits) -> Vec<String> {
    let new = |id: &str, name: &str| edits.new_unread.iter().any(|(i, n)| i == id && n == name);
    edits.kept.iter().filter_map(unread_reply).filter(|(_, id, name, _)| !new(id, name)).map(|x| x.2.to_string()).collect()
}

/// 読めない出欠を、アプリの変更と合わせたあとの日程に照らして、残すか決めて知らせる。
/// 答えがあるところ（読めないと知らせたあとに、アプリで答えた）は、その答えをシートに書く。読めない書き込みを残すと、次の同期でその答えを消してしまう
pub(crate) fn settle_unread_replies(edits: &mut SheetEdits, schedule: &Schedule) {
    let SheetEdits { kept, warnings, .. } = edits;
    kept.retain(|k| {
        let Some((row, id, name, value)) = unread_reply(k) else { return true };
        let answer = schedule.get(id).and_then(|s| s.replies.get(name));
        let result = match answer {
            Some(r) => format!("アプリで答えた「{}」にしました", reply_text(r)),
            None => "まだ答えていないことにしました（○・△・× のどれかで始めてください）".into(),
        };
        let text = format!("{name} の出欠「{value}」が読めないので、{result}");
        warnings.push(match row {
            Some(r) => Notice::row(IN_SCHEDULE, r, text),
            None => Notice::tab(IN_SCHEDULE, text),
        });
        answer.is_none()
    });
}

/// 「日程」タブの人の編集を、正本の日程に当てる（docs/specs/schedule.md）。
///
/// - ID のある行: 隠し列（書き出したときの値）と比べて、直したところだけ当てる。日付を消したら、その練習日を消す
/// - ID のない行と、行ごとコピーして日付か開始を直した行: 日付があれば新しい練習日（同じ日付・開始の練習日がもうあれば足さない）
/// - 正本にあるのに、タブから行ごと消えた練習日: 消す
///
/// 列は1行目の見出しで探す。見つからなければ Err（理由）。`id_salt` は新しい練習日の ID に付ける文字列、
/// `today` は今日の日付（年のない日付を読むのに使う）
pub fn apply_schedule_edits(schedule: &mut Schedule, grid: &Grid, id_salt: &str, today: &str) -> Result<SheetEdits, String> {
    let mut out = SheetEdits::default();
    let head: Vec<String> = grid.first().map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
    let find = |h: &str| head.iter().position(|x| x == h);
    let fixed: Option<Vec<usize>> = [S_ID, S_SNAP, S_DATE, S_START, S_END, S_MEMO].iter().map(|i| find(SCHEDULE_HEADERS[*i])).collect();
    let Some(c) = fixed else {
        return Err("日程のタブの見出しが見つかりません".into());
    };
    let (c_id, c_snap, c_date, c_start, c_end, c_memo) = (c[0], c[1], c[2], c[3], c[4], c[5]);
    // メンバーの列: 固定の列より右で、見出しのある列
    let member_cols: Vec<(usize, String)> = head
        .iter()
        .enumerate()
        .filter(|(i, h)| !h.is_empty() && !SCHEDULE_HEADERS.contains(&h.as_str()) && *i > c_memo)
        .map(|(i, h)| (i, h.clone()))
        .collect();
    let get = |row: &Vec<serde_json::Value>, i: usize| row.get(i).map(cell_str).unwrap_or_default();
    let date_of = |row: &Vec<serde_json::Value>| date_value(row.get(c_date), today);
    // 年を書かなかったためにシートが過ぎた日にしたものは、次の年にして知らせる
    let with_year = |row: usize, d: String, notes: &mut Vec<Notice>| match next_year_if_long_past(&d, today) {
        Some(next) => {
            notes.push(Notice::row(
                IN_SCHEDULE,
                row,
                format!("{} は過ぎた日なので、{} にしました", d.replace('-', "/"), next.replace('-', "/")),
            ));
            next
        }
        None => d,
    };
    // 読み取れなかった書き込みは、消さずに残す（docs/specs/sheet-sync.md の 5.6）。曜日と人数はアプリが計算する列
    let app_cols = [S_ID, S_SNAP, S_WEEKDAY, S_COUNT].map(|i| SCHEDULE_HEADERS[i]);
    let keep = |ri: usize, row: &Vec<serde_json::Value>, reason: &str| kept_line(IN_SCHEDULE, &head, ri, row, &app_cols, reason);
    // 日付も写すと、次の同期で同じ練習日が増えてしまう
    let keep_undated = |ri: usize, row: &Vec<serde_json::Value>, reason: &str| {
        let skip: Vec<&str> = app_cols.into_iter().chain([SCHEDULE_HEADERS[S_DATE]]).collect();
        kept_line(IN_SCHEDULE, &head, ri, row, &skip, reason)
    };
    let keep_cell = |row: usize, id: &str, header: &str, value: String, reason: &str| Kept::Cell {
        tab: IN_SCHEDULE,
        row: Some(row),
        row_id: id.to_string(),
        key: header.to_string(),
        value,
        reason: reason.to_string(),
    };
    let mut seen = std::collections::HashSet::new();
    let snap_of = |row: &Vec<serde_json::Value>| serde_json::from_str::<SessionSnap>(&get(row, c_snap)).ok();
    let moved = |row: &Vec<serde_json::Value>, snap: &SessionSnap| {
        [date_of(row).as_ref() != Some(&snap.date), clock_value(row.get(c_start)).as_ref() != Some(&snap.start)]
    };
    let trace = |row: &Vec<serde_json::Value>| {
        let clock = |c: usize| clock_value(row.get(c)).unwrap_or_else(|| get(row, c));
        let mut now = vec![date_of(row).unwrap_or_else(|| get(row, c_date)), clock(c_start), clock(c_end), get(row, c_memo)];
        now.extend(member_cols.iter().map(|(c, _)| get(row, *c)));
        let was = snap_of(row).map(|s| {
            let replies = member_cols.iter().map(|(_, name)| s.replies.get(name).cloned().unwrap_or_default()).collect::<Vec<_>>();
            [s.date, s.start, s.end, s.memo].into_iter().chain(replies).collect()
        });
        Line { id: get(row, c_id), now, was }
    };
    let trace_all =
        |grid: &Grid| -> Vec<Line> { grid.iter().enumerate().map(|(r, x)| if r == 0 { Line::default() } else { trace(x) }).collect() };
    let restored = unsort_schedule(grid, &trace_all(grid), [c_date, c_start, c_end, c_memo], &member_cols)?;
    let grid = match &restored {
        Some((x, notice)) => {
            out.warnings.push(notice.clone());
            out.unsorted.insert(IN_SCHEDULE, x.unsorted.clone());
            &x.grid
        }
        None => grid,
    };
    let lines = trace_all(grid);
    // 中身がどの練習日のものか（並べ替えとコピー）
    let owners = whose(&lines, 2);
    out.adopted.extend(rehomed(&lines, &owners).map(|(r, id)| (IN_SCHEDULE, r, id)));
    let mut adds = Vec::new();
    // 日付を書いた・直した行と、その練習日
    let mut dated: Vec<(usize, String)> = Vec::new();
    for (ri, row) in grid.iter().enumerate().skip(1) {
        let owner = owners[ri];
        let mut id = owner.from.map(|j| lines[j].id.clone()).unwrap_or_default();
        let snap = owner.from.and_then(|j| snap_of(&grid[j]));
        let date = date_of(row);
        let date_text = get(row, c_date);
        if owner.copy {
            if !snap.as_ref().is_some_and(|snap| moved(row, snap).contains(&true)) {
                out.warnings.push(Notice::row(
                    IN_SCHEDULE,
                    ri,
                    "同じ練習日が2行あります。日付も開始も元の行と同じなので、追加しませんでした",
                ));
                let was = date.clone().unwrap_or(date_text);
                out.kept.extend(keep_undated(
                    ri,
                    row,
                    &format!("元の行と同じなので、追加していません（元の日付 {was}）。別の練習日なら、日付を書いてください"),
                ));
                continue;
            }
            // コピーして日付か開始を直した行は、新しい練習日
            id.clear();
        }
        if id.is_empty() {
            if date_text.is_empty() {
                // 書きかけの行（日付がまだない）。消さずに残す
                out.kept.extend(keep(ri, row, "日付がないので、追加していません。2027/1/8 のように書いてください"));
                continue;
            }
            match date {
                Some(d) => adds.push((ri, with_year(ri, d, &mut out.notes), row.clone())),
                None => {
                    out.warnings.push(Notice::row(
                        IN_SCHEDULE,
                        ri,
                        "日付が読めないので、追加しませんでした（2027/1/8 のように書いてください）",
                    ));
                    out.kept.extend(keep(ri, row, "日付が読めないので、追加していません。2027/1/8 のように書いてください"));
                }
            }
            continue;
        }
        seen.insert(id.clone());
        let Some(snap) = snap else {
            out.warnings.push(Notice::row(IN_SCHEDULE, ri, "この行は読めないので、取り込んでいません"));
            out.kept.extend(keep_undated(ri, row, "読めなかった行です。直したところがあれば、元の行に書いてください"));
            continue;
        };
        if schedule.get(&id).is_none() {
            continue; // ほかで消された
        }
        if date_text.is_empty() {
            schedule.remove(&id);
            out.removed += 1;
            continue;
        }
        let mut changed = false;
        let Some(s) = schedule.get_mut(&id) else { continue };
        match date {
            Some(d) if d != snap.date => {
                let d = with_year(ri, d, &mut out.notes);
                changed = s.date != d;
                s.date = d;
                dated.push((ri, id.clone()));
            }
            Some(_) => {}
            None => {
                out.warnings.push(Notice::row(IN_SCHEDULE, ri, "日付が読めないので、日付は変えませんでした"));
                out.kept.push(keep_cell(
                    ri,
                    &id,
                    SCHEDULE_HEADERS[S_DATE],
                    date_text,
                    "日付が読めないので、変えませんでした。2027/1/8 のように書いてください",
                ));
            }
        }
        for (col, was, field) in [(c_start, &snap.start, 0), (c_end, &snap.end, 1)] {
            match clock_value(row.get(col)) {
                Some(t) if t != *was => {
                    let target = if field == 0 { &mut s.start } else { &mut s.end };
                    if *target != t {
                        *target = t;
                        changed = true;
                    }
                }
                Some(_) => {}
                None => {
                    out.warnings.push(Notice::row(IN_SCHEDULE, ri, "時刻が読めないので変えませんでした（21:00 のように書いてください）"));
                    let header = SCHEDULE_HEADERS[if field == 0 { S_START } else { S_END }];
                    out.kept.push(keep_cell(
                        ri,
                        &id,
                        header,
                        get(row, col),
                        "時刻が読めないので、変えませんでした。21:00 のように書いてください",
                    ));
                }
            }
        }
        let memo = get(row, c_memo);
        if memo != snap.memo && memo != s.memo {
            s.memo = memo;
            changed = true;
        }
        for (col, name) in &member_cols {
            let now = get(row, *col);
            let was = snap.replies.get(name).cloned().unwrap_or_default();
            if now == was {
                continue;
            }
            match parse_reply(&now) {
                Some(r) => {
                    if s.replies.get(name) != r.as_ref() {
                        match r {
                            Some(r) => s.replies.insert(name.clone(), r),
                            None => s.replies.remove(name),
                        };
                        changed = true;
                    }
                }
                None => {
                    // 前の答えは書き換えられて、もうない。残すと、来られない人がいても全員そろう日に見える
                    changed |= s.replies.remove(name).is_some();
                    if snap.unread.get(name) != Some(&now) {
                        out.new_unread.push((id.clone(), name.clone()));
                    }
                    out.kept.push(keep_cell(ri, &id, name, now, UNREAD_REPLY));
                }
            }
        }
        if changed {
            out.changed += 1;
        }
    }
    // 行ごと消した練習日
    let gone: Vec<String> = schedule.sessions.iter().filter(|s| !seen.contains(&s.id)).map(|s| s.id.clone()).collect();
    for id in gone {
        schedule.remove(&id);
        out.removed += 1;
    }
    for (ri, date, row) in adds {
        let start = clock_value(row.get(c_start)).unwrap_or_default();
        if schedule.sessions.iter().any(|s| s.date == date && s.start == start) {
            out.warnings.push(Notice::row(
                IN_SCHEDULE,
                ri,
                format!("{date} の練習日は、同じ日付・開始の練習日がもうあるので、追加しませんでした"),
            ));
            out.kept.extend(keep_undated(
                ri,
                &row,
                &format!("{date} の同じ時刻の練習日がもうあるので、追加していません。出欠はその行に書いてください"),
            ));
            continue;
        }
        let end = clock_value(row.get(c_end)).unwrap_or_default();
        let id = schedule.add(&date, &start, &end, id_salt);
        out.adopted.push((IN_SCHEDULE, ri, id.clone()));
        dated.push((ri, id.clone()));
        for (col, header) in [(c_start, S_START), (c_end, S_END)] {
            if clock_value(row.get(col)).is_none() {
                out.warnings.push(Notice::row(
                    IN_SCHEDULE,
                    ri,
                    format!("{date} の練習日は、時刻が読めないので、時刻なしで足しました（21:00 のように書いてください）"),
                ));
                out.kept.push(keep_cell(
                    ri,
                    &id,
                    SCHEDULE_HEADERS[header],
                    get(&row, col),
                    "時刻が読めませんでした。21:00 のように書いてください",
                ));
            }
        }
        if let Some(s) = schedule.get_mut(&id) {
            s.memo = get(&row, c_memo);
            for (col, name) in &member_cols {
                let answer = get(&row, *col);
                match parse_reply(&answer) {
                    Some(Some(r)) => {
                        s.replies.insert(name.clone(), r);
                    }
                    Some(None) => {}
                    None => out.kept.push(keep_cell(ri, &id, name, answer, UNREAD_REPLY)),
                }
            }
        }
        out.added += 1;
    }
    schedule.sort();
    // 書いた行が隠れると、消えたように見える（日付の書き間違いにも、ここで気づける）
    let old = &schedule.sessions[..schedule.folded(today)];
    let hidden: Vec<(usize, &str)> =
        dated.iter().filter_map(|(ri, id)| Some((*ri, old.iter().find(|s| s.id == *id)?.date.as_str()))).collect();
    let text = match hidden.as_slice() {
        [] => None,
        [(_, date)] => Some(format!("{} は過ぎた日なので、シートでは隠れます", date.replace('-', "/"))),
        many => Some(format!("過ぎた練習日 {}件は、シートでは隠れます", many.len())),
    };
    if let Some(text) = text {
        out.notes.push(Notice::row(IN_SCHEDULE, hidden[0].0, text));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_english_word_is_not_read_as_a_mark() {
        // 「OFF」を参加、「OK」を「○ K」と読まない
        for s in ["OFF", "off", "OK", "ok！", "OK牧場", "xmas", "O.K.", "o k", "X'mas", "X JAPANのライブ"] {
            assert_eq!(parse_reply(s), None, "{s}");
        }
        let read = |s| parse_reply(s).flatten().map(|r| (r.status, r.note));
        use raid_room_core::schedule::Attend;
        assert_eq!(read("o"), Some((Attend::Yes, String::new())));
        assert_eq!(read("O 遅れる"), Some((Attend::Yes, "遅れる".into())));
        assert_eq!(read("x仕事"), Some((Attend::No, "仕事".into())));
        assert_eq!(read("○OK"), Some((Attend::Yes, "OK".into())));
    }

    /// 日程をタブの形にする（テスト用。日付はシートの日付の数）
    fn grid(s: &Schedule, members: &[String]) -> Grid {
        let cols = columns(s, members);
        let mut g: Grid = vec![SCHEDULE_HEADERS.iter().map(|h| json!(h)).chain(cols.iter().map(|m| json!(m))).collect()];
        for x in &s.sessions {
            let mut row = vec![
                json!(x.id),
                json!(snapshot(x, &[])),
                json!(raid_room_core::schedule::serial_from_date(&x.date)),
                json!(""),
                json!(x.start),
                json!(x.end),
                json!(x.memo),
                json!(0),
            ];
            row.extend(cols.iter().map(|m| json!(x.replies.get(m).map(reply_text).unwrap_or_default())));
            g.push(row);
        }
        g
    }

    fn sample() -> (Schedule, String) {
        let mut s = Schedule::default();
        let a = s.add("2027-01-08", "21:00", "24:00", "");
        s.set_reply(&a, "MT", Some(Attend::Yes));
        (s, a)
    }

    #[test]
    fn round_trip_is_unchanged() {
        let (s, _) = sample();
        let members = vec!["MT".to_string(), "ST".to_string()];
        let mut t = s.clone();
        assert_eq!(apply_schedule_edits(&mut t, &grid(&s, &members), "x", "2026-12-24").unwrap(), SheetEdits::default());
        assert_eq!(t, s);
    }

    #[test]
    fn edits_are_applied_once() {
        let (s, a) = sample();
        let members = vec!["MT".to_string(), "ST".to_string()];
        let mut g = grid(&s, &members);
        // ST が「△ 30分遅れ」、MT を消す、開始を 21:30 に、メモ
        g[1][SCHEDULE_HEADERS.len() + 1] = json!("△ 30分遅れ");
        g[1][SCHEDULE_HEADERS.len()] = json!("");
        g[1][S_START] = json!("21:30");
        g[1][S_MEMO] = json!("零式4層");
        // 新しい行（シートが 1/15 を日付の数にしたもの）
        let mut row = vec![json!(""); g[0].len()];
        row[S_DATE] = json!(46_402);
        row[S_START] = json!(0.875);
        row[SCHEDULE_HEADERS.len()] = json!("○");
        g.push(row);
        let mut t = s.clone();
        let e = apply_schedule_edits(&mut t, &g, "x", "2026-12-24").unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert_eq!((e.added, e.changed, e.removed), (1, 1, 0));
        let x = t.get(&a).unwrap();
        assert_eq!((x.start.as_str(), x.memo.as_str()), ("21:30", "零式4層"));
        assert_eq!(x.replies.get("ST"), Some(&Reply { status: Attend::Maybe, note: "30分遅れ".into() }));
        assert!(!x.replies.contains_key("MT"));
        let n = &t.sessions[1];
        assert_eq!((n.date.as_str(), n.start.as_str(), n.replies["MT"].status), ("2027-01-15", "21:00", Attend::Yes));
        // もう一度当てても同じ
        let before = t.clone();
        apply_schedule_edits(&mut t, &g, "x", "2026-12-24").unwrap();
        assert_eq!(t, before);
        // 12月に 1/15 と書くと、シートは過ぎた 1/15 にする。次の年にして知らせる。文字のまま残った全角も読む
        for (typed, notes) in [(json!(46_037), 1), (json!("１／１５"), 0)] {
            let mut g = grid(&s, &members);
            g[1][S_DATE] = typed.clone();
            let mut row = vec![json!(""); g[0].len()];
            (row[S_DATE], row[S_START]) = (typed, json!("22:00"));
            g.push(row);
            let mut t = s.clone();
            let e = apply_schedule_edits(&mut t, &g, "x", "2026-12-24").unwrap();
            assert_eq!((e.warnings.len(), e.notes.len()), (0, notes * 2), "{e:?}");
            assert!(t.sessions.len() == 2 && t.sessions.iter().all(|x| x.date == "2027-01-15"), "{t:?}");
        }
        // 読めない出欠に書き換えられた答えは、残さない。日付を消すと練習日が消える
        let mut g = grid(&s, &members);
        g[1][SCHEDULE_HEADERS.len()] = json!("たぶん");
        let mut t = s.clone();
        let e = apply_schedule_edits(&mut t, &g, "x", "2026-12-24").unwrap();
        assert_eq!((e.changed, e.kept.len()), (1, 1));
        assert!(!t.sessions[0].replies.contains_key("MT"));
        g[1][S_DATE] = json!("");
        let e = apply_schedule_edits(&mut t, &g, "x", "2026-12-24").unwrap();
        assert_eq!(e.removed, 1);
        assert!(t.sessions.is_empty());
    }
}
