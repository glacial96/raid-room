//! 表示用のタブを、作り直さずに直す（docs/specs/sheet-sync.md の 5.4）。
//!
//! Sheets は、まとめた書き込み（`batchUpdate`）の処理中に人が書いたものを、待たせずに受け付ける。
//! そのセルや行を同じ書き込みで消したり書いたり動かしたりしていると、人の書いたものは残らない。
//! そこで、表を消して書き直すのではなく、今の行・列と書きたい行・列を ID と見出しで対応づけて、
//! なくなった行・列だけを消し、足りない行・列だけを挿入し、値が違うセルだけを書く。
//! 触らなかったところに書かれたものはそのまま残り、次の同期で取り込まれる。
//! （行・列を動かす命令 `moveDimension` は、動かした行への同時の書き込みを失うので使わない。どれも本物の API で確かめた）

use std::collections::HashMap;

use serde_json::{Value, json};

use super::paint::{FORMAT_FIELDS, PAINT_FIELDS, Paint, Paints};
use super::request::*;
use crate::layout::{Grid, Unsorted, cell_str};

/// 今の行（列）の1つが、何か
#[derive(Debug, Clone, Copy, PartialEq)]
enum Now {
    /// 書きたいものの何番目か
    Item(usize),
    /// アプリが前に書いて、もういらないもの。空の行（列）と、中身を取り込み終えた行も
    Drop,
    /// 人が足した列。消さずに表の右に移す
    Foreign,
}

/// 直したあとの行（列）の1つ
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    /// もとからある行（列）なら、その番号
    old: Option<usize>,
    /// もとの別の行（列）から中身を移してきたなら、その番号
    from: Option<usize>,
}

impl Line {
    /// 中身のもとの行（列）
    fn source(&self) -> Option<usize> {
        self.from.or(self.old)
    }
}

/// 挿入と削除の手順
#[derive(Debug, Default, PartialEq)]
struct Steps {
    lines: Vec<Line>,
    /// 先に行う挿入（位置, 数）。前から順に
    inserts: Vec<(usize, usize)>,
    /// 次に行う削除（始まり, 終わり）。後ろから順に
    deletes: Vec<(usize, usize)>,
}

/// いちばん長い、順番の合っている並び（動かさずに残せるもの）。`pos` の中の番号を返す
fn longest_in_order(pos: &[(usize, usize)]) -> Vec<usize> {
    let mut best: Vec<(usize, Option<usize>)> = Vec::new();
    for i in 0..pos.len() {
        let prev = (0..i).filter(|j| pos[*j].1 < pos[i].1).max_by_key(|j| best[*j].0);
        best.push((prev.map_or(1, |j| best[j].0 + 1), prev));
    }
    let mut at = (0..best.len()).max_by_key(|i| best[*i].0);
    let mut out = Vec::new();
    while let Some(i) = at {
        out.push(i);
        at = best[i].1;
    }
    out.reverse();
    out
}

/// 表の部分（`now`）を、`n` 個の書きたいものがこの順に並ぶように直す手順。
/// 表の前に `head` 個、後ろに `tail` 個の、触らない行（列）がある
fn arrange(head: usize, now: &[Now], n: usize, tail: usize) -> Steps {
    let mut pos: Vec<(usize, usize)> = Vec::new();
    for (i, x) in now.iter().enumerate() {
        if let Now::Item(j) = x
            && pos.iter().all(|p| p.1 != *j)
        {
            pos.push((i, *j));
        }
    }
    let stay: HashMap<usize, usize> = longest_in_order(&pos).into_iter().map(|k| (pos[k].1, pos[k].0)).collect();
    // 残す行・挿入する行・消す行を、1つの並びにする
    enum Step {
        Keep(usize),
        New(Option<usize>),
        Drop,
    }
    let mut steps: Vec<Step> = (0..head).map(Step::Keep).collect();
    let mut next = 0;
    for j in 0..n {
        match stay.get(&j) {
            Some(i) => {
                steps.extend((next..*i).map(|_| Step::Drop));
                steps.push(Step::Keep(head + i));
                next = i + 1;
            }
            None => steps.push(Step::New(pos.iter().find(|p| p.1 == j).map(|p| head + p.0))),
        }
    }
    steps.extend((next..now.len()).map(|_| Step::Drop));
    steps.extend(now.iter().enumerate().filter(|(_, x)| **x == Now::Foreign).map(|(i, _)| Step::New(Some(head + i))));
    steps.extend((0..tail).map(|k| Step::Keep(head + now.len() + k)));

    let mut out = Steps::default();
    for (at, s) in steps.iter().enumerate() {
        match s {
            Step::Keep(i) => out.lines.push(Line { old: Some(*i), from: None }),
            Step::New(from) => {
                out.lines.push(Line { old: None, from: *from });
                match out.inserts.last_mut() {
                    Some((p, k)) if *p + *k == at => *k += 1,
                    _ => out.inserts.push((at, 1)),
                }
            }
            Step::Drop => match out.deletes.last_mut() {
                Some((_, e)) if *e == at => *e += 1,
                _ => out.deletes.push((at, at + 1)),
            },
        }
    }
    out.deletes.reverse();
    out
}

