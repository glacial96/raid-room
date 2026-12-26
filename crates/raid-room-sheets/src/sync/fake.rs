//! テスト用の、メモリの中のスプレッドシート。同期が使う API だけを、本物と同じ決まりでまねる:
//! `batchUpdate` は全部当たるか全部当たらないか、ない ID の保護・タブは消せない、保護は作るたびに新しい ID、
//! 範囲の外には書けない（どれも本物の API で確かめた。2026-12-24）。
//! 本物は、`batchUpdate` の処理中に人が書いたものも受け付け、まとめて書いたものと混ざる。それを、要求と要求のあいだに
//! 人の書き込みを挟んで再現する（`during_batch`）。`before_batch` などは、次の `batchUpdate` の直前に走らせる。

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use raid_room_net::{BoxFuture, Http, Method, NetError, Request, Response};
use serde_json::{Value, json};

use super::paint::{Paint, Paints};
use crate::StaticToken;
use crate::api::Sheets;
use crate::layout::Grid;

#[derive(Debug, Clone, Default)]
pub(super) struct Tab {
    pub(super) id: i64,
    pub(super) title: String,
    pub(super) hidden: bool,
    /// 式は「=」で始まる文字のまま（計算しない）
    pub(super) cells: Grid,
    /// 色とメモ
    pub(super) paints: Paints,
    /// 条件付き書式
    pub(super) rules: Vec<Value>,
    /// 隠れている行
    pub(super) hidden_rows: std::collections::BTreeSet<usize>,
    /// 列のグループ（範囲, 閉じているか）
    pub(super) groups: Vec<(usize, usize, bool)>,
    /// 隠れている列
    pub(super) hidden_cols: std::collections::BTreeSet<usize>,
    rows: usize,
    cols: usize,
    /// 保護した範囲の ID と、列の範囲
    pub(super) protections: Vec<(i64, std::ops::Range<usize>)>,
    /// 結合している列の範囲
    pub(super) merged: Vec<(usize, usize)>,
    /// 固定している列の数
    frozen: usize,
    /// (ID, 鍵, 値)
    pub(super) metadata: Vec<(i64, String, String)>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Book {
    pub(super) tabs: Vec<Tab>,
    /// スプレッドシートの名前
    pub(super) title: String,
    serial: i64,
}

type Hook = Box<dyn FnOnce(&FakeSheets) + Send>;
type DuringBatch = Box<dyn FnMut(&mut Book) + Send>;
type OnRequest = Box<dyn FnMut(&FakeSheets) -> bool + Send>;

#[derive(Default)]
struct State {
    book: Mutex<Book>,
    before_batch: Mutex<VecDeque<Hook>>,
    before_values: Mutex<VecDeque<Hook>>,
    /// 次の `batchUpdate` の、要求と要求のあいだごとに走らせる
    during_batch: Mutex<Option<DuringBatch>>,
    /// `batchUpdate` ごとの、要求の数
    batches: Mutex<Vec<usize>>,
    /// すべての要求の直前に走らせる。false を返したら、その要求は届かず、以後もつながらない（アプリが途中で終わったのと同じ）
    on_request: Mutex<Option<OnRequest>>,
}

#[derive(Clone, Default)]
pub(super) struct FakeSheets(Arc<State>);

/// すぐに終わる Future を走らせる（この偽物は待たない）
pub(super) fn run<T>(f: impl Future<Output = T>) -> T {
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("待つはずがない"),
    }
}

fn decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// 空のセル・行を末尾から落とす（API が返す形）
fn trimmed(cells: &Grid) -> Grid {
    let blank = |v: &Value| v.is_null() || v == "";
    let mut g: Grid = cells
        .iter()
        .map(|r| {
            let n = r.iter().rposition(|v| !blank(v)).map_or(0, |i| i + 1);
            r[..n].iter().map(|v| if v.is_null() { json!("") } else { v.clone() }).collect()
        })
        .collect();
    while g.last().is_some_and(Vec::is_empty) {
        g.pop();
    }
    g
}

fn put<T: Clone + Default>(cells: &mut Vec<Vec<T>>, r: usize, c: usize, v: T) {
    if cells.len() <= r {
        cells.resize(r + 1, Vec::new());
    }
    if cells[r].len() <= c {
        cells[r].resize(c + 1, T::default());
    }
    cells[r][c] = v;
}

