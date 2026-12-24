//! 表の行の中身が、書き出したときのどの行のものかを見分ける（docs/specs/sheet-sync.md の 5.7）。
//!
//! 行の ID と「書き出したときの値」は隠し列にある。人が行ごとコピーすると同じ ID が2つになり、見えている列だけを
//! 選んで並べ替えると、中身だけが動いて ID は残る。どちらも場所では分からないので、中身で見分ける。

use std::collections::{HashMap, HashSet};

/// 1つの行
#[derive(Debug, Clone, Default)]
pub(crate) struct Line {
    /// 隠し列の ID（なければ空）
    pub id: String,
    /// 今の中身（比べる項目ごとの文字。書かれていなければ空）。その行が何かを決めるもの（攻撃の時間など）を前に置く
    pub now: Vec<String>,
    /// 書き出したときの中身（隠し列が読めなければ None）
    pub was: Option<Vec<String>>,
}

/// 行の中身が、だれのものか
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Whose {
    /// ID と「書き出したときの値」のある行。人が足した行なら None
    pub from: Option<usize>,
    /// 行ごとコピーされたもの（元の行はほかにある）
    pub copy: bool,
}

/// `keys` は、その行が何かを決める項目の数（`now` の前から。大事な順）
pub(crate) fn whose(lines: &[Line], keys: usize) -> Vec<Whose> {
    let mut from: Vec<Option<usize>> = (0..lines.len()).map(|r| Some(r).filter(|r| !lines[*r].id.is_empty())).collect();
    let same = |r: usize| lines[r].was.as_ref() == Some(&lines[r].now);
    // 中身が、書き出したときのほかの行とぴったり同じになった行（並べ替えで動いた）
    let mut free: Vec<usize> = (0..lines.len()).filter(|r| !lines[*r].id.is_empty() && lines[*r].was.is_some() && !same(*r)).collect();
    let mut homes: HashMap<&Vec<String>, Vec<usize>> = HashMap::new();
    for j in free.iter().rev() {
        homes.entry(lines[*j].was.as_ref().unwrap()).or_default().push(*j);
    }
    let written = |r: &usize| lines[*r].now.iter().any(|v| !v.is_empty());
    let loose: Vec<usize> =
        (0..lines.len()).filter(|r| written(r) && !same(*r) && (lines[*r].id.is_empty() || lines[*r].was.is_some())).collect();
    let moved: HashMap<usize, usize> = loose.iter().filter_map(|r| Some((*r, homes.get_mut(&lines[*r].now)?.pop()?))).collect();
    if !moved.is_empty() {
        free.iter().for_each(|r| from[*r] = None);
        moved.iter().for_each(|(r, j)| from[*r] = Some(*j));
        let used: HashSet<usize> = moved.values().copied().collect();
        free.retain(|j| !used.contains(j));
        // 並べ替えて、さらに直した行: 残りの中から、半分以上が同じで、いちばん似ているもの
        let mut pairs: Vec<(usize, bool, usize, usize)> = Vec::new();
        for r in loose.iter().filter(|r| !moved.contains_key(r)) {
            for j in &free {
                let was = lines[*j].was.as_ref().unwrap();
                let alike = was.iter().zip(&lines[*r].now).filter(|(a, b)| !a.is_empty() && a == b).count();
                if alike * 2 >= was.iter().filter(|v| !v.is_empty()).count() {
                    pairs.push((alike, r == j, *r, *j));
                }
            }
        }
        pairs.sort_by_key(|x| std::cmp::Reverse((x.0, x.1)));
        // 似たものがなければ、もとの場所のまま
        pairs.extend(loose.iter().filter(|r| !moved.contains_key(r)).map(|r| (0, true, *r, *r)));
        for (.., r, j) in pairs {
            if from[r].is_none() && free.contains(&j) {
                from[r] = Some(j);
                free.retain(|x| *x != j);
            }
        }
    }
    // 行ごとコピーされて ID が同じ行: 何の行かを決める項目が、書き出したときのまま残っているものを、元の行とする。
    // それで決まらなければ、違いがいちばん少ないもの
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (r, j) in from.iter().enumerate() {
        if let Some(j) = j {
            groups.entry(&lines[*j].id).or_default().push(r);
        }
    }
    let edits = |r: usize| match from[r].and_then(|j| lines[j].was.as_ref()) {
        Some(was) => {
            let changed: Vec<bool> = was.iter().zip(&lines[r].now).map(|(a, b)| a != b).collect();
            (changed[..keys.min(changed.len())].to_vec(), changed.iter().filter(|x| **x).count())
        }
        None => (vec![true; keys], usize::MAX),
    };
    let mut copy: HashSet<usize> = HashSet::new();
    for rows in groups.values().filter(|x| x.len() > 1) {
        let original = rows.iter().min_by_key(|r| (edits(**r), **r));
        copy.extend(rows.iter().filter(|r| Some(*r) != original));
    }
    from.iter().enumerate().map(|(r, j)| Whose { from: *j, copy: copy.contains(&r) }).collect()
}

/// 隠し列の ID と、中身の持ち主の ID が違う行（行, 持ち主の ID。人が足したものとコピーなら空）
pub(crate) fn rehomed<'a>(lines: &'a [Line], whose: &'a [Whose]) -> impl Iterator<Item = (usize, String)> + 'a {
    lines.iter().zip(whose).enumerate().filter_map(|(r, (line, w))| {
        let id = w.from.filter(|_| !w.copy).map_or("", |j| &lines[j].id);
        (line.id != id).then(|| (r, id.to_string()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, now: &[&str], was: &[&str]) -> Line {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Line { id: id.into(), now: v(now), was: (!was.is_empty()).then(|| v(was)) }
    }

    fn from(lines: &[Line]) -> Vec<Option<usize>> {
        whose(lines, 1).iter().map(|w| w.from).collect()
    }

    #[test]
    fn contents_are_followed_when_sorted_apart_from_the_ids() {
        // ふつうに直しただけなら、場所のまま
        let plain = [line("a", &["x", "2"], &["あ", "1"]), line("b", &["い", "2"], &["い", "2"]), line("", &["う", "3"], &[])];
        assert_eq!(from(&plain), [Some(0), Some(1), None]);
        // 逆順にして、1つは名前を直し、1つ足した
        let sorted = [
            line("a", &["う", "3"], &["あ", "1"]),
            line("b", &["足した", "9"], &["い", "2"]),
            line("c", &["ん", "2"], &["う", "3"]),
            line("", &["あ", "1"], &[]),
        ];
        assert_eq!(from(&sorted), [Some(2), None, Some(1), Some(0)]);
        assert_eq!(rehomed(&sorted, &whose(&sorted, 1)).map(|x| x.1).collect::<Vec<_>>(), ["c", "", "b", "a"]);
    }

    #[test]
    fn the_least_edited_of_the_copies_is_the_original() {
        let l = [line("a", &["写し", "9"], &["あ", "1"]), line("a", &["あ", "1"], &["あ", "1"]), line("a", &["あ", "2"], &["あ", "1"])];
        let copies = |l: &[Line]| whose(l, 1).iter().map(|w| w.copy).collect::<Vec<_>>();
        assert_eq!(copies(&l), [true, false, true]);
        // 元の行のほかの項目をいくつ直していても、名前が残っていれば元の行
        let was = ["あ", "1", "x"];
        assert_eq!(copies(&[line("a", &["い", "1", "x"], &was), line("a", &["あ", "2", "y"], &was)]), [true, false]);
    }
}