/// 表示用のタブの、書きたい形
pub(super) struct Shape<'a> {
    /// 見出しの行の数
    pub(super) head: usize,
    /// スクロールしても残す行と列の数
    pub(super) frozen: (usize, usize),
    /// 列の見出し（印）がある行
    pub(super) key_row: usize,
    /// 列の見出し（印）。先頭は ID の列
    pub(super) cols: Vec<String>,
    /// 行の ID（見出しの下から順に）
    pub(super) rows: Vec<String>,
    /// 前にアプリが書いた列の見出しか（今の `cols` になければ消す。それ以外は人が足した列なので残す）
    pub(super) ours: &'a dyn Fn(&str) -> bool,
    /// 中身の持ち主が、隠し列の ID と違う行（今の行, 本当の ID。持ち主がなければ空）
    pub(super) adopted: Vec<(usize, String)>,
    /// 一部の列だけが並べ替えられていたところ（中身の値は、もう戻してある。色と、人の足した列を戻す）
    pub(super) unsorted: Option<Unsorted>,
    /// 読み取れなかった書き込みのある行（今の行）
    pub(super) kept: Vec<usize>,
    /// 表の下に残しておく空行の数
    pub(super) spare: usize,
    /// 書いたあとに確かめる列（ID と、書き出したときの値）
    pub(super) marks: Vec<usize>,
    /// 名前の変わった列（今の見出し, 新しい見出し）。同じ列として残し、人が付けた色とメモを落とさない
    pub(super) renamed: Vec<(String, String)>,
    /// アプリが書く欄に、人が書いたもの（[`super::leftover::typed_over`]）
    pub(super) typed: Vec<Typed>,
    /// 今の行が何の行か（人に見せる文字。分からなければ空）
    pub(super) label: &'a dyn Fn(usize) -> String,
}

/// アプリが書く欄に、人が書いたもの
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Typed {
    pub(super) row: usize,
    pub(super) col: usize,
    pub(super) text: String,
}

/// 行・列をそろえたときに、場所の変わった・なくなった、人の書いたもの（番号はどれも、もとの行と列）
#[derive(Debug, Default, Clone)]
pub(super) struct Leftover {
    /// 行がなくなったので、表の下に移したセル（行, 列）
    pub(super) cells: Vec<(usize, usize)>,
    /// 表の途中にあったので、右端に移した列
    pub(super) cols: Vec<usize>,
    /// なくなった列のセルに付いていたメモ（行, 列, 中身）
    pub(super) notes: Vec<(usize, usize, String)>,
}

/// 表示用のタブの行と列の行き先
pub(super) struct Tab {
    pub(super) id: i64,
    /// 今の中身（書く直前に読んだもの）。新しいタブなら None
    now: Option<Grid>,
    /// 今の、色とメモ
    paints: Paints,
    rows: Vec<Line>,
    cols: Vec<Line>,
    unsorted: Option<Unsorted>,
    /// 行か列を挿入・削除した（式の中の番地が変わる）
    moved: bool,
    /// アプリが書く列の数
    n_cols: usize,
    places: HashMap<usize, usize>,
    /// 行の数（空行も含む）
    pub(super) end: usize,
    /// 表の行の終わり（この下は、人が書く空行と、読み取れなかった行）
    bottom: usize,
    /// アプリが書く欄に、人が書いたもの（もとの行と列 → 中身）
    typed: HashMap<(usize, usize), String>,
    /// セルのメモに書き足すもの（もとの行と列 → 文）
    hints: HashMap<(usize, usize), String>,
    pub(super) leftover: Leftover,
    /// 書いたあとに確かめるセル（行, 列）と、書いた中身
    marks: Vec<(usize, usize)>,
    expect: Vec<(usize, usize, Value)>,
    /// `write` の要求の位置（値を書くもの。そのあとが見た目）
    values: std::ops::Range<usize>,
    /// アプリの付けたい見た目（値を除いたセル）と、そのあとの要求の始まり
    look: String,
    rest: usize,
}