/// 列の範囲（sheetId, 始まり, 終わり）。端を書いていなければ、タブの端まで
fn columns_of(range: &Value) -> (Value, usize, usize) {
    assert_eq!(range["dimension"], "COLUMNS");
    let at = |k: &str, open: usize| range[k].as_u64().map_or(open, |n| n as usize);
    (range["sheetId"].clone(), at("startIndex", 0), at("endIndex", 200))
}

impl Tab {
    /// 行か列を挿入・削除する
    pub(super) fn resize(&mut self, insert: bool, rows: bool, a: usize, b: usize) -> Result<(), String> {
        let size = if rows { &mut self.rows } else { &mut self.cols };
        if a > *size || (!insert && b > *size) {
            return Err(format!("範囲の外: {} の {a}..{b}", self.title));
        }
        *size = if insert { *size + b - a } else { *size - (b - a) };
        fn edit<T: Clone>(v: &mut Vec<T>, blank: T, insert: bool, a: usize, b: usize) {
            v.resize(v.len().max(if insert { a } else { b }), blank.clone());
            v.splice(if insert { a..a } else { a..b }, if insert { vec![blank; b - a] } else { Vec::new() });
        }
        if !rows {
            let n = b - a;
            let at = |c: usize| if insert { if c < a { c } else { c + n } } else { c - c.min(b).saturating_sub(a) };
            self.hidden_cols = self.hidden_cols.iter().filter(|c| insert || !(a..b).contains(*c)).map(|c| at(*c)).collect();
            // グループの中か端に挿入すると、グループが広がる
            let start = |c: usize| if insert && c == a { c } else { at(c) };
            self.groups = self.groups.iter().map(|g| (start(g.0), at(g.1), g.2)).filter(|g| g.0 < g.1).collect();
        }
        if rows {
            edit(&mut self.cells, Vec::new(), insert, a, b);
            edit(&mut self.paints, Vec::new(), insert, a, b);
        } else {
            self.cells.iter_mut().for_each(|r| edit(r, Value::Null, insert, a, b));
            self.paints.iter_mut().for_each(|r| edit(r, Paint::default(), insert, a, b));
        }
        // 挿入した行・列は、前の行・列の色を引き継ぐ（メモは引き継がない）
        for k in if insert && a > 0 { a..b } else { 0..0 } {
            let bare = |p: &Paint| {
                let mut c = p.cell();
                c.as_object_mut().unwrap().remove("note");
                Paint::of(&c)
            };
            if rows {
                self.paints[k] = self.paints[a - 1].iter().map(bare).collect();
            } else {
                self.paints.iter_mut().for_each(|r| r[k] = bare(&r[a - 1]));
            }
        }
        Ok(())
    }

    pub(super) fn empty(id: i64, title: &str, rows: usize, cols: usize) -> Self {
        Self { id, title: title.into(), rows, cols, ..Default::default() }
    }

    /// 人が書く
    pub(super) fn put(&mut self, r: usize, c: usize, v: Value) {
        assert!(c < self.cols, "{} の {c}列目", self.title);
        self.rows = self.rows.max(r + 1); // 下に行を足して書く
        put(&mut self.cells, r, c, v);
    }

    pub(super) fn paint(&self, r: usize, c: usize) -> Paint {
        self.paints.get(r).and_then(|x| x.get(c)).cloned().unwrap_or_default()
    }

    pub(super) fn set_paint(&mut self, r: usize, c: usize, p: Paint) {
        put(&mut self.paints, r, c, p);
    }

    /// 人が色やメモを付ける（書いた項目だけが変わる）
    pub(super) fn dress(&mut self, r: usize, c: usize, change: Value) {
        let mut cell = self.paint(r, c).cell();
        for (at, v) in change.as_object().unwrap() {
            match at.as_str() {
                "note" => cell["note"] = v.clone(),
                "backgroundColor" => cell["userEnteredFormat"][at] = v.clone(),
                _ => cell["userEnteredFormat"]["textFormat"][at] = v.clone(),
            }
        }
        put(&mut self.paints, r, c, Paint::of(&cell));
    }

    /// 何か書いてある最後の行の、次の行（式とチェックのない欄は数えない）
    pub(super) fn below(&self) -> usize {
        let typed = |v: &Value| !v.is_null() && *v != false && v.as_str().is_none_or(|s| !s.is_empty() && !s.starts_with('='));
        self.cells.iter().rposition(|r| r.iter().any(typed)).map_or(0, |r| r + 1)
    }

