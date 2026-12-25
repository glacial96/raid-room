//! 日程とコメントで、一部の列だけを並べ替えたものを見分ける（docs/specs/sheet-sync.md の 5.7）。
//!
//! どの列を選んで並べ替えたかは決まっていないので、隣り合う列の組を全部試す。列の組の中身が、行のあいだで
//! 入れ替わっているものを探し、その組と一緒に動いた列を左右に広げる。戻し方は軽減表と同じ（`unsort.rs`）。

use std::collections::{HashMap, HashSet};

use super::unsort::{Columns, Moves, Restored, restore};
use super::*;

/// 表の種類ごとの決まり
pub(crate) struct Block<'a> {
    /// 何の行かが分かる項目（日付・内容）。`Line::now` の番号
    pub name: usize,
    /// その項目だけが動いていたとき、何行からを並べ替えとみなすか（それより少なければ、人が直したもの）
    pub alone: usize,
    /// それだけが動いていても並べ替えとみなす、ほかの項目（出欠のように、1列だけを人がよく付け替えるものは入れない）
    pub lone: &'a [usize],
    /// これらの行の `name` の変わり方が、並べ替えではなく、まとめてずらしたものか
    pub shifted: &'a dyn Fn(&[usize]) -> bool,
}

/// 名前の項目が動いていないとき、何行からを並べ替えとみなすか
const UNNAMED_ROWS: usize = 3;

/// 列の組が並べ替えられたとみたときの、行の対応
struct Guess<'a> {
    /// 隣り合う列の組（`Line::now` の番号）
    block: &'a [usize],
    /// もとの行 → 今ある行。同じ中身の行がほかにないものだけ
    sure: Vec<(usize, usize)>,
    matched: usize,
    lost: usize,
}

/// 一部の列だけが並べ替えられていたら、元に戻した表。そうでなければ None、どれがどの行のものか決められなければ Err（理由）
pub(crate) fn unsort_blocks(grid: &Grid, lines: &[Line], columns: &Columns, rule: &Block) -> Result<Option<Restored>, String> {
    let mut order: Vec<usize> = (0..columns.at.len()).filter(|k| columns.at[*k].is_some()).collect();
    order.sort_by_key(|k| columns.at[*k]);
    let blocks = (0..order.len()).flat_map(|a| (a + 1..=order.len()).map(move |b| (a, b)));
    let guesses = blocks.filter(|(a, b)| b - a < order.len()).filter_map(|(a, b)| guess(lines, &order[a..b], rule));
    // 名前の項目が動いたとみるものを先に。次に、合う行の多いもの、合わない行の少ないもの、列の多いもの
    let best = guesses.max_by_key(|g| (g.block.contains(&rule.name), g.matched, std::cmp::Reverse(g.lost), g.block.len()));
    let Some(best) = best else { return Ok(None) };
    let Some(moved) = moved_columns(lines, &order, &best) else { return Ok(None) };
    let moves = pair_rows(lines, &moved, best.block, rule);
    if moves.from.iter().all(|(j, r)| j == r) {
        return Ok(None);
    }
    restore(grid, lines, columns, moves).map(Some)
}

fn was(lines: &[Line], r: usize, k: usize) -> &str {
    lines[r].was.as_ref().map_or("", |w| &w[k])
}

/// 列の組の、今の中身と、書き出したときの中身
fn now_of<'a>(lines: &'a [Line], r: usize, block: &[usize]) -> Vec<&'a str> {
    block.iter().map(|k| lines[r].now[*k].as_str()).collect()
}

fn was_of<'a>(lines: &'a [Line], r: usize, block: &[usize]) -> Vec<&'a str> {
    block.iter().map(|k| was(lines, r, *k)).collect()
}

