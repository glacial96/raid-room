//! 読むだけの「担当」タブに、人が書いたものを見つける（docs/specs/sheet-sync.md の 5.9）。
//!
//! 「担当」は毎回作り直すので、書かれたものは取り込めない。黙って消さないように、書かれた場所のセルのメモに移して知らせる。
//! アプリが書いたとおりのままかは、書いたときの中身の要約（タブの印にある）で見分ける。スキル定義の違う版が書いたタブを、
//! 人が書いたものと取り違えないため。

use std::collections::HashSet;

use serde_json::Value;

use super::guide::{DUTY_TABLE_HEAD, DUTY_WIDTH, duty_corner};
use crate::layout::{Grid, a1_col, cell_str};

pub(super) type Text = Vec<Vec<String>>;

/// 「担当」タブに人が書いたもの
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Written {
    /// 書かれていたセル（「B5」）
    pub(super) cell: String,
    pub(super) text: String,
    pub(super) place: Place,
}

/// 書かれたものが、アプリの書いたもののどこにあたるか
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// 表（`expected`）のセル（0始まり）。どの行でもなければ、その人の見出し
    Table(usize, usize),
    /// 左の名前の列の、この行（タブの行。0始まり）
    Margin(usize),
    /// 上の案内
    Guide,
}

/// 書くセル（API の形）の文字
pub(super) fn text_of(rows: &[Vec<Value>]) -> Text {
    let text = |c: &Value| c["userEnteredValue"]["stringValue"].as_str().unwrap_or_default().to_string();
    rows.iter().map(|r| r.iter().map(text).collect()).collect()
}

/// 案内の行と名前の列まで付けた「担当」タブ（今の版の形）の、表の外の文字と場所
pub(super) fn frame_text(rows: &[Vec<Value>]) -> Vec<((usize, usize), String)> {
    let (top, left) = duty_corner(u32::MAX);
    let cells = text_of(rows).into_iter().enumerate().flat_map(|(r, row)| row.into_iter().enumerate().map(move |(c, v)| ((r, c), v)));
    cells.filter(|((r, c), v)| (*r < top || *c < left) && !v.is_empty()).collect()
}

/// 中身の要約（空のセルの数の違いは見ない。FNV-1a）
pub(super) fn digest(rows: &Text) -> String {
    let cells = rows.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().map(move |(c, v)| (r, c, v)));
    let text: String = cells.filter(|x| !x.2.is_empty()).map(|(r, c, v)| format!("{r},{c},{v}\n")).collect();
    format!("{:016x}", text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)))
}

/// 今の「担当」タブを読んだもの
pub(super) struct Read {
    pub(super) written: Vec<Written>,
    /// タブの文字。人が書いたものを除いて、アプリの書いた中身に戻してある（付けた色を、元の行のものとして読むため）
    pub(super) clean: Text,
    /// 表の始まり（メンバーの見出しの行, 左の列）
    pub(super) corner: (usize, usize),
}

/// 今のタブを、アプリの書いたものと人が書いたものに分ける。
/// `expected` は前に書いた表（正本から作り直したもの。案内の行と名前の列は除く）、`frame` は表の外にアプリが書いた文字（行・列は
/// 今の版のタブの場所）、`wrote` は書いたときの要約（なければ空）、`version` は書いた版
pub(super) fn read(expected: &Text, frame: &[((usize, usize), String)], now: &Grid, wrote: &str, version: u32) -> Read {
    let mut clean: Text = now.iter().map(|r| r.iter().map(cell_str).collect()).collect();
    let usual = duty_corner(version);
    if digest(&clean) == wrote {
        return Read { written: Vec::new(), clean, corner: usual };
    }
    let corner = find_corner(expected, &clean).unwrap_or(usual);
    let (top, left) = corner;
    let table: Text = clean.iter().skip(top).map(|r| r.get(left..).unwrap_or_default().to_vec()).collect();
    let (mut written, table) = written(expected, table, corner);
    // 表の外（上の案内と、左の名前）。行や列が挿入されると動くので、場所でなく文字で見分ける
    for (r, row) in clean.iter_mut().enumerate() {
        let outside = if r < top { row.len() } else { left.min(row.len()) };
        for (c, text) in row[..outside].iter_mut().enumerate() {
            if text.is_empty() || frame.iter().any(|f| f.1 == *text) {
                continue;
            }
            // 名前を書き換えたなら、元の名前に戻す
            let was = frame.iter().find(|f| f.0 == (r, c) && corner == usual).map(|f| f.1.clone()).unwrap_or_default();
            // メモは書いたセルに付ける。挿入した行や列なら、その端に
            let place = if r < top { Place::Guide } else { Place::Margin(r) };
            written.push(Written { cell: format!("{}{}", a1_col(c), r + 1), text: std::mem::replace(text, was), place });
        }
    }
    clean.resize(clean.len().max(top + table.len()), Vec::new());
    for (row, body) in clean[top..].iter_mut().zip(table) {
        row.resize(left, String::new());
        row.extend(body);
    }
    Read { written, clean, corner }
}

