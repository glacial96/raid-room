//! 軽減表のタブの、人の編集を正本のプランに当てる（docs/specs/sheet-sync.md の 5.2・5.6・5.7）。

use std::collections::{HashMap, HashSet};

use super::attack_edits::{
    Add, At, EventEdit, NewEvent, add_checks, add_events, apply_event_edits, before, run_label, shown_autos, typed_name, unreadable_autos,
};
use super::cells::{MemoCol, ReadCol, plain_number, read_cell, unsorted_notice, written_cell};
use super::memo::{MemoEdit, MemoPlace, apply_memo_edits, move_memos};
use super::phase_edits::{PhaseEdits, apply_phase_edits};
use super::unsort::{FIXED, is_odd, unsort};
use super::*;

/// 区分の欄を読む。「T」は、オートアタックの区間の行（`run`）だけ
fn read_tag(s: &str, run: bool) -> Option<(bool, bool)> {
    if run && s.trim() == TAG_AUTOS { Some((false, false)) } else { parse_tag(s) }
}

/// シートでの人の編集を当てた結果
#[derive(Debug, Default, PartialEq)]
pub struct SheetEdits {
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    /// 読み取れなかった編集（場所と理由）。正本には当てない
    pub warnings: Vec<Notice>,
    /// 読み取れなかった書き込み。書かれた場所に、消さずに残す
    pub kept: Vec<Kept>,
    /// 取り込んだ編集について知らせること（ジョブを変えたので外れたスキル、など）
    pub notes: Vec<Notice>,
    /// 枠を消した・ジョブを変えたので、外れたスキル。アプリと合わせるときは、メモも数えた知らせ（`merge3`）が出るので使わない
    pub dropped: Vec<String>,
    /// 中身の持ち主の ID が、隠し列の ID と違う行（どのタブか（`IN_…`）, 何行目か（0始まり）, ID）。
    /// 人が足した行を取り込んで付けた ID、中身だけが並べ替えられた行の本当の ID。どの行のものでもなければ空。同じ行なら後のものが正しい
    pub adopted: Vec<(&'static str, usize, String)>,
    /// 行ごと消されていた行（どのタブか（`IN_…`）, ID）。軽減表の攻撃と、スキルの入った時刻だけの行、メンバーの枠。
    /// 正本からは消さず、次に書くと戻る
    pub deleted_rows: Vec<(&'static str, String)>,
    /// 一部の列だけが並べ替えられていたところ（元に戻して読んだ）。タブ（`IN_…`）ごと
    pub(crate) unsorted: HashMap<&'static str, Unsorted>,
    /// 前の同期のあとに「日程」に書かれた、読めない出欠（練習日の ID, 列の見出し）。同期していないアプリの答えより優先する
    pub(crate) new_unread: Vec<(String, String)>,
}

impl SheetEdits {
    /// ほかのタブの結果を足す
    pub fn merge(&mut self, e: SheetEdits) {
        self.added += e.added;
        self.removed += e.removed;
        self.changed += e.changed;
        self.warnings.extend(e.warnings);
        self.kept.extend(e.kept);
        self.notes.extend(e.notes);
        self.dropped.extend(e.dropped);
        self.adopted.extend(e.adopted);
        self.deleted_rows.extend(e.deleted_rows);
        self.unsorted.extend(e.unsorted);
        self.new_unread.extend(e.new_unread);
    }
}

/// 読み取れなかった書き込み（docs/specs/sheet-sync.md の 5.6）。書かれた場所に残し、セルのメモに理由を書く。
/// 書き戻したものは次の同期でも読み取れないので、人が直すか消すまで残る
#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    /// 行（ID）のセル（列キー。固定列は `FIXED_KEYS` の印。1行目が見出しのタブなら見出し）に書かれていた、読めない値。
    /// `tab` はどのタブか（`IN_…`）、`row` は書かれていた行（0始まり。タブにない人のものなら None）
    Cell { tab: &'static str, row: Option<usize>, row_id: String, key: String, value: String, reason: String },
    /// 行の写し。表の下に足す。時間の欄は `time_text`（読めない値か空。読める時刻は入れない。
    /// 入れると次の同期で、写しのチェックが足されてしまう）。`name` は「ボスの攻撃」の欄、`phase` はフェーズの欄。
    /// `cells` は列キーと値（チェックは "TRUE"、対象を選ぶ列はメンバーの名前）。`row` は書かれていた行（0始まり）
    Row { row: usize, time_text: String, name: String, phase: String, cells: Vec<(String, String)>, reason: String },
    /// 1行目が見出しのタブ（コメント・メンバー・日程）の行の写し。表の下に、ID のない行として足す。
    /// `row` は書かれていた行（0始まり）、`tab` はどのタブか（`IN_…`）、`cells` は見出しと値
    Line { row: usize, tab: &'static str, cells: Vec<(String, String)>, reason: String },
    /// 軽減表のジョブの見出しに書かれていた、読めない値。`member` は枠の ID（列を足す列なら None）
    Head { member: Option<String>, value: String, reason: String },
}

pub const IN_MITIGATION: &str = "mitigation";
pub const IN_COMMENTS: &str = "comments";
pub const IN_MEMBERS: &str = "members";
pub const IN_SCHEDULE: &str = "schedule";

/// 1行目が見出しのタブの行を写す（`skip` は写さない見出し。ID や、アプリが計算する列）。書かれたものがなければ None
pub(crate) fn kept_line(
    tab: &'static str,
    head: &[String],
    at: usize,
    row: &[serde_json::Value],
    skip: &[&str],
    reason: impl Into<String>,
) -> Option<Kept> {
    let cells: Vec<(String, String)> = head
        .iter()
        .zip(row)
        .filter(|(h, _)| !h.is_empty() && !skip.contains(&h.as_str()))
        .map(|(h, v)| (h.clone(), cell_str(v)))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    (!cells.is_empty()).then(|| Kept::Line { row: at, tab, cells, reason: reason.into() })
}

pub(crate) fn a1_col(mut c: usize) -> String {
    let mut s = String::new();
    c += 1;
    while c > 0 {
        let r = (c - 1) % 26;
        s.insert(0, (b'A' + r as u8) as char);
        c = (c - 1) / 26;
    }
    s
}

/// 軽減表のタブの、人の編集を正本のプランに当てる（docs/specs/sheet-sync.md の 5.2・5.7）。
///
/// 各行の今の値と「書き出したときの値」（隠し列）を比べる。
/// - スキルの列: 増えたチェックは配置を足し、消えたチェックは配置を消し、変えた対象は付け直す
/// - 攻撃の行: 名前・時刻・区分を直したら攻撃を直す（時刻を動かしたら、結び付けたスキルも一緒に動く）。名前を消したら攻撃を消す
/// - 時刻だけの行: 時間を直したら、その行のスキルを動かす
/// - メモの列: 1つのセルをコメント1件として、足す・直す・消す（[`apply_memo_edits`]）
/// - フェーズの欄: 名前を直したらフェーズの名前を直し、消したら前のフェーズに含め、始まりでない行に書いたらそこから始める
/// - 行ごとコピーした行（同じ ID が2つ）: 名前か時刻を直してあれば、人が足した行として読む。直していなければ、足さずに残して知らせる
/// - 見えている列だけを並べ替えた: 中身がどの行のものかを見分けてから、上のとおりに読む（[`whose`]）
/// - 攻撃の列だけを並べ替えた: 元の組み合わせに戻してから、上のとおりに読む（[`unsort`]）
/// - ID のない行（人が足した行）: 時刻があれば、名前があれば攻撃を足し、チェックしたスキルをその時刻に使う
///
/// 同じ編集を2回当てても結果は同じ（足すのは同じものがまだないときだけ、消すのはまだあるときだけ、直すのはまだ直っていないときだけ）。
/// 列・行は位置ではなく隠した印と ID で探す。タブの形が壊れていて読めなければ Err（理由）
pub fn apply_grid_edits(plan: &mut Plan, book: &SkillBook, grid: &Grid) -> Result<SheetEdits, String> {
    let mut out = SheetEdits::default();
    let empty = Vec::new();
    let key_row = grid.get(KEY_ROW).unwrap_or(&empty);
    let find = |k: &str| key_row.iter().position(|v| cell_str(v) == k);
    let (Some(c_id), Some(c_snap), Some(c_time)) = (find(FIXED_KEYS[COL_ID]), find(FIXED_KEYS[COL_SNAP]), find(FIXED_KEYS[COL_TIME]))
    else {
        return Err("見出しが壊れているので、読めません".into());
    };
    // 攻撃の名前・区分・種類の列（人が列を消していたら、その項目は読まない）
    let (c_name, c_tag, c_type) = (find(FIXED_KEYS[COL_NAME]), find(FIXED_KEYS[COL_TAG]), find(FIXED_KEYS[COL_TYPE]));
    let c_phase = find(FIXED_KEYS[COL_PHASE]);
    // 「効く相手」の隠し行（対象を選ぶ列は REACH_TARGET）
    let reach_row = grid.get(KEY_ROW + 4).unwrap_or(&empty);
    let mut cols: Vec<ReadCol> = Vec::new();
    for (ci, v) in key_row.iter().enumerate() {
        let k = cell_str(v);
        if let Some((m, sk)) = k.split_once('|')
            && plan.member(m).is_some()
        {
            let targeted = reach_row.get(ci).and_then(|v| v.as_f64()).is_some_and(|v| v == f64::from(REACH_TARGET));
            cols.push(ReadCol { index: ci, key: k.clone(), member: m.to_string(), skill: sk.to_string(), targeted });
        }
    }
    let memo_cols: Vec<MemoCol> = key_row
        .iter()
        .enumerate()
        .filter_map(|(index, v)| {
            let key = cell_str(v);
            let member = memo_owner(&key)?.map(str::to_string);
            member.as_ref().is_none_or(|m| plan.member(m).is_some()).then_some(MemoCol { index, key, member })
        })
        .collect();
    let text = |row: &Vec<serde_json::Value>, c: Option<usize>| c.and_then(|c| row.get(c)).map(cell_str).unwrap_or_default();
    // 行ごとコピーされた行を、元の行と見分ける
    let snap_of = |row: &Vec<serde_json::Value>| row.get(c_snap).map(cell_str).as_deref().and_then(parse_snapshot);
    let same_time = |id: &str, snap: &RowSnap, row: &Vec<serde_json::Value>| {
        let was = snap.event.as_ref().map(|e| e.time).or_else(|| id.strip_prefix(FREE_PREFIX)?.parse().ok());
        row.get(c_time).and_then(time_value).zip(was).is_some_and(|(t, was)| (tenth(t) - tenth(was)).abs() <= 0.05)
    };
    let same_name = |snap: &RowSnap, name: &str| match &snap.event {
        Some(e) => name == e.name,
        None => name.is_empty() || name == FREE_LABEL || name == PREPULL_LABEL,
    };
    // 比べる中身: 時刻・名前・区分・種類・フェーズ・メモと、スキルの列ごとの使い方
    let trace = |row: &Vec<serde_json::Value>, id: String| -> Line {
        let time = |t: f32| format!("{:.1}", tenth(t));
        let use_of = |c: &ReadCol, target: Option<&String>| format!("on {}", target.filter(|t| **t != c.member).map_or("", |t| t));
        let label = |name: String| if name == FREE_LABEL || name == PREPULL_LABEL { String::new() } else { name };
        let mut now = vec![
            row.get(c_time).and_then(time_value).map_or_else(|| text(row, Some(c_time)), time),
            label(text(row, c_name)),
            text(row, c_tag),
            text(row, c_type),
            Some(text(row, c_phase)).filter(|p| p != KEPT_ROW_LABEL).unwrap_or_default(),
        ];
        now.extend(cols.iter().map(|c| match read_cell(plan, c, row.get(c.index)) {
            Ok(None) => String::new(),
            Ok(Some(target)) => use_of(c, target.as_ref()),
            Err(()) => text(row, Some(c.index)),
        }));
        now.extend(memo_cols.iter().map(|c| text(row, Some(c.index))));
        let was = snap_of(row).filter(|_| !id.is_empty()).map(|snap| {
            let e = snap.event.as_ref();
            let free_time = id.strip_prefix(FREE_PREFIX).and_then(|t| t.parse().ok());
            // 人が列を消していたら、その項目は比べない（今と同じく空に）
            let shown = |c: Option<usize>, v: Option<&String>| v.filter(|_| c.is_some()).cloned().unwrap_or_default();
            let mut was = vec![
                e.map(|e| e.time).or(free_time).map(time).unwrap_or_default(),
                shown(c_name, e.map(|e| &e.name)),
                shown(c_tag, e.map(|e| &e.tag)),
                shown(c_type, e.map(|e| &e.damage_type)),
                shown(c_phase, snap.phase.as_ref().map(|p| &p.name)),
            ];
            was.extend(cols.iter().map(|c| snap.cells.get(&c.key).map(|s| use_of(c, s.target.as_ref())).unwrap_or_default()));
            was.extend(memo_cols.iter().map(|c| snap.memos.get(&c.key).map(|m| m.text.clone()).unwrap_or_default()));
            was
        });
        Line { id, now, was }
    };
    let trace_all = |grid: &Grid| -> Vec<Line> {
        let line = |(r, x): (usize, &Vec<_>)| if r < HEADER_ROWS { Line::default() } else { trace(x, text(x, Some(c_id))) };
        grid.iter().enumerate().map(line).collect()
    };
    let mut lines = trace_all(grid);
    // 攻撃の列だけが並べ替えられていたら、元の組み合わせに戻してから読む
    let at: Vec<Option<usize>> = [Some(c_time), c_name, c_tag, c_type, c_phase]
        .into_iter()
        .chain(cols.iter().map(|c| c.index).chain(memo_cols.iter().map(|c| c.index)).map(Some))
        .collect();
    let beside: Vec<usize> = [COL_TYPE_ICON, COL_DAMAGE, COL_MITIGATION].iter().filter_map(|c| find(FIXED_KEYS[*c])).collect();
    let written = |r: usize, k: usize| {
        let row = &grid[r];
        let snap = snap_of(row).unwrap_or_default();
        match k.checked_sub(FIXED + cols.len()) {
            Some(k) => snap.memos.get(&memo_cols[k].key).map(|m| m.text.clone()).into(),
            None => written_cell(plan, &text(row, Some(c_id)), &snap, k.checked_sub(FIXED).map(|k| &cols[k]), k),
        }
    };
    let odd = |r: usize, k: usize| (FIXED..FIXED + cols.len()).contains(&k) && is_odd(&lines[r].now[k]);
    let restored = unsort(grid, &lines, &Columns { at: &at, free: &beside, written: &written, odd: &odd })?;
    let grid = match &restored {
        Some(x) => {
            out.warnings.push(unsorted_notice(plan, book, &lines, (&cols, &memo_cols), &x.unclear));
            out.unsorted.insert(IN_MITIGATION, x.unsorted.clone());
            &x.grid
        }
        None => grid,
    };
    if restored.is_some() {
        lines = trace_all(grid);
    }
    // 中身がどの行のものか（並べ替えとコピー）
    let owners = whose(&lines, 2);
    out.adopted.extend(rehomed(&lines, &owners).map(|(r, id)| (IN_MITIGATION, r, id)));
    let mut adds: Vec<Add> = Vec::new();
    let mut removes: Vec<String> = Vec::new();
    let mut retargets: Vec<(String, Option<String>)> = Vec::new();
    // 攻撃の直し（行の ID → 当てる中身）と、足す攻撃
    let mut event_edits: Vec<(String, EventEdit)> = Vec::new();
    let mut new_events: Vec<NewEvent> = Vec::new();
    // 名前を書いて攻撃にした、時刻だけの行（何行目か, もう入っていた配置）
    let mut named_rows: Vec<(usize, Vec<String>)> = Vec::new();
    let mut phase_edits = PhaseEdits::default();
    let mut memo_edits: Vec<MemoEdit> = Vec::new();
    // 時間を直した行（前の時刻, 新しい時刻）
    let mut memo_moves: Vec<(f32, f32)> = Vec::new();
    // 時間を直した、時刻だけの行（配置, 新しい時刻）
    let mut free_moves: Vec<(Vec<String>, f32)> = Vec::new();
    // いちばん上の、戦闘前の行（全体へのコメントを書く行）
    let written_time = |r: &usize| lines[*r].was.as_ref().and_then(|w| w[0].parse::<f32>().ok());
    let first = |a: &usize, b: &usize| written_time(a).unwrap_or(0.0).total_cmp(&written_time(b).unwrap_or(0.0));
    let top_line = (HEADER_ROWS..lines.len()).filter(|r| written_time(r).is_some_and(|t| t < 0.0)).min_by(first);
    let top = top_line.and_then(|j| owners.iter().position(|o| o.from == Some(j) && !o.copy)).unwrap_or(usize::MAX);
    for (ri, row) in grid.iter().enumerate().skip(HEADER_ROWS) {
        let warn = |c: usize, why: &str| Notice::cell(IN_MITIGATION, ri, c, why);
        let owner = owners[ri];
        let mut id = owner.from.map(|j| lines[j].id.clone()).unwrap_or_default();
        let snap = owner.from.and_then(|j| snap_of(&grid[j]));
        let time_cell = row.get(c_time).and_then(time_value);
        let time_text = row.get(c_time).map(cell_str).unwrap_or_default();
        let mut name = text(row, c_name);
        let mut phase = text(row, c_phase);
        let memos: Vec<(&MemoCol, String)> = memo_cols.iter().map(|c| (c, text(row, Some(c.index)))).collect();
        let has_memo = memos.iter().any(|m| !m.1.is_empty());
        // 各列: (列, 使うか・対象)
        let mut checks: Vec<(&ReadCol, Option<Option<String>>)> = Vec::new();
        // 読めない値（列キー, 値）
        let mut odd: Vec<(String, String)> = Vec::new();
        let told = out.warnings.len();
        for col in &cols {
            match read_cell(plan, col, row.get(col.index)) {
                Ok(v) => checks.push((col, v)),
                Err(()) => {
                    let why = if col.targeted {
                        "メンバーの名前ではないので読みませんでした"
                    } else {
                        "チェックボックスではない値なので読みませんでした"
                    };
                    out.warnings.push(warn(col.index, why));
                    odd.push((col.key.clone(), row.get(col.index).map(cell_str).unwrap_or_default()));
                }
            }
        }
        // 行の写し（使う列と、読めない値）
        let copy = |checks: &[(&ReadCol, Option<Option<String>>)], odd: &[(String, String)]| -> Vec<(String, String)> {
            checks
                .iter()
                .filter_map(|(c, v)| {
                    let v = v.as_ref()?;
                    let value = match (c.targeted, v) {
                        (true, Some(t)) => plan.member(t).map(|m| m.name.clone()).unwrap_or_default(),
                        (true, None) => plan.member(&c.member).map(|m| m.name.clone()).unwrap_or_default(),
                        _ => "TRUE".into(),
                    };
                    Some((c.key.clone(), value))
                })
                .chain(odd.iter().cloned())
                .collect()
        };
        const ODD: &str = "チェックボックスではない値（対象を選ぶ列では、メンバーの名前ではない値）なので、読みませんでした。直すか、この値を消してください";
        let on = |checks: &[(&ReadCol, Option<Option<String>>)]| checks.iter().any(|c| c.1.is_some());
        // 区分・種類・メモも、行の写しに残す
        let marks = || {
            let cell = |c: Option<usize>, key: usize| Some((FIXED_KEYS[key].to_string(), text(row, c))).filter(|x| !x.1.is_empty());
            let memos = memos.iter().filter(|m| !m.1.is_empty()).map(|(c, v)| (c.key.clone(), v.clone()));
            [cell(c_tag, COL_TAG), cell(c_type, COL_TYPE)].into_iter().flatten().chain(memos)
        };
        if owner.copy {
            let snap = snap.clone().unwrap_or_default();
            // 元の行から写っただけのもの（フェーズの名前、同じ時刻のスキル）は、足さない
            if snap.phase.as_ref().is_some_and(|p| p.name == phase) {
                phase.clear();
            }
            let same_time = same_time(&id, &snap, row);
            if same_time && same_name(&snap, &name) {
                out.warnings.push(Notice::row(
                    IN_MITIGATION,
                    ri,
                    format!("「{name}」の行がコピーされています。名前も時間も元の行と同じなので、追加しませんでした"),
                ));
                out.kept.push(Kept::Row {
                    row: ri,
                    time_text: String::new(),
                    name: if snap.event.is_some() { name } else { String::new() },
                    phase,
                    cells: copy(&checks, &odd).into_iter().chain(marks()).collect(),
                    reason: format!(
                        "元の行と同じなので、追加していません（元の時間 {}）。別の攻撃なら、時間を書いてください",
                        time_cell.map_or(time_text, format_time)
                    ),
                });
                continue;
            }
            if same_time {
                checks.retain(|(c, _)| !snap.cells.contains_key(&c.key));
            }
            id.clear();
        }
        if id.is_empty() {
            // 「（時刻のみ）」は、アプリが書いた文字
            if name == FREE_LABEL || name == PREPULL_LABEL {
                name.clear();
            }
            // 人が足した行: 時間の列の時刻に、チェックしたスキルを使う。名前があれば攻撃も足す
            match time_cell.filter(|_| !plain_number(row.get(c_time))) {
                Some(t) => {
                    let t = tenth(t);
                    if !phase.is_empty() && phase != KEPT_ROW_LABEL {
                        phase_edits.typed.push((None, t, phase.clone()));
                    }
                    if !name.is_empty() {
                        // 「オートアタック（〜2:01、12回）」と書いてあれば区間。写した行なら、長さは元と同じ
                        let was = snap.as_ref().and_then(|s| s.event.as_ref()).filter(|e| e.tag == TAG_AUTOS);
                        let from = was.and_then(shown_autos);
                        let run = run_label(&name, from.is_some()).is_some() || from.is_some();
                        let tag = read_tag(&text(row, c_tag), run).unwrap_or_else(|| {
                            out.warnings.push(warn(c_tag.unwrap_or(0), "区分が読めないので、区分なしで足しました"));
                            (false, false)
                        });
                        let ty = parse_damage_type(&text(row, c_type)).unwrap_or_else(|| {
                            out.warnings.push(warn(c_type.unwrap_or(0), "種類が読めないので、種類なしで足しました"));
                            DamageType::Unknown
                        });
                        let marks = marks().collect();
                        let mut autos = None;
                        if tag == (false, false) {
                            let was = was.map(|e| e.name.as_str());
                            if let Some((why, form)) = unreadable_autos(&name, from.is_some(), was, t) {
                                out.warnings.push(warn(c_name.unwrap_or(0), &format!("{why}、長さは読みませんでした。{form}")));
                            }
                            (name, autos) = typed_name(&name, from, was, t);
                        }
                        new_events.push((ri, name.clone(), t, autos, tag, ty, marks, on(&checks)));
                    }
                    // コピーした行の名前か時間を直したなら、別の攻撃。写ったメモも、その攻撃のものとして足す
                    // （どちらも同じ行は、上で足さずに知らせている）。ただし1人のメモは時刻に付くので、同じ時刻なら写っただけのものは足さない
                    let copied = snap.as_ref().filter(|_| owner.copy);
                    let new_attack = !name.is_empty();
                    let moved = copied.is_some_and(|s| !same_time(&lines[ri].id, s, row));
                    let place = MemoPlace { event: None, name: name.clone(), time: t, top: false };
                    let typed = |(c, v): &(&MemoCol, String)| {
                        moved || (new_attack && c.member.is_none()) || copied.and_then(|s| s.memos.get(&c.key)).is_none_or(|m| m.text != *v)
                    };
                    memo_edits.extend(memos.iter().filter(|m| typed(m)).map(|(c, now)| MemoEdit {
                        was: None,
                        now: now.clone(),
                        member: c.member.clone(),
                        place: place.clone(),
                    }));
                    let use_at = if name.is_empty() { At::Time(t) } else { At::NewEvent(ri) };
                    adds.extend(
                        checks
                            .iter()
                            .filter_map(|(c, v)| v.clone().map(|target| (c.member.clone(), c.skill.clone(), use_at.clone(), target))),
                    );
                    // 読めた分は取り込み、読めない値だけを写しに残す
                    if !odd.is_empty() {
                        out.kept.push(Kept::Row {
                            row: ri,
                            // 時間は、ほかに取り込んだものがなければ残す（あれば、次の同期で二重に足されないよう、理由に書くだけ）
                            time_text: if name.is_empty() && !on(&checks) { format_time(t) } else { String::new() },
                            name: String::new(),
                            phase: String::new(),
                            cells: odd.clone(),
                            reason: format!("{} の行に書かれていた値です。{ODD}", format_time(t)),
                        });
                    } else if name.is_empty() && !has_memo && !on(&checks) && (phase.is_empty() || phase == KEPT_ROW_LABEL) {
                        out.warnings.push(warn(c_time, "時間だけの行なので、取り込んでいません"));
                        out.kept.push(only_time(ri, t, marks().collect()));
                    }
                }
                None if on(&checks)
                    || !odd.is_empty()
                    || !name.is_empty()
                    || !time_text.is_empty()
                    || marks().next().is_some()
                    || !(phase.is_empty() || phase == KEPT_ROW_LABEL) =>
                {
                    // 行ごと読まないので、読めないチェックのことは重ねて知らせない（セルのメモには残る）
                    out.warnings.truncate(told);
                    out.warnings.push(warn(c_time, "時間が読めないので、この行は読みませんでした"));
                    out.kept.push(Kept::Row {
                        row: ri,
                        time_text,
                        name: name.clone(),
                        phase: if phase == KEPT_ROW_LABEL { String::new() } else { phase.clone() },
                        cells: copy(&checks, &odd).into_iter().chain(marks()).collect(),
                        reason:
                            "時間が読めないので、この行は読みませんでした。時間に 1:23 のように書いてください。自分用の表は、別のタブに"
                                .into(),
                    });
                }
                None => {}
            }
            continue;
        }
        let Some(snap) = snap else {
            out.warnings.push(Notice::row(IN_MITIGATION, ri, "この行は読めないので、取り込んでいません"));
            out.kept.push(Kept::Row {
                row: ri,
                time_text: String::new(),
                name: Some(name).filter(|n| plan.event(&id).is_none_or(|e| e.label() != *n)).unwrap_or_default(),
                phase: String::new(),
                cells: copy(&checks, &odd),
                reason: format!(
                    "読めなかった行です（元の時間 {}）。直したところがあれば、元の行に書いてください",
                    time_cell.map_or(time_text, format_time)
                ),
            });
            continue;
        };
        // 書き出す行の ID（時刻だけの行の ID は時刻なので、時間を直すと変わる）
        let mut written = id.clone();
        // 時刻だけの行: 時間を直したら、その行のスキルを動かす
        let mut free_time = id.strip_prefix(FREE_PREFIX).and_then(|t| t.parse::<f32>().ok()).filter(|_| snap.event.is_none());
        if let Some(was) = free_time {
            match time_cell.map(tenth) {
                Some(t) if (t - was).abs() > 0.05 => {
                    free_time = Some(t);
                    if !on(&checks) && !has_memo && (name.is_empty() || name == FREE_LABEL || name == PREPULL_LABEL) {
                        // スキルのない時刻は表に出せないので、書いた時間と人の列に書いたものを、読み取れなかった行にする
                        out.warnings.push(warn(c_time, "時間だけの行なので、取り込んでいません"));
                        out.kept.push(only_time(ri, t, std::mem::take(&mut odd)));
                        out.adopted.push((IN_MITIGATION, ri, String::new()));
                    } else {
                        free_moves.push((snap.cells.values().map(|c| c.placement.clone()).collect(), t));
                        if !snap.memos.is_empty() {
                            memo_moves.push((was, t));
                        }
                        // 人の列に書いたものと色を、動かした先の行に引き継ぐ
                        written = free_row_id(t);
                        out.adopted.push((IN_MITIGATION, ri, written.clone()));
                    }
                }
                Some(_) => {}
                None if time_text.is_empty() => {
                    if on(&checks) {
                        out.warnings
                            .push(warn(c_time, "時間が空なので、時間は変えませんでした（使うのをやめるときは、チェックを外してください）"));
                    }
                }
                None => {
                    out.warnings.push(warn(c_time, "時間が読めないので、時間は変えませんでした"));
                    out.kept.push(unreadable_time(ri, &id, &time_text));
                }
            }
        }
        for (key, value) in &odd {
            out.kept.push(Kept::Cell {
                tab: IN_MITIGATION,
                row: Some(ri),
                row_id: written.clone(),
                key: key.clone(),
                value: value.clone(),
                reason: ODD.into(),
            });
        }
        // 攻撃の項目
        let mut row_time = plan.event(&id).map(|e| e.time);
        if let Some(es) = &snap.event {
            let mut edit = EventEdit::default();
            if c_name.is_some() && name != es.name {
                edit.name = Some(name.clone());
            }
            match time_cell {
                Some(t) if (tenth(t) - tenth(es.time)).abs() > 0.05 => edit.time = Some(tenth(t)),
                Some(_) => {}
                None if time_text.is_empty() => out
                    .warnings
                    .push(warn(c_time, "攻撃の時間が空なので、時間は変えませんでした（攻撃を消すときは、名前を消してください）")),
                None => {
                    out.warnings.push(warn(c_time, "時間が読めないので、時間は変えませんでした"));
                    out.kept.push(unreadable_time(ri, &id, &time_text));
                }
            }
            if let Some(c) = c_tag {
                let tag = text(row, Some(c));
                if tag != es.tag {
                    let autos = es.tag == TAG_AUTOS;
                    match parse_tag(&tag).filter(|v| !autos || *v == (false, false)) {
                        Some(v) => edit.tag = Some(v),
                        None if autos => out.warnings.push(warn(c, "オートアタックの区分は変えられません")),
                        None => {
                            out.warnings.push(warn(c, "区分が読めないので、区分は変えませんでした"));
                            out.kept.push(Kept::Cell {
                                tab: IN_MITIGATION,
                                row: Some(ri),
                                row_id: id.clone(),
                                key: FIXED_KEYS[COL_TAG].into(),
                                value: tag,
                                reason: format!("区分が読めないので、変えませんでした。{} から選んでください", TAGS.join("・")),
                            });
                        }
                    }
                }
            }
            if let Some(c) = c_type {
                let ty = text(row, Some(c));
                if ty != es.damage_type {
                    match parse_damage_type(&ty) {
                        Some(t) => edit.damage_type = Some(t),
                        None => {
                            out.warnings.push(warn(c, "種類が読めないので、種類は変えませんでした"));
                            out.kept.push(Kept::Cell {
                                tab: IN_MITIGATION,
                                row: Some(ri),
                                row_id: id.clone(),
                                key: FIXED_KEYS[COL_TYPE].into(),
                                value: ty,
                                reason: format!("種類が読めないので、変えませんでした。{} から選んでください", TYPES.join("・")),
                            });
                        }
                    }
                }
            }
            // 区間の名前の欄が読めなければ、書いたものを残して知らせる
            if (es.tag == TAG_AUTOS || es.tag.is_empty())
                && let Some(text) = edit.name.clone()
                && let Some((why, form)) = unreadable_autos(&text, es.tag == TAG_AUTOS, Some(&es.name), edit.time.unwrap_or(es.time))
            {
                edit.name = None;
                out.warnings.push(warn(c_name.unwrap_or(0), &format!("{why}、変えませんでした。{form}")));
                out.kept.push(Kept::Cell {
                    tab: IN_MITIGATION,
                    row: Some(ri),
                    row_id: id.clone(),
                    key: FIXED_KEYS[COL_NAME].into(),
                    value: text,
                    reason: format!("{why}、変えませんでした。{form}"),
                });
            }
            edit.was.clone_from(&es.name);
            if let Some(t) = edit.time {
                row_time = Some(t);
            }
            if !edit.is_empty() {
                event_edits.push((id.clone(), edit));
            }
        }
        // フェーズの欄
        if let Some(was) = snap.phase.as_ref().filter(|p| c_phase.is_some() && p.name != phase) {
            if was.id.is_empty() {
                match row_time.or(free_time).or(time_cell) {
                    Some(t) => phase_edits.typed.push((Some(id.clone()), t, phase.clone())),
                    None => out.warnings.push(Notice::row(IN_MITIGATION, ri, "時刻が分からないので、フェーズは読みませんでした")),
                }
            } else if phase.is_empty() {
                phase_edits.cleared.push(was.id.clone());
            } else {
                phase_edits.renamed.push((was.id.clone(), phase.clone()));
            }
        }
        if let Some(time) = row_time.or(free_time).or(time_cell) {
            let event = snap.event.is_some().then(|| id.clone());
            let place = MemoPlace { event, name: typed_name(&name, None, None, time).0, time, top: ri == top };
            for (c, now) in &memos {
                let was = snap.memos.get(&c.key);
                if was.map_or("", |m| &m.text) != now {
                    memo_edits.push(MemoEdit { was: was.cloned(), now: now.clone(), member: c.member.clone(), place: place.clone() });
                }
            }
        }
        // チェックを足すところ
        let mut add_at = match row_time {
            Some(t) => Some(At::Event(id.clone(), t)),
            // 攻撃の行なのに、その攻撃がもうない（もう一度当てたとき）
            None => free_time.or(time_cell.map(before)).map(At::Time),
        };
        // 時刻だけの行に名前を書いた: その時刻の攻撃を足す
        if snap.event.is_none()
            && !name.is_empty()
            && name != FREE_LABEL
            && name != PREPULL_LABEL
            && let Some(t) = free_time
        {
            add_at = Some(At::NewEvent(ri));
            named_rows.push((ri, snap.cells.values().map(|c| c.placement.clone()).collect()));
            let tag = read_tag(&text(row, c_tag), run_label(&name, false).is_some()).unwrap_or_default();
            if let Some((why, form)) = unreadable_autos(&name, false, None, t).filter(|_| tag == (false, false)) {
                out.warnings.push(warn(c_name.unwrap_or(0), &format!("{why}、長さは読みませんでした。{form}")));
            }
            let (name, autos) = if tag == (false, false) { typed_name(&name, None, None, t) } else { (name, None) };
            new_events.push((
                ri,
                name,
                t,
                autos,
                tag,
                parse_damage_type(&text(row, c_type)).unwrap_or(DamageType::Unknown),
                marks().collect(),
                on(&checks),
            ));
        }
        for (col, v) in &checks {
            match (v, snap.cells.get(&col.key)) {
                (Some(target), None) => match &add_at {
                    Some(at) => adds.push((col.member.clone(), col.skill.clone(), at.clone(), target.clone())),
                    None => out.warnings.push(Notice::row(IN_MITIGATION, ri, "時刻が分からないので、足したチェックは読みませんでした")),
                },
                (None, Some(cs)) => removes.push(cs.placement.clone()),
                (Some(target), Some(cs)) if col.targeted => {
                    // 対象を変えた（書き出したときの対象と比べる）
                    let was = cs.target.clone().filter(|t| *t != col.member);
                    if cs.target.is_some() && was != *target {
                        retargets.push((cs.placement.clone(), target.clone()));
                    }
                }
                // 書き出したときにあった列が、もうない（人が列を消した）ときは、ここに来ない（消したとは数えない）
                _ => {}
            }
        }
    }
    apply_event_edits(plan, event_edits, &mut memo_moves, &mut out);
    for (pids, t) in free_moves {
        let mut moved = false;
        for pid in &pids {
            moved |= plan.move_placement(book, pid, t);
        }
        out.changed += usize::from(moved);
    }
    let row_events = add_events(plan, new_events, named_rows, &mut out);
    apply_phase_edits(plan, phase_edits, &mut out);
    for pid in removes {
        if plan.placement(&pid).is_some() {
            plan.remove_placement(&pid);
            out.removed += 1;
        }
    }
    for (pid, target) in retargets {
        if let Some(p) = plan.placement_mut(&pid)
            && p.target != target
        {
            p.target = target;
            out.changed += 1;
        }
    }
    add_checks(plan, adds, &row_events, &mut out);
    for (from, to) in memo_moves {
        move_memos(plan, from, to);
    }
    apply_memo_edits(plan, memo_edits, &mut out);
    plan.sort();
    merge_rows(&mut out.kept);
    Ok(out)
}

/// 時間だけの行のセルのメモ（アプリの画面には短く出し、直し方はここにだけ書く）
const ONLY_TIME: &str =
    "時間だけで、スキルも攻撃の名前もないので、取り込んでいません。使うスキルにチェックを入れるか、攻撃の名前を書いてください";

/// 時間だけが書かれた行（スキルも名前もないので、時間を入れたまま残しても、次の同期で二重に足されない）
fn only_time(row: usize, t: f32, cells: Vec<(String, String)>) -> Kept {
    Kept::Row { row, time_text: format_time(t), name: String::new(), phase: String::new(), cells, reason: ONLY_TIME.into() }
}

/// 読めない時間は、変えずに、セルに残す
fn unreadable_time(row: usize, id: &str, value: &str) -> Kept {
    Kept::Cell {
        tab: IN_MITIGATION,
        row: Some(row),
        row_id: id.to_string(),
        key: FIXED_KEYS[COL_TIME].into(),
        value: value.to_string(),
        reason: "時間が読めないので、変えませんでした。1:23 のように書いてください".into(),
    }
}

/// 軽減表から行ごと消された行の ID。`plan` は人の編集を当てる前の正本（表に書いたときの内容）。
/// 時刻だけの行は、そこに書いたスキルがほかの行にもないときだけ（スキル定義が違う版の表と比べても、間違えないように）
pub fn deleted_rows(plan: &Plan, book: &SkillBook, grid: &Grid) -> Vec<(&'static str, String)> {
    let key_row = grid.get(KEY_ROW).map(Vec::as_slice).unwrap_or_default();
    let find = |k: &str| key_row.iter().position(|v| cell_str(v) == k);
    let (Some(c_id), Some(c_snap)) = (find(FIXED_KEYS[COL_ID]), find(FIXED_KEYS[COL_SNAP])) else { return Vec::new() };
    let column = |c: usize| grid.iter().skip(HEADER_ROWS).filter_map(move |r| r.get(c)).map(cell_str);
    let ids: HashSet<String> = column(c_id).collect();
    let placed = |snap: &str| parse_snapshot(snap).into_iter().flat_map(|s| s.cells.into_values()).map(|c| c.placement).collect::<Vec<_>>();
    let shown: HashSet<String> = column(c_snap).flat_map(|s| placed(&s)).collect();
    let table = build_table(plan, book);
    // メモの列のない、前の版の表には、メモだけの行はもともとない
    let has_memos = find(FIXED_KEYS[COL_MEMO]).is_some();
    let gone = |(row, snap): &(&Row, &String)| {
        let skills = placed(snap);
        !ids.contains(&row.id)
            && match row.kind {
                RowKind::Event(_) => true,
                RowKind::Free => {
                    let memos = has_memos && parse_snapshot(snap).is_some_and(|s| !s.memos.is_empty());
                    (memos || !skills.is_empty()) && skills.iter().all(|p| !shown.contains(p))
                }
            }
    };
    table.rows.iter().zip(&table.snapshots).filter(gone).map(|(r, _)| (IN_MITIGATION, r.id.clone())).collect()
}
