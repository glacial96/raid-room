//! 表示用のタブに人が付けた色・線・セルのメモを、同期しても残す（docs/specs/sheet-sync.md の 5.8）。
//!
//! アプリが塗る色は決まった数しかないので（[`is_app_color`]）、それ以外の色は人が付けたものと分かる。
//! メモは、アプリの書いた部分を見えない文字ではさむ（[`NOTE_START`]・[`NOTE_END`]）。その外側は人が書いたもの。
//! 前に書いた見た目をどこかに控えておかなくてよく、アプリの版が変わっても見分けられる。

use std::collections::HashMap;

use serde_json::{Value, json};

use super::duties::Text;
use super::guide::{DUTY_TABLE_HEAD, DUTY_WIDTH};
use super::request::{WHITE, is_app_color, rgb};

/// アプリの書いたメモの始まりと終わりの印（幅のない文字の、ふつうは現れない並び）
const NOTE_START: &str = "\u{200b}\u{200c}\u{200b}";
const NOTE_END: &str = "\u{200c}\u{200b}\u{200c}";

/// [`Paint`] だけを書くときの `fields`
pub(super) const PAINT_FIELDS: &str =
    "userEnteredFormat.backgroundColor,userEnteredFormat.textFormat(foregroundColor,italic,underline,strikethrough),note";
/// それ以外の、アプリが決める書式の `fields`
pub(super) const FORMAT_FIELDS: &str =
    "userEnteredFormat(numberFormat,borders,horizontalAlignment,verticalAlignment,wrapStrategy,textRotation,textFormat(bold,fontSize))";
/// [`Paint`] を読むときの `fields`（`rowData.values` の中）
pub(super) const READ_FIELDS: &str = "note,userEnteredFormat(backgroundColor,textFormat(foregroundColor,italic,underline,strikethrough))";

/// 1つのセルの、人も付けることのある見た目
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Paint {
    bg: Option<u32>,
    fg: Option<u32>,
    /// 斜体・下線・取り消し線（アプリは使わない）
    lines: [bool; 3],
    note: String,
}

pub(super) type Paints = Vec<Vec<Paint>>;

const LINES: [&str; 3] = ["italic", "underline", "strikethrough"];

fn color(v: &Value) -> Option<u32> {
    let part = |k: &str| (v[k].as_f64().unwrap_or(0.0) * 255.0).round() as u32;
    v.is_object().then(|| part("red") << 16 | part("green") << 8 | part("blue"))
}

impl Paint {
    /// セル（API の形）から
    pub(super) fn of(cell: &Value) -> Self {
        let f = &cell["userEnteredFormat"];
        let text = &f["textFormat"];
        Self {
            bg: color(&f["backgroundColor"]),
            fg: color(&text["foregroundColor"]),
            lines: LINES.map(|k| text[k] == true),
            note: cell["note"].as_str().unwrap_or_default().to_string(),
        }
    }

    /// 読んだタブ（`spreadsheets.get` の `sheets` の1つ）の、すべてのセル
    pub(super) fn read_tab(sheet: &Value) -> Paints {
        let rows = sheet["data"][0]["rowData"].as_array().into_iter().flatten();
        rows.map(|r| r["values"].as_array().into_iter().flatten().map(Self::of).collect()).collect()
    }

    /// 人が付けたものだけ
    pub(super) fn by_people(&self) -> Self {
        let bg = self.bg.filter(|c| !is_app_color(*c));
        // 白い文字はアプリも（見出しで）使う。人が塗ったセルなら、その色に合わせて人が選んだもの
        let fg = self.fg.filter(|c| if *c == WHITE { bg.is_some() } else { !is_app_color(*c) });
        Self { bg, fg, lines: self.lines, note: peoples_note(&self.note) }
    }

    /// アプリの付けたい見た目（`app`）に、人が付けたもの（`self`）を重ねる
    pub(super) fn over(&self, app: &Self) -> Self {
        Self { bg: self.bg.or(app.bg), fg: self.fg.or(app.fg), lines: self.lines, note: join_notes(&self.note, &app.note) }
    }

    /// アプリのメモを付けるとき、前に付けたもの（`was`）があれば、それのままにする
    pub(super) fn keep_note(&mut self, was: &Self) {
        if let Some((note, _)) = was.note.split_once(NOTE_START).and_then(|x| x.1.split_once(NOTE_END))
            && !self.note.is_empty()
        {
            self.note = note.to_string();
        }
    }