/// 列の組の中身が変わった行と、中身のもとの行を探す行（変わった行と、人が足した行）
fn changed_rows(lines: &[Line], block: &[usize], name: usize) -> (Vec<usize>, Vec<usize>) {
    let homes: Vec<usize> = (0..lines.len())
        .filter(|r| !lines[*r].id.is_empty() && lines[*r].was.is_some() && now_of(lines, *r, block) != was_of(lines, *r, block))
        .collect();
    // 名前の項目が空なら、消したもの
    let written = |r: usize| match block.contains(&name) {
        true => !lines[r].now[name].is_empty(),
        false => !lines[r].id.is_empty() || now_of(lines, r, block).iter().any(|v| !v.is_empty()),
    };
    let added = (0..lines.len()).filter(|r| lines[*r].id.is_empty() && !lines[*r].now.is_empty());
    let loose = homes.iter().copied().chain(added).filter(|r| written(*r)).collect();
    (homes, loose)
}

/// 列の組が並べ替えられたとみてよければ、行の対応
fn guess<'a>(lines: &[Line], block: &'a [usize], rule: &Block) -> Option<Guess<'a>> {
    let (homes, loose) = changed_rows(lines, block, rule.name);
    let mut rows: HashMap<Vec<&str>, (Vec<usize>, Vec<usize>)> = HashMap::new();
    homes.iter().for_each(|j| rows.entry(was_of(lines, *j, block)).or_default().0.push(*j));
    loose.iter().for_each(|r| rows.entry(now_of(lines, *r, block)).or_default().1.push(*r));
    let matched: usize = rows.values().map(|(j, r)| j.len().min(r.len())).sum();
    if matched == 0 {
        return None;
    }
    let sure: Vec<(usize, usize)> = rows.values().filter(|(j, r)| j.len() == 1 && r.len() == 1).map(|(j, r)| (j[0], r[0])).collect();
    let lost = homes.len() - matched;
    let differs = |r: usize, k: usize| was(lines, r, k) != lines[r].now[k];
    let named = block.contains(&rule.name) && homes.iter().any(|r| differs(*r, rule.name));
    let accepted = if named {
        let cleared = homes.iter().filter(|r| lines[**r].now[rule.name].is_empty()).count();
        // ほかの項目も一緒に動いた行があれば、1行でも並べ替え
        let together = sure.iter().any(|(j, r)| block.iter().filter(|k| was(lines, *j, **k) != was(lines, *r, **k)).count() > 1);
        // 1行だけなら、消したものがあると「1つを消して、1つをその日に直した」のと見分けられないので、直したものとして読む
        let enough = matched >= 2 && (together || matched >= rule.alone) || cleared == 0 && (together || rule.alone == 1);
        let whole = lost <= cleared && enough;
        whole || (matched >= 2 && !(rule.shifted)(&homes))
    } else {
        // 変わった項目だけで決める（隣の、変わっていない列で見え方が変わらないように）
        let varied: Vec<usize> = block.iter().copied().filter(|k| homes.iter().any(|r| differs(*r, *k))).collect();
        let several = varied.len() > 1 || varied.iter().all(|k| rule.lone.contains(k));
        several && matched >= UNNAMED_ROWS && lost * 4 <= matched && looks_sorted(lines, &homes, &varied)
    };
    accepted.then_some(Guess { block, sure, matched, lost })
}

/// `homes` の行が、並べ替えたあとのように、どれかの項目の同じ値どうしで集まったか。
/// 2種類の中身しかなくて前から集まっていたなら、人が付け替えただけかもしれないので、違うとみなす。
/// 3種類以上の中身が4行以上で入れ替わったなら、集まっていなくても（曜日など、ここで見ない列での）並べ替え
fn looks_sorted(lines: &[Line], homes: &[usize], block: &[usize]) -> bool {
    let (Some(first), Some(last)) = (homes.first(), homes.last()) else { return false };
    let rows: Vec<usize> = (*first..=*last).filter(|r| lines[*r].was.is_some()).collect();
    let several = homes.iter().map(|r| now_of(lines, *r, block)).collect::<HashSet<_>>().len() > 2;
    let gathered = |v: Vec<&str>| v.chunk_by(|a, b| a == b).count() == v.iter().collect::<HashSet<_>>().len();
    several && homes.len() > UNNAMED_ROWS
        || block.iter().any(|k| {
            let now: Vec<&str> = rows.iter().map(|r| lines[*r].now[*k].as_str()).collect();
            let before: Vec<&str> = rows.iter().map(|r| was(lines, *r, *k)).collect();
            now != before && gathered(now) && (several || !gathered(before))
        })
}

