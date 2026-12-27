//! 読み取れなかった書き込みを、書き出す表に合わせてまとめる（docs/specs/sheet-sync.md の 5.6）。
//! 書かれていた行がなくなれば、行の写しにして表の下に残す。列がなくなれば残す場所がないので、中身を知らせる。

use std::collections::HashSet;

use super::*;

/// 書き出す表（1つのタブ）
pub(crate) struct Written<'a> {
    /// どのタブか（`IN_…`）
    pub tab: &'static str,
    /// 行の ID
    pub rows: HashSet<&'a str>,
    /// 列の印（見出し）
    pub cols: &'a [String],
    /// なくなった行・列の、人に見せる名前（行の ID / 列の印から。分からなければ空）
    pub row_label: &'a dyn Fn(&str) -> String,
    pub col_label: &'a dyn Fn(&str) -> String,
}

/// 書かれていた行が、書き出す表からなくなった値を、行の写しにする。
/// 時刻だけの行は、時間を直したり、チェックを外したり、近くの攻撃の行にまとまったりすると、なくなる。
/// ほかの行とまとまって同じセルに2つの値が当たったら、2つ目を写しにする。返すのは、列がなくなって残せないもの（人に見せる文字）
pub(crate) fn rescue_cells(edits: &mut SheetEdits, to: &Written) -> Vec<String> {
    let mut lost = Vec::new();
    let mut taken: HashSet<(String, String)> = HashSet::new();
    let quote = |key: &str, value: &str| {
        let what = if value == "TRUE" { "のチェック".to_string() } else { format!("「{value}」") };
        format!("{}{what}", (to.col_label)(key))
    };
    let mut out = Vec::new();
    for k in std::mem::take(&mut edits.kept) {
        match k {
            Kept::Cell { tab, row, row_id, key, value, reason } if tab == to.tab => {
                let label = (to.row_label)(&row_id);
                let gone = !to.rows.contains(row_id.as_str());
                if !to.cols.contains(&key) || (gone && row.is_none()) {
                    lost.push(format!("{label} {}", quote(&key, &value)).trim().to_string());
                    continue;
                }
                let Some(at) = row.filter(|_| gone || !taken.insert((row_id.clone(), key.clone()))) else {
                    out.push(Kept::Cell { tab, row, row_id, key, value, reason });
                    continue;
                };
                let of = if label.is_empty() { label } else { format!("（{label}）") };
                let reason =
                    if gone { format!("なくなった行{of}に書かれていた値です。{reason}") } else { format!("{of}{reason}") };
                let cells = vec![(key, value)];
                out.push(if tab == IN_MITIGATION {
                    Kept::Row { row: at, time_text: String::new(), name: String::new(), phase: String::new(), cells, reason }
                } else {
                    Kept::Line { row: at, tab, cells, reason }
                });
            }
            Kept::Row { row, time_text, name, phase, cells, reason } if to.tab == IN_MITIGATION => {
                let (cells, gone): (Vec<_>, Vec<_>) = cells.into_iter().partition(|c| to.cols.contains(&c.0));
                lost.extend(gone.iter().map(|(k, v)| {
                    [time_text.as_str(), &name, &quote(k, v)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
                }));
                if gone.is_empty() || !cells.is_empty() || [&time_text, &name, &phase].iter().any(|x| !x.is_empty()) {
                    out.push(Kept::Row { row, time_text, name, phase, cells, reason });
                }
            }
            k => out.push(k),
        }
    }
    edits.kept = out;
    merge_rows(&mut edits.kept);
    lost
}

/// 同じ行の写しを1つにまとめる（同じ場所に書くので、分かれていると後のものが先のものを消す）
pub(super) fn merge_rows(kept: &mut Vec<Kept>) {
    let mut out: Vec<Kept> = Vec::new();
    let add = |have: &mut Vec<(String, String)>, more: &[(String, String)]| {
        let new: Vec<_> = more.iter().filter(|x| have.iter().all(|y| y.0 != x.0)).cloned().collect();
        have.extend(new);
    };
    for k in kept.drain(..) {
        match &k {
            Kept::Row { row, time_text, name, phase, cells, reason } => {
                if let Some(Kept::Row { time_text: t, name: n, phase: p, cells: c, reason: r, .. }) =
                    out.iter_mut().find(|x| matches!(x, Kept::Row { row: at, .. } if at == row))
                {
                    for (have, more) in [(t, time_text), (n, name), (p, phase)] {
                        if have.is_empty() {
                            have.clone_from(more);
                        }
                    }
                    add(c, cells);
                    r.push('\n');
                    r.push_str(reason);
                    continue;
                }
            }
            Kept::Line { row, tab, cells, reason } => {
                if let Some(Kept::Line { cells: c, reason: r, .. }) =
                    out.iter_mut().find(|x| matches!(x, Kept::Line { row: at, tab: t, .. } if at == row && t == tab))
                {
                    add(c, cells);
                    if !r.contains(reason.as_str()) {
                        r.push('\n');
                        r.push_str(reason);
                    }
                    continue;
                }
            }
            _ => {}
        }
        out.push(k);
    }
    *kept = out;
}
