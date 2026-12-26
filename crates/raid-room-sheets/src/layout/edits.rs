//! 軽減表のタブの、人の編集を正本のプランに当てる（docs/specs/sheet-sync.md の 5.2・5.6・5.7）。

use std::collections::{HashMap, HashSet};

use super::memo::{MemoEdit, MemoPlace, apply_memo_edits, move_memos};
use super::phase_edits::{PhaseEdits, apply_phase_edits};
use super::unsort::{FIXED, is_odd, unsort};
use super::unsort_blocks::{UNSORTED_UNREAD, unsorted_text};
use super::*;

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
    }
}

/// 読み取れなかった書き込み（docs/specs/sheet-sync.md の 5.6）。書かれた場所に残し、セルのメモに理由を書く。
/// 書き戻したものは次の同期でも読み取れないので、人が直すか消すまで残る
#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    /// 行（ID）のセル（列キー。固定列は `FIXED_KEYS` の印）に書かれていた、読めない値
    Cell { row_id: String, key: String, value: String, reason: String },
    /// 行の写し。表の下に足す。時間の欄は `time_text`（読めない値か空。読める時刻は入れない。
    /// 入れると次の同期で、写しのチェックが足されてしまう）。`name` は「ボスの攻撃」の欄、`phase` はフェーズの欄。
    /// `cells` は列キーと値（チェックは "TRUE"、対象を選ぶ列はメンバーの名前）。`row` は書かれていた行（0始まり）
    Row { row: usize, time_text: String, name: String, phase: String, cells: Vec<(String, String)>, reason: String },
    /// 1行目が見出しのタブ（コメント・メンバー・日程）の行の写し。表の下に、ID のない行として足す。
    /// `row` は書かれていた行（0始まり）、`tab` はどのタブか（`IN_…`）、`cells` は見出しと値
    Line { row: usize, tab: &'static str, cells: Vec<(String, String)>, reason: String },
    /// 軽減表の参加者の見出しに書かれていた、読めない値。`member` は枠の ID（人を足す列なら None）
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

/// チェックボックスのセルの値。チェックなら Some(true)、空・外したなら Some(false)、読めなければ None
fn checked(v: Option<&serde_json::Value>) -> Option<bool> {
    match v {
        None | Some(serde_json::Value::Null) => Some(false),
        Some(serde_json::Value::Bool(b)) => Some(*b),
        Some(v) => match cell_str(v).to_ascii_lowercase().as_str() {
            "" | "false" => Some(false),
            "true" => Some(true),
            _ => None,
        },
    }
}

/// 時刻ではなく、ただの数（「500」）が書かれているか。「1:23」と書けば、シートは1より小さい数にする。
/// 表の下に作った自分用の表の数を、時刻とみなさないため
fn plain_number(v: Option<&serde_json::Value>) -> bool {
    v.and_then(serde_json::Value::as_f64).is_some_and(|n| n.abs() >= 1.0)
}

/// 表の列（人が読む側）
struct ReadCol {
    index: usize,
    key: String,
    member: String,
    skill: String,
    targeted: bool,
}

/// メモの列
struct MemoCol {
    index: usize,
    key: String,
    /// 1人のメモなら、枠の ID
    member: Option<String>,
}

/// セルの値を読む。外れていれば Ok(None)、使うなら Ok(Some(対象のメンバーID。使う人自身なら None))、読めなければ Err
fn read_cell(plan: &Plan, col: &ReadCol, v: Option<&serde_json::Value>) -> Result<Option<Option<String>>, ()> {
    if let Some(on) = checked(v) {
        return Ok(on.then_some(None));
    }
    let text = v.map(cell_str).unwrap_or_default();
    match plan.members.iter().find(|m| m.name == text).filter(|_| col.targeted) {
        Some(m) if m.id == col.member => Ok(Some(None)),
        Some(m) => Ok(Some(Some(m.id.clone()))),
        None => Err(()),
    }
}

/// 一部の列だけが並べ替えられていたときの知らせ。2行目から、取り込まなかったもの（`unclear`: 行と、`Line::now` の番号）を、
/// 見えていた攻撃ごとに並べる
fn unsorted_notice(
    plan: &Plan,
    grid: &Grid,
    lines: &[Line],
    (cols, memo_cols): (&[ReadCol], &[MemoCol]),
    unclear: &[(usize, usize)],
) -> Notice {
    let mut text = unsorted_text("軽減表", "「フェーズ」から右");
    if !unclear.is_empty() {
        text.push_str(UNSORTED_UNREAD);
    }
    let time = |r: usize| lines[r].now[0].parse::<f32>();
    let mut rows: Vec<&[(usize, usize)]> = unclear.chunk_by(|a, b| a.0 == b.0).collect();
    rows.sort_by(|a, b| time(a[0].0).unwrap_or(f32::MAX).total_cmp(&time(b[0].0).unwrap_or(f32::MAX)));
    for row in rows {
        let now = &lines[row[0].0].now;
        // シートの表示と同じく、秒まで
        let time = time(row[0].0).map_or(now[0].clone(), |t| format_time(t.trunc()));
        let item = |(r, k): &(usize, usize)| match k.checked_sub(FIXED).map(|k| cols.get(k)) {
            Some(None) => {
                let of = memo_cols[k - FIXED - cols.len()].member.as_ref().and_then(|m| plan.member(m));
                format!("{}メモ「{}」", of.map(|m| format!("{}の", m.name)).unwrap_or_default(), now[*k])
            }
            Some(Some(c)) => {
                let skill = grid.get(VISIBLE_HEADER_ROWS - 1).and_then(|x| x.get(c.index)).map(cell_str).unwrap_or_default();
                let target = lines[*r].now[*k].strip_prefix("on ").and_then(|t| plan.member(t)).map(|m| format!("→{}", m.name));
                let off = if lines[*r].now[*k].is_empty() { "（外した）" } else { "" };
                format!("{} {skill}{}{off}", plan.member(&c.member).map_or("", |m| &m.name), target.unwrap_or_default())
            }
            None => format!("{}「{}」", ["時間", "名前", "区分", "種類", "フェーズ"][*k], now[*k]),
        };
        let items: Vec<String> = row.iter().map(item).collect();
        text.push_str(&format!("\n{}: {}", format!("{time} {}", now[1]).trim(), items.join("、")));
    }
    text.into()
}

/// 書き出したときのセルの値。`col` はスキルの列、なければ `k` 番目の項目（時間・名前・区分・種類・フェーズ）
fn written_cell(plan: &Plan, id: &str, snap: &RowSnap, col: Option<&ReadCol>, k: usize) -> serde_json::Value {
    let e = snap.event.as_ref();
    let free = id.strip_prefix(FREE_PREFIX).and_then(|t| t.parse::<f32>().ok());
    if let Some(col) = col {
        return match snap.cells.get(&col.key) {
            None => serde_json::Value::Null,
            Some(_) if !col.targeted => true.into(),
            Some(c) => plan.member(c.target.as_ref().unwrap_or(&col.member)).map(|m| m.name.clone()).unwrap_or_default().into(),
        };
    }
    match k {
        0 => e.map(|e| e.time).or(free).map(|t| f64::from(t) / 1440.0).into(),
        1 => e.map(|e| e.name.clone()).or(free.map(|t| free_label(t).to_string())).into(),
        2 => e.map(|e| e.tag.clone()).into(),
        3 => e.map(|e| e.damage_type.clone()).into(),
        _ => snap.phase.as_ref().map(|p| p.name.clone()).into(),
    }
}

/// 足す攻撃（書かれていた行, 名前, 時刻, 区分, 種類, 区分と種類の欄の写し, チェックもあるか）
type NewEvent = (usize, String, f32, (bool, bool), DamageType, Vec<(String, String)>, bool);

/// 足す配置（メンバー, スキル, 時刻, 対象）
type Add = (String, String, f32, Option<String>);

/// 軽減表のタブの、人の編集を正本のプランに当てる（docs/specs/sheet-sync.md の 5.2・5.7）。
///
/// 各行の今の値と「書き出したときの値」（隠し列）を比べる。
/// - スキルの列: 増えたチェックは配置を足し、消えたチェックは配置を消し、変えた対象は付け直す
/// - 攻撃の行: 名前・時刻・区分を直したら攻撃を直す（時刻を動かしたら、その行のスキルも一緒に動かす）。名前を消したら攻撃を消す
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
pub fn apply_grid_edits(plan: &mut Plan, grid: &Grid) -> Result<SheetEdits, String> {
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
            let targeted = reach_row.get(ci).is_some_and(|v| cell_str(v) == REACH_TARGET.to_string());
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
            out.warnings.push(unsorted_notice(plan, grid, &lines, (&cols, &memo_cols), &x.unclear));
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
    let mut event_edits: Vec<(String, EventEdit, Vec<String>)> = Vec::new();
    let mut new_events: Vec<NewEvent> = Vec::new();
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
                    format!("「{name}」の行がコピーされています。名前も時間も元の行と同じなので、足しませんでした"),
                ));
                out.kept.push(Kept::Row {
                    row: ri,
                    time_text: String::new(),
                    name: if snap.event.is_some() { name } else { String::new() },
                    phase,
                    cells: copy(&checks, &odd).into_iter().chain(marks()).collect(),
                    reason: format!(
                        "元の行と同じなので、足していません（元の時間 {}）。別の攻撃なら、時間を書いてください",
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
                        let tag = parse_tag(&text(row, c_tag)).unwrap_or_else(|| {
                            out.warnings.push(warn(c_tag.unwrap_or(0), "区分が読めないので、区分なしで足しました"));
                            (false, false)
                        });
                        let ty = parse_damage_type(&text(row, c_type)).unwrap_or_else(|| {
                            out.warnings.push(warn(c_type.unwrap_or(0), "種類が読めないので、種類なしで足しました"));
                            DamageType::Unknown
                        });
                        new_events.push((ri, name.clone(), t, tag, ty, marks().collect(), on(&checks)));
                    }
                    // 元の行から写っただけのメモは、足さない
                    let copied = snap.as_ref().filter(|_| owner.copy);
                    let place = MemoPlace { event: None, name: name.clone(), time: t, top: false };
                    let typed = |(c, v): &(&MemoCol, String)| copied.and_then(|s| s.memos.get(&c.key)).is_none_or(|m| m.text != *v);
                    memo_edits.extend(memos.iter().filter(|m| typed(m)).map(|(c, now)| MemoEdit {
                        was: None,
                        now: now.clone(),
                        member: c.member.clone(),
                        place: place.clone(),
                    }));
                    let use_at = if name.is_empty() { t } else { t - CHECK_LEAD };
                    adds.extend(
                        checks.iter().filter_map(|(c, v)| v.clone().map(|target| (c.member.clone(), c.skill.clone(), use_at, target))),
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
                name: Some(name).filter(|n| plan.event(&id).is_none_or(|e| e.name != *n)).unwrap_or_default(),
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
                    out.kept.push(unreadable_time(&id, &time_text));
                }
            }
        }
        for (key, value) in &odd {
            out.kept.push(Kept::Cell { row_id: written.clone(), key: key.clone(), value: value.clone(), reason: ODD.into() });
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
                    out.kept.push(unreadable_time(&id, &time_text));
                }
            }
            if let Some(c) = c_tag {
                let tag = text(row, Some(c));
                if tag != es.tag {
                    match parse_tag(&tag) {
                        Some(v) => edit.tag = Some(v),
                        None => {
                            out.warnings.push(warn(c, "区分が読めないので、区分は変えませんでした"));
                            out.kept.push(Kept::Cell {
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
                                row_id: id.clone(),
                                key: FIXED_KEYS[COL_TYPE].into(),
                                value: ty,
                                reason: format!("種類が読めないので、変えませんでした。{} から選んでください", TYPES.join("・")),
                            });
                        }
                    }
                }
            }
            if let Some(t) = edit.time {
                row_time = Some(t);
            }
            if !edit.is_empty() {
                let row_placements = snap.cells.values().map(|c| c.placement.clone()).collect();
                event_edits.push((id.clone(), edit, row_placements));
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
            let place = MemoPlace { event, name: name.clone(), time, top: ri == top };
            for (c, now) in &memos {
                let was = snap.memos.get(&c.key);
                if was.map_or("", |m| &m.text) != now {
                    memo_edits.push(MemoEdit { was: was.cloned(), now: now.clone(), member: c.member.clone(), place: place.clone() });
                }
            }
        }
        // チェックを足したときの時刻: 攻撃の行なら攻撃の1秒前、時刻だけの行ならその時刻
        let add_time = match row_time {
            Some(t) => Some(t - CHECK_LEAD),
            None => free_time.or(time_cell.map(|t| t - CHECK_LEAD)),
        };
        // 時刻だけの行に名前を書いた: その時刻の攻撃を足す
        if snap.event.is_none()
            && !name.is_empty()
            && name != FREE_LABEL
            && name != PREPULL_LABEL
            && let Some(t) = free_time
        {
            new_events.push((
                ri,
                name.clone(),
                t,
                parse_tag(&text(row, c_tag)).unwrap_or_default(),
                parse_damage_type(&text(row, c_type)).unwrap_or(DamageType::Unknown),
                marks().collect(),
                on(&checks),
            ));
        }
        for (col, v) in &checks {
            match (v, snap.cells.get(&col.key)) {
                (Some(target), None) => match add_time {
                    Some(t) => adds.push((col.member.clone(), col.skill.clone(), t, target.clone())),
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
    // 攻撃の直し
    for (id, edit, row_placements) in event_edits {
        let Some(e) = plan.event(&id).cloned() else { continue };
        if edit.name.as_deref() == Some("") {
            plan.remove_event(&id);
            out.removed += 1;
            continue;
        }
        let mut changed = false;
        if let Some(t) = edit.time
            && (e.time - t).abs() > 0.05
        {
            // その行に書いていたスキルも一緒に動かす（書き出したときの攻撃の時刻からの差）
            let delta = t - e.time;
            memo_moves.push((e.time, t));
            for pid in &row_placements {
                if let Some(p) = plan.placement_mut(pid) {
                    p.time = tenth(p.time + delta);
                }
            }
            if let Some(ev) = plan.event_mut(&id) {
                ev.time = t;
            }
            changed = true;
        }
        if let Some(ev) = plan.event_mut(&id) {
            if let Some(n) = edit.name.filter(|n| *n != ev.name) {
                ev.name = n;
                changed = true;
            }
            if let Some((rw, tb)) = edit.tag
                && (ev.raidwide, ev.tankbuster) != (rw, tb)
            {
                (ev.raidwide, ev.tankbuster) = (rw, tb);
                changed = true;
            }
            if let Some(t) = edit.damage_type.filter(|t| *t != ev.damage_type) {
                ev.damage_type = t;
                changed = true;
            }
        }
        if changed {
            out.changed += 1;
        }
    }
    for (pids, t) in free_moves {
        let mut moved = false;
        for pid in &pids {
            if let Some(p) = plan.placement_mut(pid).filter(|p| (p.time - t).abs() > 0.05) {
                p.time = t;
                moved = true;
            }
        }
        out.changed += usize::from(moved);
    }
    for (ri, name, t, (rw, tb), ty, marks, checked) in new_events {
        if plan.events.iter().any(|e| e.name == name && (e.time - t).abs() < 0.05) {
            let time = format_time(t);
            out.warnings.push(Notice::row(IN_MITIGATION, ri, format!("{time} に同じ名前の攻撃「{name}」がもうあるので、足しませんでした")));
            out.kept.push(Kept::Row {
                row: ri,
                time_text: String::new(),
                name,
                phase: String::new(),
                cells: marks,
                reason: format!(
                    "{time} に同じ攻撃があります{}。別の攻撃なら、名前を変えて時間を書いてください",
                    if checked { "（チェックは取り込みました）" } else { "" }
                ),
            });
            continue;
        }
        let id = plan.add_event(&name, t, ty);
        if let Some(e) = plan.event_mut(&id) {
            (e.raidwide, e.tankbuster) = (rw, tb);
        }
        out.adopted.push((IN_MITIGATION, ri, id));
        out.added += 1;
    }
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
    for (m, sk, t, target) in adds {
        let t = tenth(t);
        if !plan.placements.iter().any(|p| p.member_id == m && p.skill_id == sk && (p.time - t).abs() < 0.05) {
            let id = plan.add_placement(&m, &sk, t);
            if let Some(p) = plan.placement_mut(&id) {
                p.target = target;
            }
            out.added += 1;
        }
    }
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
fn unreadable_time(id: &str, value: &str) -> Kept {
    Kept::Cell {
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
    let gone = |(row, snap): &(&Row, &String)| {
        let skills = placed(snap);
        !ids.contains(&row.id)
            && match row.kind {
                RowKind::Event(_) => true,
                RowKind::Free => {
                    let memos = parse_snapshot(snap).is_some_and(|s| !s.memos.is_empty());
                    (memos || !skills.is_empty()) && skills.iter().all(|p| !shown.contains(p))
                }
            }
    };
    table.rows.iter().zip(&table.snapshots).filter(gone).map(|(r, _)| (IN_MITIGATION, r.id.clone())).collect()
}

/// 攻撃の行で人が直した項目
#[derive(Debug, Default)]
struct EventEdit {
    name: Option<String>,
    time: Option<f32>,
    tag: Option<(bool, bool)>,
    damage_type: Option<DamageType>,
}

impl EventEdit {
    fn is_empty(&self) -> bool {
        self.name.is_none() && self.time.is_none() && self.tag.is_none() && self.damage_type.is_none()
    }
}