/// 列の組と一緒に動いた列（`Line::now` の項目ごと）。残った列がなければ None（`whose` が見分ける）
fn moved_columns(lines: &[Line], order: &[usize], guess: &Guess) -> Option<Vec<bool>> {
    // 列ごとの、動いたとみえる行の数 − 残ったとみえる行の数（もとの2つの行で値の違うところだけで比べる）
    let lean = |k: usize| -> i64 {
        let vote = |added: bool| -> Vec<i64> {
            let rows = guess.sure.iter().filter(|(j, r)| lines[*r].id.is_empty() == added && was(lines, *j, k) != was(lines, *r, k));
            let one = |(j, r): &(usize, usize)| {
                let now = &lines[*r].now[k];
                i64::from(now == was(lines, *j, k)) - i64::from(now == was(lines, *r, k))
            };
            rows.map(one).collect()
        };
        // 人が足した行は、もとの値がないので、ほかに比べる行がないときだけ見る
        let known = vote(false);
        if known.iter().any(|v| *v != 0) { known } else { vote(true) }.iter().sum()
    };
    let leans: Vec<i64> = order.iter().map(|k| lean(*k)).collect();
    // 並べ替えで選ぶのは続いた列なので、組の左右に、合計がいちばん大きくなるところまで広げる
    let reach = |side: &mut dyn Iterator<Item = i64>| {
        let (mut sum, mut best) = (0, (0, 0));
        for (n, v) in side.enumerate() {
            sum += v;
            if sum > best.0 {
                best = (sum, n + 1);
            }
        }
        best.1
    };
    let start = order.iter().position(|k| *k == guess.block[0])?;
    let end = start + guess.block.len();
    let start_at = start - reach(&mut leans[..start].iter().rev().copied());
    let end_at = end + reach(&mut leans[end..].iter().copied());
    let inside = start_at..end_at;
    if !leans.iter().enumerate().any(|(i, v)| !inside.contains(&i) && *v < 0) {
        return None;
    }
    let mut moved = vec![false; lines.iter().map(|l| l.now.len()).max().unwrap_or(0)];
    order[inside].iter().for_each(|k| moved[*k] = true);
    Some(moved)
}