/// 表示用のタブを開く。今あるタブなら（`now` はその中身）、行と列をそろえ、書式・保護・入力規則を消す（値と、色とメモと、人が足した列はそのまま）。
/// なければ作る。シートIDは変えないので、タブへのリンクは切れない
pub(super) fn open_tab(
    existing: Option<&Value>,
    now: Option<(&Grid, &Paints)>,
    title: &str,
    shape: &Shape,
    next_id: &mut i64,
    reqs: &mut Vec<Value>,
) -> Tab {
    let (cols, frozen) = (shape.cols.len(), shape.frozen);
    let spec = TabSpec { title, rows: shape.size(), cols, frozen_rows: frozen.0, frozen_cols: frozen.1, hidden: false };
    let (Some(sheet), Some(now)) = (existing, now.filter(|g| !g.0.is_empty())) else {
        return shape.fresh(prepare_tab(existing, &spec, next_id, reqs));
    };
    let props = &sheet["properties"];
    let id = props["sheetId"].as_i64().unwrap_or(0);
    let count = |k: &str| props["gridProperties"][k].as_u64().unwrap_or(0) as usize;
    delete_rules(sheet, id, reqs);
    // 固定する列の境目をまたぐ結合（前の版の表や、人が結合したもの）があると、固定できない。
    // 固定した中で列を足す・消すと固定する数も動くので、そろえるあいだは外しておく
    let freeze = |(rows, cols): (usize, usize)| json!({ "sheetId": id, "title": title, "hidden": false, "gridProperties": { "frozenRowCount": rows, "frozenColumnCount": cols } });
    let fields = "title,hidden,gridProperties(frozenRowCount,frozenColumnCount)";
    reqs.push(json!({ "unmergeCells": { "range": { "sheetId": id } } }));
    reqs.push(json!({ "updateSheetProperties": { "properties": freeze((0, 0)), "fields": fields } }));
    let tab = shape.align(id, now, (count("rowCount"), count("columnCount")), reqs);
    reqs.push(json!({ "updateSheetProperties": { "properties": freeze(frozen), "fields": fields } }));
    let table = grid_range(id, 0, tab.end, 0, cols);
    reqs.push(json!({ "setDataValidation": { "range": table } }));
    reqs.push(json!({ "updateCells": { "range": table, "fields": FORMAT_FIELDS } }));
    reset_sizes(id, Some(cols), reqs);
    tab
}

/// 何も書かれていない（チェックを外したセルも）。`ours` はアプリの列か（アプリの列の式は、人が書いたものではない）
fn blank(v: &Value, ours: bool) -> bool {
    match v {
        Value::Null | Value::Bool(false) => true,
        Value::String(s) => s.is_empty() || (ours && s.starts_with('=')),
        _ => false,
    }
}

static NOTHING: Value = Value::Null;

fn at(grid: &Grid, r: usize, c: usize) -> &Value {
    grid.get(r).and_then(|x| x.get(c)).unwrap_or(&NOTHING)
}

