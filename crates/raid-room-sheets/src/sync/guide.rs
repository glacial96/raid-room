//! シートを初めて開いた人が、説明を探さずに使えるようにする部品（docs/specs/sheet-layout.md の「初めて開いた人に」）。
//! 見えるところに書く短い案内と、タブの並び。

use std::collections::HashMap;

use serde_json::{Value, json};

use super::request::*;
use crate::layout::{Grid, KEY_ROW, cell_str, memo_owner};

/// タブの並びを今の形にした、表示の作り方の版。これより前の版が作ったタブは、1度だけ並べ直す
pub(super) const ARRANGED_SINCE: u32 = 5;

/// 軽減表の「ボスの攻撃」の見出し。見出しは3行ぶんの高さがあるので、空いているところに書き方を出す
/// （列は隠し行の印で見つけるので、見出しの文は自由に変えてよい）
const ATTACK_HEAD: &str = "ボスの攻撃";
const ATTACK_GUIDE: &str = "スキルを使い始める行に\nチェックを入れます";
/// スキルのアイコンと名前を載せるので、スクウェア・エニックスの著作物利用条件が求める権利表記を付ける（1行で。文は変えない）。
/// 共有する相手を限っていても要る
const COPYRIGHT: &str = "© SQUARE ENIX";

/// 軽減表の「ボスの攻撃」の見出しに書く文
pub(super) fn attack_head() -> String {
    format!("{ATTACK_HEAD}\n\n{ATTACK_GUIDE}\n\n{COPYRIGHT}")
}

/// [`attack_head`] の案内の部分を、小さく細い字にする
pub(super) fn attack_head_style(sheet: i64, row: usize, col: usize) -> Value {
    let small = json!({ "startIndex": utf16(ATTACK_HEAD), "format": { "bold": false, "fontSize": 9 } });
    text_runs(sheet, row, col, vec![json!({ "startIndex": 0, "format": {} }), small])
}

/// Sheets は文字の位置を UTF-16 で数える
fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// セルの文字の一部だけの書式（値を書いたあとに送る）
fn text_runs(sheet: i64, row: usize, col: usize, runs: Vec<Value>) -> Value {
    json!({ "updateCells": {
        "start": { "sheetId": sheet, "rowIndex": row, "columnIndex": col },
        "rows": [{ "values": [{ "textFormatRuns": runs }] }],
        "fields": "textFormatRuns" } })
}

/// 1人のメモの列と、そのすぐ左の使っていない回復魔法の列のグループ（1人に1つ。「＋」で開く）。閉じているか・外したかは人のものなので、同期しても変えない。初めは閉じておく。
/// スキルのない人（空き枠）の列は、見出しが見えなくなるので、まとめない
pub(super) struct Groups {
    sheet: i64,
    /// 今あるメモの列の印 → その人のメモと回復魔法だけのグループ（人がほかの列とまとめた・外したなら None）
    now: HashMap<String, Option<OwnGroup>>,
    /// 人が作ったグループがあるか
    others: bool,
}

struct OwnGroup {
    /// 端に列を挿入されると、広がっている
    range: (usize, usize),
    depth: usize,
    collapsed: bool,
}

/// その人のスキルの列があるか
fn has_skills(keys: &[String], memo: &str) -> bool {
    let id = memo_owner(memo).flatten().unwrap_or_default();
    keys.iter().any(|k| k.split_once('|').is_some_and(|k| k.0 == id))
}

impl Groups {
    /// `grid` は今のタブの中身。`foldable` は、メモと一緒に畳むことのあるスキルの列の印か（回復魔法）
    pub(super) fn of_notes(existing: Option<&Value>, grid: Option<&Grid>, foldable: impl Fn(&str) -> bool) -> Self {
        let keys: Vec<String> = grid.and_then(|g| g.get(KEY_ROW)).map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
        let index = |g: &Value, k: &str| g["range"][k].as_u64().unwrap_or(0) as usize;
        let all: Vec<&Value> = existing.and_then(|s| s["columnGroups"].as_array()).into_iter().flatten().collect();
        let range = |g: &Value| (index(g, "startIndex"), index(g, "endIndex"));
        // メモの列 `memo` と、同じ人の回復魔法のほかに、何も入っていないグループか
        let only_own = |(a, b): (usize, usize), memo: &String| {
            let id = memo_owner(memo).flatten();
            let own = |k: &String| k.is_empty() || k == memo || (k.split_once('|').map(|k| k.0) == id && foldable(k));
            keys.iter().take(b).skip(a).all(own)
        };
        let mut now = HashMap::new();
        for (c, key) in keys.iter().enumerate().filter(|(_, k)| memo_owner(k).flatten().is_some() && has_skills(&keys, k)) {
            let own = all.iter().find(|g| (range(g).0..range(g).1).contains(&c) && only_own(range(g), key));
            let depth = |g: &&&Value| g["depth"].as_u64().unwrap_or(1) as usize;
            let group = own.map(|g| OwnGroup { range: range(g), depth: depth(&g), collapsed: g["collapsed"] == true });
            now.insert(key.clone(), group);
        }
        let ours = now.values().flatten().count();
        let sheet = existing.map_or(0, |s| s["properties"]["sheetId"].as_i64().unwrap_or(0));
        Self { sheet, now, others: ours < all.len() }
    }