/// 動いた列の中身が、どの行のものか
fn pair_rows(lines: &[Line], moved: &[bool], block: &[usize], rule: &Block) -> Moves {
    let all: Vec<usize> = (0..moved.len()).filter(|k| moved[*k]).collect();
    let (homes, mut other) = changed_rows(lines, &all, rule.name);
    let mut lost = homes.clone();
    let mut from: HashMap<usize, usize> = HashMap::new();
    let mut settle = |r: usize, j: usize, other: &mut Vec<usize>, lost: &mut Vec<usize>| {
        from.insert(j, r);
        other.retain(|x| *x != r);
        lost.retain(|x| *x != j);
    };
    // 動いた列が全部同じもの
    for r in other.clone() {
        if let Some(j) = lost.iter().copied().find(|j| now_of(lines, r, &all) == was_of(lines, *j, &all)) {
            settle(r, j, &mut other, &mut lost);
        }
    }
    // 並べ替えて、さらに直した行: 見分けに使った列が同じもの、次に、ほかの列が似たもの。相手が1つに決まるときだけ
    let alike = |r: usize, j: usize| {
        let same = |k: &&usize| !lines[r].now[**k].is_empty() && lines[r].now[**k] == was(lines, j, **k);
        let whole = now_of(lines, r, block) == was_of(lines, j, block);
        all.iter().filter(same).count() + if whole { all.len() } else { 0 }
    };
    loop {
        let pairs: Vec<(usize, usize, usize)> =
            other.iter().flat_map(|r| lost.iter().map(|j| (alike(*r, *j), *r, *j))).filter(|p| p.0 > 0).collect();
        let best = |p: &&(usize, usize, usize)| pairs.iter().all(|q| q == *p || q.0 < p.0 || (q.1 != p.1 && q.2 != p.2));
        let Some((_, r, j)) = pairs.iter().filter(best).max().copied() else { break };
        settle(r, j, &mut other, &mut lost);
    }
    // 並べ替えた範囲の外なら、その場で直したもの
    let sorted: Vec<usize> = from.iter().filter(|(j, r)| j != r).flat_map(|(j, r)| [*j, *r]).collect();
    if let (Some(first), Some(last)) = (sorted.iter().min(), sorted.iter().max()) {
        for r in other.clone() {
            if !(*first..=*last).contains(&r) && lost.contains(&r) {
                from.insert(r, r);
                other.retain(|x| *x != r);
                lost.retain(|x| *x != r);
            }
        }
    }
    let bare = |r: &usize| {
        let line = &lines[*r];
        line.id.is_empty() && line.now.iter().any(|v| !v.is_empty()) && moved[rule.name] && line.now[rule.name].is_empty()
    };
    let bare = (0..lines.len()).filter(bare).collect();
    Moves { homes, from, other, lost, bare, moved: moved.to_vec() }
}

/// 一部の列だけが並べ替えられていたときの知らせの、1行目（どのタブも同じ形）
pub(super) fn unsorted_text(tab: &str, all: &str) -> String {
    format!("{tab}の一部の列だけの並べ替えを、元に戻しました。次は{all}を全部選んでください")
}

/// そのあとに並べるものの見出し
pub(super) const UNSORTED_UNREAD: &str = "\n取り込んでいないもの（入れ直してください）:";

/// 一部の列だけが並べ替えられていたときの知らせ。2行目から、取り込まなかったもの（`unclear`: 行と、`Line::now` の番号）を、
/// 見えていた行ごとに並べる。
/// `what` は1行が何か、`all` は、並べ替えるときに選ぶ列、`dropped` は、並べ替えと一緒に消したとみなしたもの
pub(crate) fn block_notice(
    (tab, what): (&str, &str),
    all: &str,
    unclear: &[(usize, usize)],
    dropped: &[String],
    row: impl Fn(usize) -> String,
    item: impl Fn(usize, usize) -> String,
) -> Notice {
    let mut text = unsorted_text(tab, all);
    if !dropped.is_empty() {
        text.push_str(&format!("\n消した{what}: {}", dropped.join("、")));
    }
    if !unclear.is_empty() {
        text.push_str(UNSORTED_UNREAD);
    }
    for x in unclear.chunk_by(|a, b| a.0 == b.0) {
        let items: Vec<String> = x.iter().map(|(r, k)| item(*r, *k)).collect();
        text.push_str(&format!("\n{}: {}", row(x[0].0), items.join("、")));
    }
    text.into()
}

/// 元に戻した表で、名前の項目（`name` の列）が空になった行の、書き出したときの名前
pub(crate) fn dropped_names(x: &Restored, lines: &[Line], rule: &Block, name: usize) -> Vec<String> {
    let mut rows: Vec<usize> = x.unsorted.rows.keys().copied().collect();
    rows.sort_unstable();
    let empty = |r: &usize| x.grid[*r].get(name).is_none_or(|v| cell_str(v).is_empty());
    rows.into_iter().filter(empty).map(|r| was(lines, r, rule.name).to_string()).filter(|v| !v.is_empty()).collect()
}
