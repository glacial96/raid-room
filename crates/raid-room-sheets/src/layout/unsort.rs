//! 一部の列だけを並べ替えたものを、元の組み合わせに戻す（docs/specs/sheet-sync.md の 5.7）。
//!
//! たとえば軽減表の攻撃の列だけを並べ替えると、攻撃の名前と時間は別の行へ動き、チェックと隠し列は元の場所に残る。
//! そのまま読むと、どの行も攻撃が書き換わって見え、チェックがほかの攻撃のものになる。
//! 列ごとに「動いたか、残ったか」を中身で見分け、動いた列だけを元の行に戻してから読む。
//!
//! 見分け方は、軽減表（ここの [`unsort`]）と、列の少ない日程・コメント（`unsort_blocks.rs`）で違う。戻し方（[`restore`]）は同じ。

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;

use super::*;

/// 行が何かを決める項目の数（`Line::now` の前から。時間と名前）
const KEYS: usize = 2;
/// `Line::now` のうち、スキルの列より前の項目の数（時間・名前・区分・種類・フェーズ）。スキルの列の後ろに、メモの列が並ぶ
pub(super) const FIXED: usize = 5;

/// 並べ替えられていた行と列（色や、人の足した列の中身も一緒に戻すため）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Unsorted {
    /// 行 → その行の中身が、今ある行。動いていない行は入れない
    pub(crate) rows: HashMap<usize, usize>,
    /// 並べ替えに含まれていた列
    pub(crate) cols: HashSet<usize>,
}

impl Unsorted {
    /// `row` 行の `col` 列にあるはずの中身が、今ある行
    pub(crate) fn source(&self, row: usize, col: usize) -> usize {
        self.rows.get(&row).copied().filter(|_| self.cols.contains(&col)).unwrap_or(row)
    }
}

/// 元に戻した表
#[derive(Debug)]
pub(crate) struct Restored {
    pub grid: Grid,
    pub unsorted: Unsorted,
    /// 動かなかった列で人が直したもの（行, 項目の番号）。
    /// 並べ替えの前に直したのか、あとで見えている攻撃に直したのか分からないので、書き出したときの値に戻した
    pub unclear: Vec<(usize, usize)>,
}

/// 見分けられなかったときの理由
const UNCLEAR: &str = "一部の列だけの並べ替えで、どれがどの行のものか分かりません";

/// 並べ替えの見分けの結果
pub(crate) struct Moves {
    /// 並べ替えた列が、書き出したときと違う行
    pub homes: Vec<usize>,
    /// もとの行 → その中身が、今ある行（分かったもの）
    pub from: HashMap<usize, usize>,
    /// もとの行が分からない中身のある行
    pub other: Vec<usize>,
    /// 中身の行き先が分からない、もとの行
    pub lost: Vec<usize>,
    /// 並べ替えた列の中身は空だが、ほかの列に何か書いてある、人が足した行
    pub bare: Vec<usize>,
    /// `Line::now` の項目ごとに、並べ替えに含まれていたか
    pub moved: Vec<bool>,
}

/// 表のセルと、`Line::now` の項目の対応
pub(crate) struct Columns<'a> {
    /// 項目ごとの列の番号
    pub at: &'a [Option<usize>],
    /// それ以外の、一緒に選ばれる列（アイコン・ダメージ・軽減）
    pub free: &'a [usize],
    /// 行と項目から、書き出したときのセルの値を作る
    pub written: &'a dyn Fn(usize, usize) -> Value,
    /// 読めない値か（元の行に残して知らせるので、ここでは触らない）
    pub odd: &'a dyn Fn(usize, usize) -> bool,
}