    /// 書くセルに、この見た目を付ける
    pub(super) fn put_on(&self, cell: &mut Value) {
        if let Some(c) = self.bg {
            cell["userEnteredFormat"]["backgroundColor"] = rgb(c);
        }
        if let Some(c) = self.fg {
            cell["userEnteredFormat"]["textFormat"]["foregroundColor"] = rgb(c);
        }
        for (k, _) in LINES.iter().zip(self.lines).filter(|(_, on)| *on) {
            cell["userEnteredFormat"]["textFormat"][*k] = json!(true);
        }
        if !self.note.is_empty() {
            cell["note"] = json!(self.note);
        }
    }

    /// この見た目だけのセル（[`PAINT_FIELDS`] で書く）
    pub(super) fn cell(&self) -> Value {
        let mut cell = json!({});
        self.put_on(&mut cell);
        cell
    }
}

/// メモのうち、人が書いた部分
fn peoples_note(note: &str) -> String {
    let mut out = String::new();
    let mut rest = note;
    while let Some((before, after)) = rest.split_once(NOTE_START) {
        out.push_str(before);
        rest = after.split_once(NOTE_END).map_or("", |x| x.1);
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// 人の書いたメモの下に、アプリのメモを付ける
fn join_notes(people: &str, app: &str) -> String {
    if app.is_empty() {
        return people.to_string();
    }
    let marked = format!("{NOTE_START}{app}{NOTE_END}");
    // 印のない、アプリと同じメモは、印を付ける前の版が書いたもの
    if people.is_empty() || app.contains(people) { marked } else { format!("{people}\n{marked}") }
}

/// 「担当」タブに人が付けた見た目。行に ID がないので、メンバー・スキル・受ける攻撃（同じものは上から何番目か）で覚える
#[derive(Default)]
pub(super) struct DutyPaints {
    paints: HashMap<DutyKey, [Paint; DUTY_WIDTH]>,
    /// 人が表に書いたもの（行, 列の番号, 文）。セルのメモに移す
    written: Vec<(DutyKey, usize, String)>,
    /// 表の外（左の名前の列と、上の案内）
    margin: HashMap<MarginKey, Paint>,
}

/// メンバー・スキル・攻撃・上から何番目か
type DutyKey = (String, String, String, usize);

/// 表の外のセルの見分け方。メンバーを並べ替えると行が変わるので、名前があれば名前で
#[derive(PartialEq, Eq, Hash)]
enum MarginKey {
    Guide,
    Name(String),
    Row(usize),
}

/// 表の外で、人が見た目を付けることのあるセル（行, 列）。`corner` は表の始まり
fn margin(table: &Text, (top, left): (usize, usize)) -> Vec<((usize, usize), MarginKey)> {
    if left == 0 {
        return Vec::new();
    }
    let names = table.iter().enumerate().map(|(r, row)| {
        let name = row.get(left - 1).filter(|v| r >= top + DUTY_TABLE_HEAD && !v.is_empty());
        ((r, left - 1), name.map_or(MarginKey::Row(r), |n| MarginKey::Name(n.clone())))
    });
    names.chain(top.checked_sub(1).map(|r| ((r, left), MarginKey::Guide))).collect()
}

/// 「担当」タブの、1人ぶんの行の見分け方: 見出しの2行はそのまま、あとはスキルと攻撃
fn duty_keys(rows: impl Iterator<Item = [String; DUTY_WIDTH]>) -> Vec<DutyKey> {
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut member = String::new();
    rows.enumerate()
        .map(|(r, [first, skill, attack])| {
            if r == 0 {
                member = first;
                return (member.clone(), String::new(), String::new(), 0);
            }
            let nth = seen.entry((skill.clone(), attack.clone())).or_default();
            *nth += 1;
            (member.clone(), skill, attack, *nth)
        })
        .collect()
}

impl DutyPaints {
    /// `now` は今のタブの文字（人が書いたものは除いて、アプリの書いた中身に戻したもの）、`corner` は表の始まり
    pub(super) fn read(now: &Text, paints: &Paints, corner: (usize, usize)) -> Self {
        let mut out = Self::default();
        let (top, left) = corner;
        let table = now.get(top..).unwrap_or_default();
        for c in (left..table.iter().map(Vec::len).max().unwrap_or(0)).step_by(DUTY_WIDTH) {
            for (key, row) in keys_at(table, c).into_iter().zip(paints.iter().skip(top)) {
                let of = std::array::from_fn(|i| row.get(c + i).map(Paint::by_people).unwrap_or_default());
                if of.iter().any(|p| *p != Paint::default()) {
                    out.paints.insert(key, of);
                }
            }
        }
        for ((r, c), key) in margin(now, corner) {
            let Some(p) = paints.get(r).and_then(|x| x.get(c)).map(Paint::by_people) else { continue };
            // リンクの文字の色と下線は Sheets が付けるので、人のものと見分けられない。地の色とメモだけを残す
            let p = Paint { bg: p.bg, note: p.note, ..Default::default() };
            if p != Paint::default() {
                out.margin.insert(key, p);
            }
        }
        out
    }

    /// 人が書いたものを、書かれたセル（`table` の行・列）のメモに移す
    pub(super) fn add_written(&mut self, table: &Text, (r, c): (usize, usize), text: &str) {
        if let Some(key) = keys_at(table, c - c % DUTY_WIDTH).into_iter().nth(r) {
            self.written.push((key, c % DUTY_WIDTH, format!("{text}\n\nここは読むだけの一覧です。「軽減表」か「コメント」へ")));
        }
    }

    /// 書くタブに重ねる。`corner` は表の始まり
    pub(super) fn put_on(&self, rows: &mut [Vec<Value>], corner: (usize, usize)) {
        let all = super::duties::text_of(rows);
        let (top, left) = corner;
        let table = all.get(top..).unwrap_or_default();
        let mut places: HashMap<DutyKey, (usize, usize)> = HashMap::new();
        for c in (left..table.first().map_or(0, Vec::len)).step_by(DUTY_WIDTH) {
            places.extend(keys_at(table, c).into_iter().enumerate().map(|(r, key)| (key, (top + r, c))));
        }
        let mut dress: HashMap<(usize, usize), Paint> = HashMap::new();
        for (key, group) in &self.paints {
            if let Some((r, c)) = places.get(key) {
                dress.extend(group.iter().enumerate().map(|(i, p)| ((*r, c + i), p.clone())));
            }
        }
        dress.extend(margin(&all, corner).into_iter().filter_map(|(at, key)| Some((at, self.margin.get(&key)?.clone()))));
        for (key, i, text) in &self.written {
            // 行がなくなっていれば、その人の見出しに。人もいなければ、いちばん左の見出しに
            let head = (key.0.clone(), String::new(), String::new(), 0);
            let at = places.get(key).map(|(r, c)| (*r, c + i)).or(places.get(&head).copied()).unwrap_or(corner);
            let note = &mut dress.entry(at).or_default().note;
            if !note.contains(text.as_str()) {
                *note = if note.is_empty() { text.clone() } else { format!("{note}\n{text}") };
            }
        }
        for ((r, c), p) in dress {
            if let Some(cell) = rows.get_mut(r).and_then(|x| x.get_mut(c)) {
                p.put_on(cell);
            }
        }
    }
}

/// 1人ぶんの列（`c` から3列）の、行ごとの見分け方
fn keys_at(table: &[Vec<String>], c: usize) -> Vec<DutyKey> {
    duty_keys(table.iter().map(|r| std::array::from_fn(|i| r.get(c + i).cloned().unwrap_or_default())))
}

#[cfg(test)]
mod tests {
    use super::super::request::DIM_TEXT;
    use super::*;

    fn paint(bg: Option<u32>, fg: Option<u32>, note: &str) -> Paint {
        Paint { bg, fg, note: note.into(), ..Default::default() }
    }

    #[test]
    fn colors_of_people_and_the_app_are_told_apart() {
        let app = paint(Some(0xfff4d6), Some(DIM_TEXT), "");
        assert_eq!(app.by_people(), Paint::default());
        // 人の黄色。文字の色はアプリのまま
        let p = paint(Some(0xffff00), Some(DIM_TEXT), "");
        assert_eq!(p.by_people(), paint(Some(0xffff00), None, ""));
        // 攻撃の区分が変わっても、人の色が残る
        assert_eq!(p.by_people().over(&paint(Some(0xfde8e8), None, "")), paint(Some(0xffff00), None, ""));
        // 白で塗ったのも、黒くしたのも人
        assert_eq!(paint(Some(0xffffff), Some(0), "").by_people(), paint(Some(0xffffff), Some(0), ""));
        // 書いて、読み直しても同じ
        let mut p = paint(Some(0xffff00), Some(0x0000ff), "x");
        p.lines = [false, true, true];
        assert_eq!(Paint::of(&p.cell()), p);
    }

    #[test]
    fn notes_of_people_are_kept_beside_the_apps() {
        let write = |now: &str, app: &str| join_notes(&peoples_note(now), app);
        let first = write("", "説明");
        assert_eq!(peoples_note(&first), "");
        // アプリのメモの後ろにも前にも書ける。アプリのメモだけが変わり、なくなる
        for edited in [format!("{first}\n人のメモ"), format!("人のメモ\n{first}"), "人のメモ".into()] {
            let next = write(&edited, "新しい説明");
            assert_eq!(peoples_note(&next), "人のメモ");
            assert_eq!(next.matches("説明").count(), 1);
            assert_eq!(write(&next, "新しい説明"), next, "何度書いても増えない");
            assert_eq!(write(&next, ""), "人のメモ");
        }
        // 印のない前の版のメモは、二重にしない
        assert_eq!(write("説明", "説明"), first);
    }
}