    fn range(sheet: i64, (a, b): (usize, usize)) -> Value {
        json!({ "sheetId": sheet, "dimension": "COLUMNS", "startIndex": a, "endIndex": b })
    }

    /// 列をそろえる前にグループを外す（`open` で付け直す）。付けたまま端に列を足すと、グループが広がるか、入らない
    pub(super) fn close(&self, reqs: &mut Vec<Value>) {
        for g in self.now.values().flatten() {
            reqs.push(json!({ "deleteDimensionGroup": { "range": Self::range(self.sheet, g.range) } }));
        }
    }

    /// 列をそろえたあとに、グループを付け、閉じていたなら閉じる。`keys` は書いた列の印、`folded` はそのうちメモと一緒に畳むもの
    pub(super) fn open(&self, sheet: i64, keys: &[String], folded: &[&str], reqs: &mut Vec<Value>) {
        for (c, key) in keys.iter().enumerate().filter(|(_, k)| memo_owner(k).flatten().is_some() && has_skills(keys, k)) {
            let (depth, collapsed) = match self.now.get(key) {
                Some(Some(g)) => (g.depth, g.collapsed),
                Some(None) => continue,
                // 人のグループの隣に付けると、1つにつながってしまう
                None if self.others => continue,
                None => (1, true),
            };
            let from = c - keys[..c].iter().rev().take_while(|k| folded.contains(&k.as_str())).count();
            let range = Self::range(sheet, (from, c + 1));
            reqs.push(json!({ "addDimensionGroup": { "range": range } }));
            if collapsed {
                reqs.push(json!({ "updateDimensionGroup": {
                    "dimensionGroup": { "range": range, "depth": depth, "collapsed": true }, "fields": "collapsed" } }));
                // 列の幅を決めたときに、出してしまっているので
                reqs.push(hide(sheet, "COLUMNS", from, c + 1));
            }
        }
    }
}

/// 新しく作ったタブ（`true`）を、`tabs` の順で1つ前にあるタブのすぐ右へ動かす。`now` は今のタブの並びで、
/// 新しいタブはその後ろにある。前からあるタブは動かさない（人が並べ替えた順を戻さない）
pub(super) fn place_new_tabs(tabs: &[(i64, bool)], mut now: Vec<i64>) -> Vec<Value> {
    let mut reqs = Vec::new();
    let mut at = 0;
    for (id, is_new) in tabs {
        if *is_new {
            now.insert(at, *id);
            reqs.push(tab_index(*id, at));
        }
        at = now.iter().position(|x| x == id).map_or(at, |i| i + 1);
    }
    reqs
}

/// タブを左からこの順に並べる
pub(super) fn arrange_tabs(ids: &[i64]) -> impl Iterator<Item = Value> {
    // 前から順に置くので、動くのは左向きだけ（右へ動かすときの番号の数え方の違いを避ける）
    ids.iter().enumerate().map(|(i, id)| tab_index(*id, i))
}

/// 軽減表のタブを、軽減表の順に並べ替える。`now` は今のタブの並びと、その軽減表の順番（軽減表のタブでなければ None）。
/// 動かすのは軽減表のタブどうしだけ。同じ軽減表のタブの並びと、ほかのタブ（日程、人が足したもの）の場所は変えない
pub(super) fn sort_plan_tabs(now: &[(i64, Option<usize>)]) -> Vec<Value> {
    let mut sorted: Vec<&(i64, Option<usize>)> = now.iter().filter(|t| t.1.is_some()).collect();
    sorted.sort_by_key(|t| t.1);
    let mut sorted = sorted.into_iter().map(|t| t.0);
    let want: Vec<i64> = now.iter().map(|(id, rank)| if rank.is_some() { sorted.next().unwrap_or(*id) } else { *id }).collect();
    let mut at: Vec<i64> = now.iter().map(|t| t.0).collect();
    let mut reqs = Vec::new();
    for (i, id) in want.iter().enumerate() {
        // 前から順に決めるので、動くのは左向きだけ（`arrange_tabs` と同じ）
        if let Some(from) = at.iter().position(|x| x == id).filter(|from| *from != i) {
            at.remove(from);
            at.insert(i, *id);
            reqs.push(tab_index(*id, i));
        }
    }
    reqs
}

fn tab_index(id: i64, index: usize) -> Value {
    json!({ "updateSheetProperties": { "properties": { "sheetId": id, "index": index }, "fields": "index" } })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 権利表記は、著作物利用条件のとおりの文で、1行に単独で出す
    #[test]
    fn mitigation_head_has_the_copyright_line() {
        assert!(attack_head().lines().any(|l| l == "© SQUARE ENIX"));
    }
}