/// 攻撃の列だけが並べ替えられていたら、元に戻した表。そうでなければ None、どれがどの行のものか決められなければ Err（理由）。
pub(super) fn unsort(grid: &Grid, lines: &[Line], columns: &Columns) -> Result<Option<Restored>, String> {
    let at = columns.at;
    if at[..KEYS].contains(&None) {
        return Ok(None);
    }
    let key = |v: &[String]| (v[0].clone(), v[1].clone());
    let was = |r: usize| lines[r].was.as_ref();
    let has_id = |r: usize| !lines[r].id.is_empty();
    // 時間か名前が、書き出したときと違う行と、書かれているもの
    let homes: Vec<usize> = (0..lines.len()).filter(|r| was(*r).is_some_and(|w| w[..KEYS] != lines[*r].now[..KEYS])).collect();
    let is_new = |r: &usize| {
        let now = &lines[*r].now;
        !has_id(*r) && now.len() >= FIXED && now[..KEYS].iter().any(|v| !v.is_empty())
    };
    let mut loose: Vec<usize> = homes.iter().copied().filter(|r| lines[*r].now[..KEYS].iter().any(|v| !v.is_empty())).collect();
    loose.extend((0..lines.len()).filter(is_new));
    // 時間も名前もほかの行のものと同じになった行（もとの行 → 今ある行）
    let mut owner: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for j in homes.iter().rev() {
        owner.entry(key(was(*j).unwrap())).or_default().push(*j);
    }
    let mut from: HashMap<usize, usize> = HashMap::new();
    let mut other: Vec<usize> = Vec::new();
    for r in loose {
        match owner.get_mut(&key(&lines[r].now)).and_then(Vec::pop) {
            Some(j) => {
                from.insert(j, r);
            }
            None => other.push(r),
        }
    }
    // 並べ替えられた鍵。時間も名前も変わった行が2つ以上あれば両方。どちらか1つだけなら、4行以上でその中身が
    // そっくり入れ替わっているとき（2、3行なら、人が直したもの）
    let differs = |r: usize, k: usize| was(r).is_some_and(|w| w[k] != lines[r].now[k]);
    let both = from.values().filter(|r| (0..KEYS).all(|k| differs(**r, k))).count() >= 2;
    let mut sorted = [true; KEYS];
    if !both {
        let shuffled = (0..KEYS).find_map(|k| shuffled(lines, &homes, k).map(|x| (k, x)));
        let Some((key, x)) = shuffled else { return Ok(None) };
        sorted = std::array::from_fn(|k| k == key);
        from = x;
        other = (0..lines.len()).filter(is_new).collect();
    }

    // 列ごとに、動いたか残ったか（もとの2つの行で値の違うところだけで比べる）
    let blank = String::new();
    let value = |r: usize, k: usize| was(r).map_or(&blank, |w| &w[k]);
    let votes: Vec<(usize, usize)> = (0..at.len())
        .map(|k| {
            let rows = from.iter().filter(|(j, r)| value(**j, k) != value(**r, k));
            rows.fold((0, 0), |(stay, moved), (j, r)| {
                let now = &lines[*r].now[k];
                (stay + usize::from(now == value(*r, k)), moved + usize::from(now == value(*j, k)))
            })
        })
        .collect();
    let is_key = |k: usize| k < KEYS && sorted[k];
    if votes.iter().enumerate().all(|(k, (stay, moved))| is_key(k) || stay <= moved) {
        return Ok(None); // 見えている列が全部動いた（`whose` が見分ける）か、残った列がない
    }
    let skills = votes[FIXED..].iter().fold((0, 0), |a, v| (a.0 + v.0, a.1 + v.1));
    let moved: Vec<bool> = votes
        .iter()
        .enumerate()
        .map(|(k, (stay, moved))| match stay.cmp(moved) {
            _ if k < KEYS => sorted[k],
            std::cmp::Ordering::Equal => k < FIXED || skills.1 > skills.0,
            o => o.is_lt(),
        })
        .collect();

    // 並べ替えて、さらに時間か名前を直した行: 残りの中で、どちらかが同じもの
    let mut lost: Vec<usize> = homes.iter().copied().filter(|j| !from.contains_key(j)).collect();
    let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
    for r in &other {
        for j in &lost {
            // 時間が同じほうを先に、次に元の場所のものを
            let alike = [2, 1].iter().enumerate().map(|(k, n)| if lines[*r].now[k] == *value(*j, k) { *n } else { 0 }).sum::<usize>();
            if alike > 0 && (has_id(*r) || !lines[*r].now[0].is_empty()) {
                pairs.push((alike * 2 + usize::from(r == j), *r, *j));
            }
        }
    }
    pairs.sort_by_key(|p| std::cmp::Reverse(p.0));
    pairs.extend(other.iter().map(|r| (0, *r, *r))); // どれとも似ていなければ、元の場所のもの
    for (_, r, j) in pairs {
        if other.contains(&r) && lost.contains(&j) {
            from.insert(j, r);
            other.retain(|x| *x != r);
            lost.retain(|x| *x != j);
        }
    }
    restore(grid, lines, columns, Moves { homes, from, other, lost, bare: Vec::new(), moved }).map(Some)
}

