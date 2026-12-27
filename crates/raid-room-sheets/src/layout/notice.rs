//! 人の編集についての知らせ（読み取れなかった、読み替えた、など）。場所（タブ・行・列）は、文にしないで持つ。
//! 同期で行や列が並べ直されるので、書き出したあとの場所に直してから見せる（`SheetEdits::follow`）

use std::fmt;

use super::*;

/// 人の編集についての知らせ（どこの、何が）
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    spot: Option<Spot>,
    why: String,
}

/// 書かれていた場所
#[derive(Debug, Clone, PartialEq)]
struct Spot {
    /// どのタブか（`IN_…`）
    tab: &'static str,
    /// 行（0始まり）。None = 同期で、その行がなくなった
    row: Option<usize>,
    /// 列（0始まり）。None = 行の全体のこと
    col: Option<usize>,
}

impl Notice {
    /// 行のこと
    pub fn row(tab: &'static str, row: usize, why: impl Into<String>) -> Self {
        Self { spot: Some(Spot { tab, row: Some(row), col: None }), why: why.into() }
    }

    /// タブのこと（なくなった行・列に書かれていたものなど、場所を言えないもの）
    pub(crate) fn tab(tab: &'static str, why: impl Into<String>) -> Self {
        Self { spot: Some(Spot { tab, row: None, col: None }), why: why.into() }
    }

    /// 1つのセルのこと
    pub fn cell(tab: &'static str, row: usize, col: usize, why: impl Into<String>) -> Self {
        Self { spot: Some(Spot { tab, row: Some(row), col: Some(col) }), why: why.into() }
    }
}

impl SheetEdits {
    /// `tab` の知らせだけを取り出す（ここには残さない）
    /// 軽減表についての知らせ（部屋のタブのものは [`Self::take_notices`] で別に出すので、二重にしない）
    pub(crate) fn plan_notes(&self) -> Vec<Notice> {
        let room = |n: &&Notice| n.spot.as_ref().is_some_and(|s| [IN_SCHEDULE, IN_MEMBERS].contains(&s.tab));
        self.notes.iter().filter(|n| !room(n)).cloned().collect()
    }

    pub(crate) fn take_notices(&mut self, tab: &str) -> Vec<Notice> {
        let of = |n: &mut Notice| n.spot.as_ref().is_some_and(|s| s.tab == tab);
        self.warnings.extract_if(.., of).chain(self.notes.extract_if(.., of)).collect()
    }
}

/// 場所のない知らせ
impl From<String> for Notice {
    fn from(why: String) -> Self {
        Self { spot: None, why }
    }
}

impl Spot {
    /// 人に見せる場所（「D12」「コメントの 3行目」）。なくなった行なら、タブの名前だけ
    fn name(&self) -> String {
        let tab = match self.tab {
            IN_COMMENTS => "コメント",
            IN_MEMBERS => "メンバー",
            IN_SCHEDULE => "日程",
            IN_MITIGATION => "軽減表",
            other => other,
        };
        let of = if self.tab == IN_MITIGATION { String::new() } else { format!("{tab}の ") };
        match (self.row, self.col) {
            (Some(r), Some(c)) => format!("{of}{}{}", a1_col(c), r + 1),
            (Some(r), None) => format!("{of}{}行目", r + 1),
            (None, _) => tab.to_string(),
        }
    }
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.spot {
            Some(s) => write!(f, "{}: {}", s.name(), self.why),
            None => f.write_str(&self.why),
        }
    }
}

impl SheetEdits {
    /// `tab` の知らせの場所を、書き出したあとの場所に直す。`row` と `col` は、もとの番号から今の番号（なくなったら None）
    pub fn follow(&mut self, tab: &str, row: impl Fn(usize) -> Option<usize>, col: impl Fn(usize) -> Option<usize>) {
        for s in self.warnings.iter_mut().chain(&mut self.notes).filter_map(|w| w.spot.as_mut()).filter(|s| s.tab == tab) {
            s.row = s.row.and_then(&row);
            s.col = s.col.and_then(&col);
        }
    }
}

/// 人に見せる文。同じ理由のセルは1つにまとめる
pub fn notice_texts(notices: &[Notice]) -> Vec<String> {
    let mut groups: Vec<(Vec<String>, &Notice)> = Vec::new();
    for w in notices {
        let cell = w.spot.as_ref().filter(|s| s.row.is_some() && s.col.is_some());
        let same = |g: &&mut (Vec<String>, &Notice)| {
            let tab = |w: &Notice| w.spot.as_ref().map(|s| s.tab);
            !g.0.is_empty() && g.1.why == w.why && tab(g.1) == tab(w)
        };
        match (cell, groups.iter_mut().find(same)) {
            // 同期をやり直すと、同じ知らせがもう一度出る
            (Some(s), Some(g)) if g.0.contains(&s.name()) => {}
            (Some(s), Some(g)) => g.0.push(s.name()),
            _ => groups.push((cell.map(Spot::name).into_iter().collect(), w)),
        }
    }
    groups.into_iter().map(|(cells, w)| if cells.is_empty() { w.to_string() } else { format!("{}: {}", cells.join("・"), w.why) }).collect()
}
