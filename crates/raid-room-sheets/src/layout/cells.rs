//! 軽減表のセルの読み方。人が書いた値を、チェック・対象・メモに分ける。

use super::unsort::FIXED;
use super::unsort_blocks::{UNSORTED_UNREAD, unsorted_text};
use super::*;

/// チェックボックスのセルの値。チェックなら Some(true)、空・外したなら Some(false)、読めなければ None
pub(super) fn checked(v: Option<&serde_json::Value>) -> Option<bool> {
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
pub(super) fn plain_number(v: Option<&serde_json::Value>) -> bool {
    v.and_then(serde_json::Value::as_f64).is_some_and(|n| n.abs() >= 1.0)
}

/// 表の列（人が読む側）
pub(super) struct ReadCol {
    pub index: usize,
    pub key: String,
    pub member: String,
    pub skill: String,
    pub targeted: bool,
}

/// メモの列
pub(super) struct MemoCol {
    pub index: usize,
    pub key: String,
    /// 1人のメモなら、枠の ID
    pub member: Option<String>,
}

/// セルの値を読む。外れていれば Ok(None)、使うなら Ok(Some(対象のメンバーID。使う人自身なら None))、読めなければ Err
pub(super) fn read_cell(plan: &Plan, col: &ReadCol, v: Option<&serde_json::Value>) -> Result<Option<Option<String>>, ()> {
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
pub(super) fn unsorted_notice(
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
pub(super) fn written_cell(plan: &Plan, id: &str, snap: &RowSnap, col: Option<&ReadCol>, k: usize) -> serde_json::Value {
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