impl Shape<'_> {
    /// 新しく作るタブの行の数
    pub(super) fn size(&self) -> usize {
        self.head + self.rows.len() + self.kept.len() + self.spare
    }

    fn cells_to_check(&self) -> Vec<(usize, usize)> {
        let rows = self.head..self.head + self.rows.len();
        rows.flat_map(|r| self.marks.iter().map(move |c| (r, *c))).chain((0..self.cols.len()).map(|c| (self.key_row, c))).collect()
    }

    /// 新しいタブ
    pub(super) fn fresh(&self, id: i64) -> Tab {
        let end = self.size();
        let places = self.kept.iter().enumerate().map(|(i, r)| (*r, self.head + self.rows.len() + i)).collect();
        Tab {
            id,
            now: None,
            paints: Paints::new(),
            rows: Vec::new(),
            cols: Vec::new(),
            unsorted: None,
            moved: false,
            n_cols: self.cols.len(),
            places,
            end,
            bottom: self.head + self.rows.len(),
            typed: HashMap::new(),
            hints: HashMap::new(),
            leftover: Leftover::default(),
            marks: self.cells_to_check(),
            expect: Vec::new(),
            values: 0..0,
            look: String::new(),
            rest: 0,
        }
    }

    /// 今あるタブの行と列を、書きたい形にそろえる。`size` は今の行と列の数
    pub(super) fn align(&self, id: i64, (now, paints): (&Grid, &Paints), size: (usize, usize), reqs: &mut Vec<Value>) -> Tab {
        let width = now.iter().map(Vec::len).max().unwrap_or(0);
        let height = now.len();
        // 列
        let key = |c: usize| {
            let k = cell_str(at(now, self.key_row, c));
            self.renamed.iter().find(|r| r.0 == k).map_or(k, |r| r.1.clone())
        };
        let keys: Vec<String> = (0..width).map(key).collect();
        let col = |c: usize| match self.cols.iter().position(|k| *k == keys[c]) {
            Some(j) if keys[..c].iter().all(|k| *k != keys[c]) => Now::Item(j),
            _ if !keys[c].is_empty() && (self.ours)(&keys[c]) => Now::Drop,
            _ if (0..height).all(|r| blank(at(now, r, c), false)) => Now::Drop,
            _ => Now::Foreign,
        };
        let mut cols: Vec<Now> = (0..width).map(col).collect();
        let table = keys.iter().rposition(|k| !k.is_empty() && (self.cols.contains(k) || (self.ours)(k))).map_or(0, |i| i + 1);
        cols.truncate(table);
        let note = |r: usize, c: usize| paints.get(r).and_then(|x| x.get(c)).map(Paint::peoples_note).unwrap_or_default();
        let dropped = (0..table).filter(|c| cols[*c] == Now::Drop).flat_map(|c| (0..height).map(move |r| (r, c, note(r, c))));
        let mut leftover = Leftover {
            cells: Vec::new(),
            cols: (0..table).filter(|c| cols[*c] == Now::Foreign).collect(),
            notes: dropped.filter(|n| !n.2.is_empty()).collect(),
        };
        let cols = arrange(0, &cols, self.cols.len(), size.1.max(width) - table);
        // 行
        let c_id = keys.iter().position(|k| *k == self.cols[0]).unwrap_or(0);
        let ids: Vec<String> = (0..height).map(|r| cell_str(at(now, r, c_id))).collect();
        let mut table = ids.iter().rposition(|x| !x.is_empty()).map_or(self.head, |i| (i + 1).max(self.head));
        let adopted = |r: usize| self.adopted.iter().rev().find(|a| a.0 == r).map(|a| &a.1);
        let item = |id: &String| self.rows.iter().position(|x| x == id);
        // 表のすぐ下に人が足した行は、その場所で表の行にする
        while adopted(table).is_some_and(|id| item(id).is_some()) {
            table += 1;
        }
        let row = |r: usize| {
            // 中身の持ち主が分かっていれば、隠し列の ID より先に見る（コピーと、中身だけの並べ替え）
            item(adopted(r).unwrap_or(&ids[r])).map_or(Now::Drop, Now::Item)
        };
        let rows: Vec<Now> = (self.head..table).map(row).collect();
        let is_ours = |c: usize| !keys[c].is_empty() && (self.cols.contains(&keys[c]) || (self.ours)(&keys[c]));
        let theirs: Vec<usize> = (0..width).filter(|c| !is_ours(*c)).collect();
        let mut rows = arrange(self.head, &rows, self.rows.len(), size.0.max(height) - table);
        // 離れた空行に足された行は、表の中に新しい行を挿入して移す
        for (i, id) in self.rows.iter().enumerate() {
            let line = &mut rows.lines[self.head + i];
            if *line == (Line { old: None, from: None }) {
                line.from = self.adopted.iter().rev().find(|a| a.1 == *id).map(|a| a.0);
            }
        }
        // 人の書いたもののあるセル: 人の列に書いたもの、アプリが書く欄に書いたもの、残る列のセルのメモ
        let stays = |c: usize| cols.lines.iter().any(|l| l.source() == Some(c));
        let peoples = |r: usize| -> Vec<usize> {
            let own = |c: &usize| {
                let from = self.unsorted.as_ref().map_or(r, |u| u.source(r, *c));
                (theirs.contains(c) && !blank(at(now, from, *c), false))
                    || self.typed.iter().any(|t| (t.row, t.col) == (from, *c))
                    || (stays(*c) && !note(from, *c).is_empty())
            };
            (0..width).filter(own).collect()
        };
        // なくなる行の、人の書いたもの（途中に足した行、アプリで消した攻撃の行など）: 読み取れなかった行と同じく、表の下に残す
        let left = |r: &usize| {
            let gone = !self.kept.contains(r) && rows.lines.iter().all(|l| l.source() != Some(*r));
            gone && !peoples(*r).is_empty()
        };
        let gone: Vec<usize> = (self.head..table).filter(left).collect();
        leftover.cells = gone.iter().flat_map(|r| peoples(*r).into_iter().map(|c| (*r, c))).collect();
        // 表の下では何のことか分からなくなるので、元の行をセルのメモに書いておく
        let mut hints: HashMap<(usize, usize), String> = HashMap::new();
        for r in &gone {
            let label = (self.label)(*r);
            if !label.is_empty() {
                let from = |c: usize| self.unsorted.as_ref().map_or(*r, |u| u.source(*r, c));
                hints.extend(peoples(*r).into_iter().map(|c| ((from(c), c), format!("元の行: {label}"))));
            }
        }
        let kept: Vec<usize> = self.kept.iter().chain(&gone).copied().collect();

        for (dim, steps) in [("ROWS", &rows), ("COLUMNS", &cols)] {
            let range = |a: usize, b: usize| json!({ "sheetId": id, "dimension": dim, "startIndex": a, "endIndex": b });
            for (p, k) in &steps.inserts {
                reqs.push(json!({ "insertDimension": { "range": range(*p, p + k), "inheritFromBefore": *p > 0 } }));
            }
            for (a, b) in &steps.deletes {
                reqs.push(json!({ "deleteDimension": { "range": range(*a, *b) } }));
            }
        }
        // 読み取れなかった行は、書かれていた場所に残す。表の中にあったものは、下の空いている行に
        let bottom = self.head + self.rows.len();
        let mut places: HashMap<usize, usize> = HashMap::new();
        for k in &kept {
            if let Some(p) = rows.lines.iter().position(|l| l.old == Some(*k)).filter(|p| *p >= bottom) {
                places.insert(*k, p);
            }
        }
        for k in &kept {
            if !places.contains_key(k) {
                let empty = |p: &usize| {
                    let old = rows.lines.get(*p).and_then(|l| l.old);
                    !places.values().any(|x| x == p) && old.is_none_or(|r| (0..width).all(|c| blank(at(now, r, c), is_ours(c))))
                };
                let p = (bottom..).find(empty).unwrap_or(bottom);
                places.insert(*k, p);
            }
        }
        // 場所の変わった行は、人の列に書いたものと色も一緒に移す
        let have_rows = rows.lines.len();
        for (k, p) in &places {
            // （一部だけ読めなかった行は、中身が表に残っている）
            if rows.lines.iter().all(|l| l.source() != Some(*k)) {
                rows.lines.resize(rows.lines.len().max(p + 1), Line { old: None, from: None });
                rows.lines[*p].from = Some(*k);
            }
        }
        let used = places.values().map(|p| p + 1).max().unwrap_or(0).max(bottom);
        let end = rows.lines.len().max(used + self.spare);
        for (dim, have, want) in [("ROWS", have_rows, end), ("COLUMNS", cols.lines.len(), self.cols.len())] {
            if want > have {
                reqs.push(json!({ "appendDimension": { "sheetId": id, "dimension": dim, "length": want - have } }));
            }
        }
        let moved = [&rows, &cols].iter().any(|s| !s.inserts.is_empty() || !s.deletes.is_empty());
        Tab {
            id,
            now: Some(now.clone()),
            paints: paints.clone(),
            rows: rows.lines,
            cols: cols.lines,
            unsorted: self.unsorted.clone(),
            moved,
            n_cols: self.cols.len(),
            places,
            end,
            bottom,
            typed: self.typed.iter().map(|t| ((t.row, t.col), t.text.clone())).collect(),
            hints,
            leftover,
            marks: self.cells_to_check(),
            expect: Vec::new(),
            values: 0..0,
            look: String::new(),
            rest: 0,
        }
    }
}