    /// 表の下に `gap` 行あけて、行を足す（列, 値）
    pub(super) fn type_row(&mut self, gap: usize, cells: &[(usize, &str)]) {
        let r = self.below() + gap;
        cells.iter().for_each(|(c, v)| self.put(r, *c, json!(v)));
    }
}

impl Book {
    pub(super) fn tab(&mut self, title: &str) -> &mut Tab {
        self.tabs.iter_mut().find(|t| t.title == title).unwrap_or_else(|| panic!("タブ {title} がない"))
    }

    fn by_id(&mut self, id: &Value) -> Result<&mut Tab, String> {
        self.tabs.iter_mut().find(|t| Some(t.id) == id.as_i64()).ok_or(format!("No sheet with id: {id}"))
    }

    fn next(&mut self) -> i64 {
        self.serial += 1;
        self.serial
    }

    fn free(&self, id: i64, title: &str) -> Result<(), String> {
        if self.tabs.iter().any(|t| t.id == id || t.title == title) { Err(format!("already exists: {title}")) } else { Ok(()) }
    }

    fn apply(&mut self, req: &Value) -> Result<(), String> {
        let (kind, q) = req.as_object().unwrap().iter().next().unwrap();
        match kind.as_str() {
            "updateSpreadsheetProperties" => self.title = q["properties"]["title"].as_str().unwrap().into(),
            "addSheet" => {
                let p = &q["properties"];
                let (id, title) = (p["sheetId"].as_i64().unwrap(), p["title"].as_str().unwrap());
                self.free(id, title)?;
                let size = |k: &str| p["gridProperties"][k].as_u64().unwrap() as usize;
                let (rows, cols) = (size("rowCount"), size("columnCount"));
                let frozen = p["gridProperties"]["frozenColumnCount"].as_u64().unwrap_or(0) as usize;
                if frozen >= cols {
                    return Err("You can't freeze all visible columns on the sheet.".into());
                }
                self.tabs.push(Tab { id, title: title.into(), hidden: p["hidden"] == true, rows, cols, frozen, ..Default::default() });
            }
            "deleteSheet" => {
                let id = self.by_id(&q["sheetId"])?.id;
                self.tabs.retain(|t| t.id != id);
            }
            "updateSheetProperties" => {
                let p = &q["properties"];
                let title = p["title"].as_str().map(str::to_string);
                if let Some(t) = &title
                    && self.tabs.iter().any(|x| &x.title == t && Some(x.id) != p["sheetId"].as_i64())
                {
                    return Err(format!("already exists: {t}"));
                }
                let tab = self.by_id(&p["sheetId"])?;
                let frozen = p["gridProperties"]["frozenColumnCount"].as_u64().map_or(tab.frozen, |n| n as usize);
                if frozen > 0 && frozen >= tab.cols {
                    return Err("You can't freeze all visible columns on the sheet.".into());
                }
                if tab.merged.iter().any(|(a, b)| *a < frozen && frozen < *b) {
                    return Err("you can't freeze columns which contain only part of a merged cell".into());
                }
                tab.frozen = frozen;
                tab.title = title.unwrap_or(tab.title.clone());
                tab.hidden = p["hidden"].as_bool().unwrap_or(tab.hidden);
                let size = |k: &str, now: usize| p["gridProperties"][k].as_u64().map_or(now, |n| n as usize);
                (tab.rows, tab.cols) = (size("rowCount", tab.rows), size("columnCount", tab.cols));
                tab.cells.truncate(tab.rows);
                tab.cells.iter_mut().for_each(|r| r.truncate(tab.cols));
                if let Some(to) = p["index"].as_u64() {
                    let from = self.tabs.iter().position(|t| Some(t.id) == p["sheetId"].as_i64()).unwrap();
                    let tab = self.tabs.remove(from);
                    self.tabs.insert(to as usize, tab);
                }
            }
            "unmergeCells" => self.by_id(&q["range"]["sheetId"])?.merged.clear(),
            "mergeCells" => {
                let at = |k: &str| q["range"][k].as_u64().unwrap() as usize;
                let cols = (at("startColumnIndex"), at("endColumnIndex"));
                let tab = self.by_id(&q["range"]["sheetId"])?;
                if cols.0 < tab.frozen && tab.frozen < cols.1 {
                    return Err("You can't merge frozen and non-frozen columns.".into());
                }
                tab.merged.push(cols);
            }
            "insertDimension" | "deleteDimension" => {
                let g = &q["range"];
                let (a, b) = (g["startIndex"].as_u64().unwrap() as usize, g["endIndex"].as_u64().unwrap() as usize);
                let tab = self.by_id(&g["sheetId"])?;
                if g["dimension"] == "ROWS" {
                    let (insert, n) = (kind == "insertDimension", b - a);
                    let moved = tab.hidden_rows.iter().filter(|r| insert || !(a..b).contains(*r));
                    tab.hidden_rows = moved
                        .map(|r| {
                            if *r < a {
                                *r
                            } else if insert {
                                r + n
                            } else {
                                r - n
                            }
                        })
                        .collect();
                }
                // 固定した中で列を足す・消すと、固定する数も動く
                if g["dimension"] == "COLUMNS" && a < tab.frozen {
                    tab.frozen = if kind == "insertDimension" { tab.frozen + b - a } else { tab.frozen - (b.min(tab.frozen) - a) };
                }
                tab.resize(kind == "insertDimension", g["dimension"] == "ROWS", a, b)?;
            }
            "appendDimension" => {
                let n = q["length"].as_u64().unwrap() as usize;
                let tab = self.by_id(&q["sheetId"])?;
                *(if q["dimension"] == "ROWS" { &mut tab.rows } else { &mut tab.cols }) += n;
            }
            "updateCells" => {
                let fields = q["fields"].as_str().unwrap();
                let values = fields == "*" || fields.contains("userEnteredValue");
                // 色とメモは、いつも一緒に書く
                let paints = fields == "*" || fields.contains("note");
                let Some(start) = q.get("start") else {
                    let tab = self.by_id(&q["range"]["sheetId"])?;
                    if values {
                        tab.cells.clear();
                    }
                    if paints {
                        tab.paints.clear();
                    }
                    return Ok(());
                };
                let tab = self.by_id(&start["sheetId"])?;
                let (r0, c0) = (start["rowIndex"].as_u64().unwrap() as usize, start["columnIndex"].as_u64().unwrap() as usize);
                for (r, row) in q["rows"].as_array().unwrap().iter().enumerate() {
                    for (c, cell) in row["values"].as_array().unwrap().iter().enumerate() {
                        if r0 + r >= tab.rows || c0 + c >= tab.cols {
                            return Err(format!("範囲の外: {} の {},{}", tab.title, r0 + r, c0 + c));
                        }
                        if values {
                            let v = cell["userEnteredValue"].as_object().and_then(|v| v.values().next());
                            put(&mut tab.cells, r0 + r, c0 + c, v.cloned().unwrap_or(Value::Null));
                        }
                        if paints {
                            put(&mut tab.paints, r0 + r, c0 + c, Paint::of(cell));
                        }
                    }
                }
            }
            "addProtectedRange" => {
                let id = self.next();
                let g = &q["protectedRange"]["range"];
                let col = |k: &str| g[k].as_u64().map(|n| n as usize);
                let cols = col("startColumnIndex").unwrap_or(0)..col("endColumnIndex").unwrap_or(usize::MAX);
                self.by_id(&g["sheetId"])?.protections.push((id, cols));
            }
            "deleteProtectedRange" => {
                let id = q["protectedRangeId"].as_i64().unwrap();
                let tab = self.tabs.iter_mut().find(|t| t.protections.iter().any(|p| p.0 == id));
                tab.ok_or(format!("No protected range with id: {id}"))?.protections.retain(|p| p.0 != id);
            }
            "createDeveloperMetadata" => {
                let (id, m) = (self.next(), &q["developerMetadata"]);
                let entry = (id, m["metadataKey"].as_str().unwrap().into(), m["metadataValue"].as_str().unwrap().into());
                self.by_id(&m["location"]["sheetId"])?.metadata.push(entry);
            }
            "deleteDeveloperMetadata" => {
                let id = q["dataFilter"]["developerMetadataLookup"]["metadataId"].as_i64().unwrap();
                self.tabs.iter_mut().for_each(|t| t.metadata.retain(|m| m.0 != id));
            }
            "updateDeveloperMetadata" => {
                let id = q["dataFilters"][0]["developerMetadataLookup"]["metadataId"].as_i64().unwrap();
                let value = q["developerMetadata"]["metadataValue"].as_str().unwrap();
                self.tabs.iter_mut().flat_map(|t| &mut t.metadata).filter(|m| m.0 == id).for_each(|m| m.2 = value.into());
            }
            "addConditionalFormatRule" => {
                let id = &q["rule"]["ranges"][0]["sheetId"];
                self.by_id(id)?.rules.insert(q["index"].as_u64().unwrap() as usize, q["rule"].clone());
            }
            "deleteConditionalFormatRule" => {
                self.by_id(&q["sheetId"])?.rules.remove(q["index"].as_u64().unwrap() as usize);
            }
            "updateDimensionProperties" if q["fields"] == "hiddenByUser" && q["range"]["dimension"] == "ROWS" => {
                let g = &q["range"];
                let (a, b) = (g["startIndex"].as_u64().unwrap() as usize, g["endIndex"].as_u64().unwrap() as usize);
                let tab = self.by_id(&g["sheetId"])?;
                if b > tab.rows {
                    return Err(format!("範囲の外: {} の行 {b}", tab.title));
                }
                tab.hidden_rows.retain(|r| !(a..b).contains(r));
                if q["properties"]["hiddenByUser"] == true {
                    tab.hidden_rows.extend(a..b);
                }
            }
            "updateDimensionProperties"
                if q["fields"].as_str().unwrap().contains("hiddenByUser") && q["range"]["dimension"] == "COLUMNS" =>
            {
                let (id, a, b) = columns_of(&q["range"]);
                let tab = self.by_id(&id)?;
                tab.hidden_cols.retain(|c| !(a..b).contains(c));
                if q["properties"]["hiddenByUser"] == true {
                    tab.hidden_cols.extend(a..b);
                }
            }
            "addDimensionGroup" => {
                let (id, a, b) = columns_of(&q["range"]);
                let groups = &mut self.by_id(&id)?.groups;
                // 隣り合うグループは、1つにつながる
                let (joined, rest): (Vec<_>, Vec<_>) = groups.iter().partition(|g| g.0 == b || g.1 == a);
                let wide = joined.iter().fold((a, b), |w: (usize, usize), g: &(usize, usize, bool)| (w.0.min(g.0), w.1.max(g.1)));
                *groups = rest;
                groups.push((wide.0, wide.1, false));
            }
            "updateDimensionGroup" | "deleteDimensionGroup" => {
                let (id, a, b) = columns_of(if kind == "deleteDimensionGroup" { &q["range"] } else { &q["dimensionGroup"]["range"] });
                let tab = self.by_id(&id)?;
                let at = tab.groups.iter().position(|g| (g.0, g.1) == (a, b)).ok_or(format!("no dimension group: {a}..{b}"))?;
                if kind == "deleteDimensionGroup" {
                    tab.groups.remove(at);
                } else {
                    tab.groups[at].2 = q["dimensionGroup"]["collapsed"] == true;
                }
            }
            // 書式だけのもの
            _ => {}
        }
        Ok(())
    }

