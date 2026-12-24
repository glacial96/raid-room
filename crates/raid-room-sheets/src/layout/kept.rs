//! 読み取れなかった書き込みを、書き出す表に合わせてまとめる（docs/specs/sheet-sync.md の 5.6）。
//! 行がなくなった値を救うのは、軽減表だけ。日程・メンバー・コメントのタブでは、行と一緒に消える。

use std::collections::HashSet;

use super::*;

/// 書かれていた行が、書き出す表（`rows` はその行の ID）からなくなった値を、行の写しにする。
/// 時刻だけの行は、時間を直したり、チェックを外したり、近くの攻撃の行にまとまったりすると、なくなる
pub(crate) fn rescue_cells(edits: &mut SheetEdits, grid: &Grid, rows: &HashSet<&str>) {
    let c_id = grid.get(KEY_ROW).and_then(|r| r.iter().position(|v| cell_str(v) == FIXED_KEYS[COL_ID]));
    let row_of = |id: &str| {
        let adopted = edits.adopted.iter().rev().find(|a| a.0 == IN_MITIGATION && a.2 == id).map(|a| a.1);
        adopted.or_else(|| {
            grid.iter()
                .skip(HEADER_ROWS)
                .position(|r| c_id.and_then(|c| r.get(c)).is_some_and(|v| cell_str(v) == id))
                .map(|r| r + HEADER_ROWS)
        })
    };
    let rescue = |k: Kept| match k {
        // 列の印が軽減表のものだけ
        Kept::Cell { row_id, key, value, reason }
            if !rows.contains(row_id.as_str()) && (key.contains('|') || FIXED_KEYS.contains(&key.as_str())) =>
        {
            match row_of(&row_id) {
                Some(row) => Kept::Row {
                    row,
                    time_text: String::new(),
                    name: String::new(),
                    phase: String::new(),
                    cells: vec![(key, value)],
                    reason: format!("なくなった行に書かれていた値です。{reason}"),
                },
                None => Kept::Cell { row_id, key, value, reason },
            }
        }
        k => k,
    };
    let kept: Vec<Kept> = edits.kept.iter().cloned().map(rescue).collect();
    edits.kept = kept;
    merge_rows(&mut edits.kept);
}

/// 同じ行の写しを1つにまとめる（同じ場所に書くので、分かれていると後のものが先のものを消す）
pub(super) fn merge_rows(kept: &mut Vec<Kept>) {
    let mut out: Vec<Kept> = Vec::new();
    for k in kept.drain(..) {
        if let Kept::Row { row, time_text, name, phase, cells, reason } = &k
            && let Some(Kept::Row { time_text: t, name: n, phase: p, cells: c, reason: r, .. }) =
                out.iter_mut().find(|x| matches!(x, Kept::Row { row: at, .. } if at == row))
        {
            for (have, more) in [(t, time_text), (n, name), (p, phase)] {
                if have.is_empty() {
                    have.clone_from(more);
                }
            }
            c.extend(cells.iter().filter(|x| c.iter().all(|y| y.0 != x.0)).cloned().collect::<Vec<_>>());
            r.push('\n');
            r.push_str(reason);
            continue;
        }
        out.push(k);
    }
    *kept = out;
}