/// 書きたい値（`userEnteredValue`）と、今の値（式は式のまま）が同じか
fn same(want: Option<&Value>, have: &Value) -> bool {
    let Some((kind, v)) = want.and_then(Value::as_object).and_then(|w| w.iter().next()) else {
        return matches!(have, Value::Null | Value::Bool(false)) || have == "";
    };
    match kind.as_str() {
        "boolValue" if *v == false => matches!(have, Value::Null | Value::Bool(false)) || have == "",
        "numberValue" => match (v.as_f64(), have.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-7,
            _ => false,
        },
        "stringValue" => v.as_str().is_some_and(|s| s == cell_str(have)),
        _ => v == have,
    }
}

/// 読んだ値（式は式のまま）を、書く形に
fn as_written(v: &Value) -> Value {
    match v {
        Value::Bool(_) => json!({ "boolValue": v }),
        Value::Number(_) => json!({ "numberValue": v }),
        Value::String(s) if s.starts_with('=') => json!({ "formulaValue": s }),
        Value::String(s) if !s.is_empty() => json!({ "stringValue": s }),
        _ => Value::Null,
    }
}

impl Tab {
    /// 値も、行と列の並びも、今のまま
    pub(super) fn unchanged(&self) -> bool {
        self.now.is_some() && !self.moved && self.values.is_empty()
    }