/// 今の表の始まり。上や左に行・列が挿入されていても、最初に見つかるメンバーの見出しから分かる
fn find_corner(expected: &Text, now: &Text) -> Option<(usize, usize)> {
    let heads = expected.first()?;
    now.iter().enumerate().find_map(|(r, row)| {
        let mut named = heads.iter().enumerate().filter(|h| !h.1.is_empty());
        named.find_map(|(home, name)| Some((r, row.iter().position(|v| v == name)?.checked_sub(home)?)))
    })
}

/// 表（`now`。案内の行と名前の列は除いたもの）に人が書いたものと、それを除いた表。`corner` は表の始まり（セルの番地に使う）
fn written(expected: &Text, mut now: Text, corner: (usize, usize)) -> (Vec<Written>, Text) {
    let name = |r: usize, c: usize| format!("{}{}", a1_col(corner.1 + c), corner.0 + r + 1);
    let get = |t: &Text, r: usize, c: usize| t.get(r).and_then(|x| x.get(c)).cloned().unwrap_or_default();
    let three = |t: &Text, r: usize, c: usize| std::array::from_fn::<_, DUTY_WIDTH, _>(|i| get(t, r, c + i));
    let heads: Vec<(usize, String)> =
        (0..expected.first().map_or(0, Vec::len)).step_by(DUTY_WIDTH).map(|c| (c, get(expected, 0, c))).collect();
    // 行や列が挿入されていても、見出しの名前で場所を探す
    let top = now.iter().position(|r| r.iter().any(|v| heads.iter().any(|h| !h.1.is_empty() && *v == h.1))).unwrap_or(0);
    let mut used: HashSet<usize> = HashSet::new();
    let mut place = |home: usize, name: &str| {
        let named = |c: usize| get(&now, top, c) == name;
        let width = now.get(top).map_or(0, Vec::len);
        let c = if named(home) { home } else { (0..width).find(|c| named(*c) && !used.contains(c)).unwrap_or(home) };
        used.insert(c);
        c
    };
    let groups: Vec<(usize, usize)> = heads.iter().map(|(home, name)| (*home, place(*home, name))).collect();
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut fixes: Vec<((usize, usize), String)> = Vec::new();
    for (home, c0) in groups {
        // 今の行 → アプリの書いた行。見出しは場所で、下は中身で（同じ行、なければいちばん似た行）
        let mut left: Vec<usize> =
            (DUTY_TABLE_HEAD..expected.len()).filter(|r| three(expected, *r, home).iter().any(|v| !v.is_empty())).collect();
        let mut pairs: Vec<(usize, Option<usize>)> = (0..DUTY_TABLE_HEAD).map(|i| (top + i, Some(i))).collect();
        let mut rest: Vec<usize> = (0..top).chain(top + DUTY_TABLE_HEAD..now.len()).collect();
        rest.retain(|r| match left.iter().position(|e| three(expected, *e, home) == three(&now, *r, c0)) {
            Some(i) => {
                pairs.push((*r, Some(left.remove(i))));
                false
            }
            None => three(&now, *r, c0).iter().any(|v| !v.is_empty()),
        });
        for r in rest {
            let alike =
                |e: &usize| three(expected, *e, home).iter().zip(three(&now, r, c0)).filter(|(a, b)| !b.is_empty() && *a == b).count();
            let best = left.iter().copied().filter(|e| alike(e) > 0).max_by_key(|e| (alike(e), std::cmp::Reverse(e.abs_diff(r))));
            left.retain(|e| Some(*e) != best);
            pairs.push((r, best));
        }
        for (r, e) in pairs {
            for i in 0..DUTY_WIDTH {
                seen.insert((r, c0 + i));
                let (text, app) = (get(&now, r, c0 + i), e.map(|e| get(expected, e, home + i)).unwrap_or_default());
                if text != app {
                    fixes.push(((r, c0 + i), app));
                }
                if !text.is_empty() && fixes.last().is_some_and(|f| f.0 == (r, c0 + i)) {
                    out.push(Written {
                        cell: name(r, c0 + i),
                        text,
                        place: e.map_or(Place::Table(0, home), |e| Place::Table(e, home + i)),
                    });
                }
            }
        }
    }
    // だれの列でもないところ
    let last = heads.last().map_or(0, |h| h.0);
    for (r, row) in now.iter().enumerate() {
        for (c, text) in row.iter().enumerate().filter(|(c, v)| !v.is_empty() && !seen.contains(&(r, *c))) {
            out.push(Written { cell: name(r, c), text: text.clone(), place: Place::Table(0, last) });
        }
    }
    for ((r, c), app) in fixes {
        if now.len() <= r {
            now.resize(r + 1, Vec::new());
        }
        if now[r].len() <= c {
            now[r].resize(c + 1, String::new());
        }
        now[r][c] = app;
    }
    (out, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table() -> Text {
        let rows = [
            ["MT", "", "", "ST", "", ""],
            ["時刻", "スキル", "攻撃", "時刻", "スキル", "攻撃"],
            ["0:19", "リプライザル", "全体攻撃", "0:19", "シェイク", "全体攻撃"],
            ["0:58", "ランパート", "強攻撃", "", "", ""],
        ];
        rows.iter().map(|r| r.iter().map(|v| v.to_string()).collect()).collect()
    }

    fn at(place: Place) -> (usize, usize) {
        match place {
            Place::Table(r, c) => (r, c),
            _ => panic!("表の外: {place:?}"),
        }
    }

    fn found(now: &Grid) -> Vec<(String, String, (usize, usize))> {
        read(&table(), &[], now, "", 1).written.into_iter().map(|w| (w.cell, w.text, at(w.place))).collect()
    }

    #[test]
    fn only_what_people_wrote_is_found() {
        let app: Grid = table().iter().map(|r| r.iter().map(|v| json!(v)).collect()).collect();
        assert!(found(&app).is_empty());
        // 行・列の挿入、行の削除、並べ替えは、書いたことにならない
        let blank = |n: usize| vec![json!(""); n];
        let mut g = app.clone();
        g.insert(0, blank(6));
        g.insert(3, blank(6));
        g.swap(4, 5);
        assert!(found(&g).is_empty(), "{:?}", found(&g));
        let mut g = app.clone();
        g.iter_mut().for_each(|r| r.insert(3, json!("")));
        g.remove(2);
        assert!(found(&g).is_empty(), "{:?}", found(&g));
        // 上書き、空いている欄、表の下、表の右、見出し
        let mut g = app.clone();
        g[3][1] = json!("無敵");
        g[3][4] = json!("備える");
        g.push(vec![json!("下")]);
        g[2].push(json!("右"));
        g[0][3] = json!("サブ");
        let mut now = found(&g);
        now.sort();
        let want = [("A5", "下", (0, 0)), ("B4", "無敵", (3, 1)), ("D1", "サブ", (0, 3)), ("E4", "備える", (0, 3)), ("G3", "右", (0, 3))];
        assert_eq!(now, want.map(|(c, t, at)| (c.to_string(), t.to_string(), at)));
        // 要約が書いたときのままなら、正本から作り直した表と違っても（スキル定義の版の違い）、人が書いたものではない
        let old: Text = g.iter().map(|r| r.iter().map(cell_str).collect()).collect();
        assert!(read(&table(), &[], &g, &digest(&old), 1).written.is_empty());
    }
}