/// 動いた列だけを、元の行に戻す
pub(super) fn restore(grid: &Grid, lines: &[Line], columns: &Columns, moves: Moves) -> Result<Restored, String> {
    let Moves { homes, mut from, mut other, mut lost, bare, moved } = moves;
    let at = columns.at;
    let has_id = |r: usize| !lines[r].id.is_empty();
    let was = |r: usize, k: usize| lines[r].was.as_ref().map_or("", |w| &w[k]);
    // どの行のものでもない中身（人が足した行）: チェックは、人が足した行のどれかに残っている
    let mut slots: Vec<usize> = from.values().chain(&other).copied().filter(|r| !has_id(*r)).collect();
    if other.len() > slots.len() {
        slots.extend(bare);
    }
    slots.sort_unstable();
    // 残った列の中身が同じ行どうしなら、どちらのものでも変わらない
    let differ = |a: usize, b: usize| (0..at.len()).any(|k| !moved[k] && lines[a].now[k] != lines[b].now[k]);
    let typed_over = other.iter().any(|r| has_id(*r));
    match (other.as_slice(), lost.as_slice()) {
        ([r], [j]) if typed_over && slots.is_empty() => {
            from.insert(*j, *r);
            lost.clear();
        }
        (_, [_, ..]) if typed_over => return Err(UNCLEAR.into()),
        _ if other.len() > slots.len() || (!other.is_empty() && slots != other && slots.iter().any(|r| differ(slots[0], *r))) => {
            return Err(UNCLEAR.into());
        }
        _ if slots != other => {
            other.sort_unstable();
            from.extend(slots.iter().copied().zip(other.iter().copied()));
        }
        _ => from.extend(other.iter().map(|r| (*r, *r))),
    }

    // 残りの場所の中身は、時間も名前も消された行にある（攻撃を消した行と、人が足した行の、もとの空きの行）
    let places = || homes.iter().chain(&slots).copied().collect::<BTreeSet<usize>>();
    let used: HashSet<usize> = from.values().copied().collect();
    let (mut to, mut cleared) = (places(), places());
    to.retain(|r| !from.contains_key(r));
    cleared.retain(|r| !used.contains(r));
    let still: Vec<usize> = to.intersection(&cleared).copied().collect();
    from.extend(still.iter().map(|r| (*r, *r)));
    to.retain(|r| !still.contains(r));
    cleared.retain(|r| !still.contains(r));
    from.extend(to.into_iter().zip(cleared));
    let rows: HashMap<usize, usize> = from.into_iter().filter(|(j, r)| j != r).collect();

    let span = |on: bool| (0..at.len()).filter(|k| moved[*k] == on).filter_map(|k| at[k]).collect::<HashSet<usize>>();
    let (moving, staying) = (&span(true) | &columns.free.iter().copied().collect(), span(false));
    let ends = (moving.iter().min().copied().unwrap_or(0), moving.iter().max().copied().unwrap_or(0));
    // 並べ替えた列にはさまれた、人の足した列も動いている
    let cols: HashSet<usize> = (ends.0..=ends.1).filter(|c| !staying.contains(c)).collect();

    let mut out = grid.clone();
    let mut unclear = Vec::new();
    let mut put = |r: usize, c: usize, v: Value| {
        let line = &mut out[r];
        if line.len() <= c {
            line.resize(c + 1, Value::Null);
        }
        line[c] = v;
    };
    let mut order: Vec<(&usize, &usize)> = rows.iter().collect();
    order.sort_unstable();
    for (r, source) in order {
        for (k, c) in at.iter().enumerate().filter_map(|(k, c)| Some((k, (*c)?))) {
            if cols.contains(&c) {
                // 読み取れなかった行の印は、アプリが書いたもの（フェーズの名前ではない）
                let v = grid[*source].get(c).filter(|v| cell_str(v) != KEPT_ROW_LABEL).cloned().unwrap_or(Value::Null);
                put(*r, c, v);
            } else if has_id(*r) && lines[*r].now[k] != was(*r, k) && !(columns.odd)(*r, k) {
                unclear.push((*r, k));
                put(*r, c, (columns.written)(*r, k));
            }
        }
    }
    Ok(Restored { grid: out, unsorted: Unsorted { rows, cols }, unclear })
}

/// スキルの列の、読めない値か。使っているセルは「on …」の形
pub(super) fn is_odd(now: &str) -> bool {
    !now.is_empty() && !now.starts_with("on ")
}

/// `homes` の行で、`key` 番目の項目だけが、行のあいだでそっくり入れ替わっていれば、もとの行 → 今ある行
fn shuffled(lines: &[Line], homes: &[usize], key: usize) -> Option<HashMap<usize, usize>> {
    let was = |r: usize| lines[r].was.as_ref().unwrap();
    if homes.len() < 4 || homes.iter().any(|r| (0..KEYS).any(|k| k != key && was(*r)[k] != lines[*r].now[k])) {
        return None;
    }
    let mut left: HashMap<&String, Vec<usize>> = HashMap::new();
    for j in homes.iter().rev() {
        left.entry(&was(*j)[key]).or_default().push(*j);
    }
    homes.iter().map(|r| Some((left.get_mut(&lines[*r].now[key])?.pop()?, *r))).collect()
}