    /// アプリの付けたい見た目（書式・メモ・入力規則・幅など）の要約（FNV-1a）。人が付けた色やメモは入らない
    pub(super) fn look(&self, reqs: &[Value]) -> String {
        let text: String = std::iter::once(self.look.clone()).chain(reqs[self.rest..].iter().map(Value::to_string)).collect();
        format!("{:016x}", text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)))
    }

    /// 書いたあとのタブ（`after`）の、行の ID・書き出したときの値・列の見出しが、書いたとおりか。
    /// 違えば、書いている最中に人が行や列を挿入・削除して、別の行に書いてしまったおそれがある
    pub(super) fn landed(&self, after: &Grid) -> bool {
        self.expect.iter().all(|(r, c, v)| same(Some(v), at(after, *r, *c)))
    }

    /// もとの行の中身が、書いたあとにある行。なくなったら None。
    /// 読めなかった値だけが表の下に残ったら、そちら（知らせは、読めなかった値のことなので）
    pub(super) fn row_now(&self, row: usize) -> Option<usize> {
        if self.now.is_none() {
            return Some(row);
        }
        let line = |f: fn(&Line) -> Option<usize>| self.rows.iter().position(|l| f(l) == Some(row));
        self.places.get(&row).copied().or_else(|| line(|l| l.from)).or_else(|| line(Line::source))
    }

    /// もとの列が、書いたあとにある列。なくなったら None
    pub(super) fn col_now(&self, col: usize) -> Option<usize> {
        if self.now.is_none() { Some(col) } else { self.cols.iter().position(|l| l.source() == Some(col)) }
    }

    /// 読み取れなかった行（もとの行）を書く場所
    pub(super) fn place(&self, row: usize) -> usize {
        self.places.get(&row).copied().unwrap_or(self.end - 1)
    }

    /// 表の中身を書く。今あるタブなら、値が違うセルだけを書き、書式は値に触れずに書き直す。
    /// 色とメモは、人が付けたものを残し、変わるセルだけを書く
    pub(super) fn write(&mut self, mut rows: Vec<Vec<Value>>, reqs: &mut Vec<Value>) {
        let app: Paints = rows.iter().map(|r| r.iter().map(Paint::of).collect()).collect();
        self.look = rows.iter().flatten().map(|c| format!("{}{}", c["userEnteredFormat"], c["note"])).collect();
        self.values = reqs.len()..reqs.len();
        if self.now.is_none() {
            for (cell, p) in rows.iter_mut().flatten().zip(app.iter().flatten()) {
                Paint::default().over(p).put_on(cell);
            }
            reqs.push(write_rows(self.id, rows));
            self.rest = reqs.len();
            return;
        }
        let expect = |(r, c): &(usize, usize)| (*r, *c, rows[*r].get(*c).map_or(Value::Null, |x| x["userEnteredValue"].clone()));
        self.expect = self.marks.iter().map(expect).collect();
        reqs.extend(self.runs(self.new_values(&rows), "userEnteredValue"));
        self.values.end = reqs.len();
        reqs.extend(self.runs(self.new_paints(&app), PAINT_FIELDS));
        for cell in rows.iter_mut().flatten() {
            if let Some(c) = cell.as_object_mut() {
                c.remove("userEnteredValue");
            }
        }
        let looks: Vec<Value> = rows.into_iter().map(|r| json!({ "values": r })).collect();
        reqs.push(json!({ "updateCells": {
            "start": { "sheetId": self.id, "rowIndex": 0, "columnIndex": 0 }, "rows": looks, "fields": FORMAT_FIELDS } }));
        self.rest = reqs.len();
    }

    /// 書く行（もとの行・列との対応）
    fn lines(&self, rows: usize) -> impl Iterator<Item = (usize, Line)> {
        let none = Line { old: None, from: None };
        (0..self.rows.len().max(rows)).map(move |r| (r, self.rows.get(r).copied().unwrap_or(none)))
    }

    /// 中身を表の中に移したので、空にする行か（表から離れた空行に、人が足したもの）
    fn emptied(&self, row: &Line) -> bool {
        row.old.is_some_and(|r| self.rows.iter().any(|l| l.from == Some(r)))
    }

    /// もとの行・列にあるはずの中身が、今ある行（一部の列だけが並べ替えられていたら、別の行）
    fn origin(&self, row: usize, col: usize) -> usize {
        self.unsorted.as_ref().map_or(row, |u| u.source(row, col))
    }

    /// 書く値（書かないセルは None）
    fn new_values(&self, rows: &[Vec<Value>]) -> Vec<Vec<Option<Value>>> {
        let Some(now) = &self.now else { return Vec::new() };
        let width = now.iter().map(Vec::len).max().unwrap_or(0);
        let cell = |r: usize, row: &Line, left: bool, (c, col): (usize, Line)| {
            let have = match (row.old, col.old) {
                (Some(r), Some(c)) => Some(at(now, r, c)),
                _ => None,
            };
            // 表の下の、アプリが書く欄。攻撃や練習日の行ではないので、人が書いたもの（自分用の表など）はそのまま
            let theirs = || {
                let from = row.source().zip(col.source()).filter(|k| r >= self.bottom && !left && self.typed.contains_key(k))?;
                Some(as_written(at(now, from.0, from.1)))
            };
            let want = if c < self.n_cols
                && let Some(v) = theirs()
            {
                Some(v)
            } else if c < self.n_cols {
                rows.get(r).and_then(|x| x.get(c)).and_then(|x| x.get("userEnteredValue")).cloned()
            } else {
                // 人が足した列: その行の中身を、行と一緒に移す
                let (Some(sr), Some(sc)) = (row.source(), col.source().filter(|c| *c < width)) else { return None };
                let sr = self.origin(sr, sc);
                Some(if left { Value::Null } else { as_written(at(now, sr, sc)) }).filter(|v| !v.is_null())
            };
            let is_formula = want.as_ref().is_some_and(|w| w.get("formulaValue").is_some());
            let write = match have {
                // 挿入した行・列には、まだだれも書いていない
                None => c < self.n_cols || want.is_some(),
                // 行や列が動くと、式の中の番地も変わるので書き直す
                Some(h) => !same(want.as_ref(), h) || (is_formula && self.moved && c < self.n_cols),
            };
            write.then(|| want.map_or(json!({}), |w| json!({ "userEnteredValue": w })))
        };
        self.lines(rows.len())
            .map(|(r, row)| {
                let left = self.emptied(&row);
                self.columns().map(|col| cell(r, &row, left, col)).collect()
            })
            .collect()
    }

    /// 書く色とメモ（書かないセルは None）。`app` はアプリの付けたいもの
    fn new_paints(&self, app: &Paints) -> Vec<Vec<Option<Value>>> {
        let none = Paint::default();
        let get = |from: &Paints, r: Option<usize>, c: Option<usize>| -> Paint {
            r.zip(c).and_then(|(r, c)| from.get(r)?.get(c)).unwrap_or(&none).clone()
        };
        // 書かれた場所に残したままの、読めなかった行。理由は、はじめに書いたもののまま（元の値が書いてあることがある）
        let stays = |r: usize, row: &Line| row.old.is_some_and(|k| self.places.get(&k) == Some(&r));
        let cell = |r: usize, row: &Line, left: bool, (c, col): (usize, Line)| {
            let was = if left {
                none.clone()
            } else {
                let from = row.source().zip(col.source()).map(|(r, c)| self.origin(r, c));
                get(&self.paints, from, col.source())
            };
            let from = row.source().zip(col.source()).filter(|_| !left).map(|(r, c)| (self.origin(r, c), c));
            let typed = from.filter(|_| r < self.bottom).and_then(|k| self.typed.get(&k)).map(|t| super::leftover::was_here(t));
            let more: Vec<String> = from.and_then(|k| self.hints.get(&k)).cloned().into_iter().chain(typed).collect();
            let want = if c < self.n_cols {
                let mut app = get(app, Some(r), Some(c));
                if stays(r, row) {
                    app.keep_note(&was);
                }
                let mut mine = was.by_people();
                more.iter().for_each(|m| mine.add_note(m));
                mine.over(&app)
            } else {
                let mut was = was;
                more.iter().for_each(|m| was.add_note(m));
                was
            };
            // 挿入した行・列は、隣の行・列の色を引き継いでいるので、いつも書く
            let have = row.old.zip(col.old).map(|(r, c)| get(&self.paints, Some(r), Some(c)));
            (have.as_ref() != Some(&want)).then(|| want.cell())
        };
        // 表の下の空行も（読めなかった行を直したあとの色を消す）
        self.lines(app.len().max(self.end))
            .map(|(r, row)| {
                let left = self.emptied(&row);
                self.columns().map(|col| cell(r, &row, left, col)).collect()
            })
            .collect()
    }

    fn columns(&self) -> impl Iterator<Item = (usize, Line)> {
        let none = Line { old: None, from: None };
        (0..self.cols.len().max(self.n_cols)).map(move |c| (c, self.cols.get(c).copied().unwrap_or(none)))
    }

    /// 書くセルを、つながった四角ごとの要求にまとめる
    fn runs(&self, cells: Vec<Vec<Option<Value>>>, fields: &str) -> Vec<Value> {
        let mut runs: Vec<(usize, usize, usize, Vec<Value>)> = Vec::new();
        for (r, row) in cells.iter().enumerate() {
            let mut c = 0;
            while c < row.len() {
                let c0 = c;
                while c < row.len() && row[c].is_some() {
                    c += 1;
                }
                if c > c0 {
                    let values = json!({ "values": row[c0..c].iter().flatten().collect::<Vec<_>>() });
                    // すぐ上の行の、同じ幅のものとまとめる
                    match runs.iter_mut().rev().take(row.len()).find(|x| x.0 + x.3.len() == r && (x.1, x.2) == (c0, c)) {
                        Some(x) => x.3.push(values),
                        None => runs.push((r, c0, c, vec![values])),
                    }
                }
                c += 1;
            }
        }
        let request = |(r, c, _, rows): (usize, usize, usize, Vec<Value>)| {
            json!({ "updateCells": {
                "start": { "sheetId": self.id, "rowIndex": r, "columnIndex": c }, "rows": rows, "fields": fields } })
        };
        runs.into_iter().map(request).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 手順のとおりに挿入・削除した結果（もとの番号。新しいものは None）
    fn follow(s: &Steps, size: usize) -> Vec<Option<usize>> {
        let mut v: Vec<Option<usize>> = (0..size).map(Some).collect();
        for (p, k) in &s.inserts {
            v.splice(p..p, vec![None; *k]);
        }
        for (a, b) in &s.deletes {
            v.drain(a..b);
        }
        v
    }

    #[test]
    fn rows_are_inserted_and_deleted_but_never_moved() {
        use Now::*;
        let all = [
            (vec![Item(0), Item(1), Item(2)], 3),
            (vec![Item(0), Item(2)], 3),
            (vec![Item(1), Drop, Item(0), Item(2), Drop], 4),
            (vec![Item(3), Item(0), Item(1), Item(0)], 5),
            (vec![], 2),
            (vec![Item(0), Foreign, Item(1)], 2),
        ];
        for (now, n) in all {
            let s = arrange(1, &now, n, 2);
            let lines: Vec<Option<usize>> = s.lines.iter().map(|l| l.old).collect();
            assert_eq!(follow(&s, 1 + now.len() + 2), lines, "{now:?}");
            for j in 0..n {
                let l = s.lines[1 + j];
                let was = now.iter().position(|x| *x == Item(j)).map(|i| i + 1);
                assert_eq!(l.old.or(l.from), was, "{now:?} の {j}");
            }
        }
        // 変わらなければ何もしない
        let s = arrange(1, &[Item(0), Item(1)], 2, 5);
        assert!(s.inserts.is_empty() && s.deletes.is_empty());
        // 1つが動いただけなら、その1つだけを挿入し直す
        let s = arrange(0, &[Item(4), Item(0), Item(1), Item(2), Item(3)], 5, 0);
        assert_eq!((s.inserts, s.deletes), (vec![(5, 1)], vec![(0, 1)]));
    }

    #[test]
    fn values_are_compared_as_people_see_them() {
        let w = |v: Value| Some(v);
        assert!(same(None, &json!(false)) && same(None, &json!("")) && !same(None, &json!(true)));
        assert!(same(w(json!({ "boolValue": false })).as_ref(), &Value::Null));
        assert!(!same(w(json!({ "boolValue": true })).as_ref(), &json!("TRUE")));
        assert!(same(w(json!({ "numberValue": 83.0 / 1440.0 })).as_ref(), &json!(0.0576388889)));
        assert!(same(w(json!({ "stringValue": "-2" })).as_ref(), &json!(-2)));
        assert!(!same(w(json!({ "stringValue": "" })).as_ref(), &json!("x")));
        assert!(same(w(json!({ "formulaValue": "=A1" })).as_ref(), &json!("=A1")));
    }
}