    fn info(&self) -> Value {
        let sheets: Vec<Value> = self
            .tabs
            .iter()
            .map(|t| {
                json!({
                    "properties": { "sheetId": t.id, "title": t.title, "hidden": t.hidden,
                        "gridProperties": { "rowCount": t.rows, "columnCount": t.cols } },
                    "columnGroups": t.groups.iter().map(|(a, b, shut)| json!({
                        "range": { "sheetId": t.id, "dimension": "COLUMNS", "startIndex": a, "endIndex": b },
                        "depth": 1, "collapsed": shut })).collect::<Vec<_>>(),
                    "conditionalFormats": t.rules,
                    "protectedRanges": t.protections.iter().map(|p| json!({ "protectedRangeId": p.0 })).collect::<Vec<_>>(),
                    "developerMetadata": t.metadata.iter().map(|(id, k, v)|
                        json!({ "metadataId": id, "metadataKey": k, "metadataValue": v })).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({ "properties": { "title": self.title }, "sheets": sheets })
    }
}

impl FakeSheets {
    pub(super) fn sheets(&self) -> Sheets {
        Sheets::new("sheet", Arc::new(StaticToken("t".into())), Arc::new(self.clone()))
    }

    /// 人がブラウザで直す（いつでも割り込める）
    pub(super) fn edit(&self, f: impl FnOnce(&mut Book)) {
        f(&mut self.0.book.lock().unwrap());
    }

    /// これまでの `batchUpdate` ごとの、要求の数
    pub(super) fn batches(&self) -> Vec<usize> {
        self.0.batches.lock().unwrap().clone()
    }

    pub(super) fn book(&self) -> Book {
        self.0.book.lock().unwrap().clone()
    }

    /// 次の `batchUpdate` の直前に走らせる（重ねて呼ぶと、その次、その次…）
    pub(super) fn before_batch(&self, f: impl FnOnce(&FakeSheets) + Send + 'static) {
        self.0.before_batch.lock().unwrap().push_back(Box::new(f));
    }

    /// 次の `batchUpdate` の、要求と要求のあいだごとに走らせる
    pub(super) fn during_batch(&self, f: impl FnMut(&mut Book) + Send + 'static) {
        *self.0.during_batch.lock().unwrap() = Some(Box::new(f));
    }

    /// 次の、値だけの書き込み（同期中の印）の直前に走らせる
    pub(super) fn before_values(&self, f: impl FnOnce(&FakeSheets) + Send + 'static) {
        self.0.before_values.lock().unwrap().push_back(Box::new(f));
    }

    pub(super) fn on_request(&self, f: Option<OnRequest>) {
        *self.0.on_request.lock().unwrap() = f;
    }

    fn respond(&self, req: &Request) -> Value {
        let path = req.url.split_once("/spreadsheets/sheet").unwrap().1;
        let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
        if path == ":batchUpdate" {
            let hook = self.0.before_batch.lock().unwrap().pop_front();
            if let Some(h) = hook {
                h(self);
            }
            self.0.batches.lock().unwrap().push(body["requests"].as_array().unwrap().len());
            let mut during = self.0.during_batch.lock().unwrap().take();
            let mut book = self.0.book.lock().unwrap();
            let mut next = book.clone();
            for r in body["requests"].as_array().unwrap() {
                if let Some(f) = &mut during {
                    f(&mut next);
                }
                if let Err(e) = next.apply(r) {
                    return json!({ "error": { "message": e } });
                }
            }
            *book = next;
            return json!({});
        }
        if req.method == Method::Post {
            let hook = self.0.before_values.lock().unwrap().pop_front();
            if let Some(h) = hook {
                h(self);
            }
        }
        let mut book = self.0.book.lock().unwrap();
        if path.starts_with("?fields=") {
            return book.info();
        }
        if let Some(query) = path.strip_prefix("?ranges=") {
            let titles = query.split('&').filter(|q| !q.starts_with("fields=")).map(|q| decode(q.trim_start_matches("ranges=")));
            let sheet = |title: String| {
                let t = book.tab(title.trim_matches('\''));
                let row = |r: &Vec<Paint>| json!({ "values": r.iter().map(Paint::cell).collect::<Vec<_>>() });
                json!({ "properties": { "sheetId": t.id }, "data": [{ "rowData": t.paints.iter().map(row).collect::<Vec<_>>() }] })
            };
            return json!({ "sheets": titles.map(sheet).collect::<Vec<_>>() });
        }
        if req.method == Method::Post {
            // 値だけの書き込みは、表の下に1行を足すもの（同期中の印）だけ
            let range = path.strip_prefix("/values/").and_then(|p| p.split_once(":append")).unwrap().0;
            let tab = book.tab(decode(range).trim_matches('\''));
            tab.cells = trimmed(&tab.cells);
            tab.rows += 1;
            tab.cells.push(body["values"][0].as_array().unwrap().clone());
            return json!({});
        }
        let (what, query) = path.split_once('?').unwrap();
        if what == "/values:batchGet" {
            // 計算した値で読むと、式のセルは空にする（計算しない）
            let raw = query.contains("valueRenderOption=FORMULA");
            let read = |v: &Value| if !raw && v.as_str().is_some_and(|s| s.starts_with('=')) { json!("") } else { v.clone() };
            let ranges: Vec<String> = query.split('&').filter_map(|q| q.strip_prefix("ranges=")).map(decode).collect();
            let values = ranges.iter().map(|r| {
                let cells = book.tab(r.trim_matches('\'')).cells.iter().map(|r| r.iter().map(read).collect()).collect();
                json!({ "values": trimmed(&cells) })
            });
            return json!({ "valueRanges": values.collect::<Vec<_>>() });
        }
        panic!("知らない要求: {path}")
    }
}

impl Http for FakeSheets {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        // 走らせるあいだは外しておく（中から同じシートに触れるように）
        let hook = self.0.on_request.lock().unwrap().take();
        if let Some(mut h) = hook {
            let alive = h(self);
            self.on_request(Some(h));
            if !alive {
                return Box::pin(async { Err(NetError("切れた".into())) });
            }
        }
        let v = self.respond(&req);
        let status = if v.get("error").is_some() { 400 } else { 200 };
        Box::pin(async move { Ok(Response { status, body: v.to_string().into_bytes() }) })
    }
}
