//! 表示用のタブに人が付けた色・線・セルのメモを、同期しても残す（docs/specs/sheet-sync.md の 5.8）。
//!
//! アプリが塗る色は決まった数しかないので（[`is_app_color`]）、それ以外の色は人が付けたものと分かる。
//! メモは、アプリの書いた部分を見えない文字ではさむ（[`NOTE_START`]・[`NOTE_END`]）。その外側は人が書いたもの。
//! 前に書いた見た目をどこかに控えておかなくてよく、アプリの版が変わっても見分けられる。

use std::collections::HashMap;

use serde_json::{Value, json};

use super::guide::{DUTY_HEAD_ROWS, DUTY_INDEX_COLS};
use super::request::{WHITE, is_app_color, rgb};
use crate::layout::{Grid, cell_str};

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

/// 「担当」タブの列の名前
pub(super) const DUTY_COLUMNS: [&str; 3] = ["時刻", "スキル", "攻撃"];

/// 「担当」タブに人が付けた見た目。行に ID がないので、メンバー・スキル・受ける攻撃（同じものは上から何番目か）で覚える
#[derive(Default)]
pub(super) struct DutyPaints(HashMap<(String, String, String, usize), [Paint; 3]>);

/// 「担当」タブの、1人ぶん（3列）の行の見分け方: 見出しはそのまま、あとはスキルと攻撃
fn duty_keys(rows: impl Iterator<Item = [String; 3]>) -> Vec<(String, String, String, usize)> {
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

/// 「担当」タブの表の始まり（メンバーの見出しの行, 左の列）。最初の「時刻」の1つ上。
/// 前の版の表には、その上の案内の行と、左の名前の列がない
fn duty_corner<R>(rows: &[R], text: impl Fn(&R, usize) -> String) -> (usize, usize) {
    let found = |(r, row): (usize, &R)| (0..=DUTY_INDEX_COLS).find(|c| text(row, *c) == DUTY_COLUMNS[0]).map(|c| (r.saturating_sub(1), c));
    rows.iter().enumerate().take(DUTY_HEAD_ROWS).find_map(found).unwrap_or_default()
}

impl DutyPaints {
    pub(super) fn read(now: &Grid, paints: &Paints) -> Self {
        let mut out = HashMap::new();
        let text = |r: &Vec<Value>, c: usize| r.get(c).map(cell_str).unwrap_or_default();
        let (top, left) = duty_corner(now, text);
        for c in (left..now.get(top).map_or(0, Vec::len)).step_by(3) {
            let keys = duty_keys(now[top..].iter().map(|r| [text(r, c), text(r, c + 1), text(r, c + 2)]));
            for (key, row) in keys.into_iter().zip(paints.iter().skip(top)) {
                let of = [0, 1, 2].map(|i| row.get(c + i).map(Paint::by_people).unwrap_or_default());
                if of.iter().any(|p| *p != Paint::default()) {
                    out.insert(key, of);
                }
            }
        }
        Self(out)
    }

    /// 書く表に重ねる
    pub(super) fn put_on(&self, rows: &mut [Vec<Value>]) {
        let text = |r: &Vec<Value>, c: usize| match r.get(c) {
            Some(x) => x["userEnteredValue"]["stringValue"].as_str().unwrap_or_default().to_string(),
            None => String::new(),
        };
        let (top, left) = duty_corner(rows, text);
        let rows = &mut rows[top..];
        for c in (left..rows.first().map_or(0, Vec::len)).step_by(3) {
            let keys = duty_keys(rows.iter().map(|r| [text(r, c), text(r, c + 1), text(r, c + 2)]));
            for (key, row) in keys.iter().zip(rows.iter_mut()) {
                for (i, p) in self.0.get(key).into_iter().flatten().enumerate() {
                    p.put_on(&mut row[c + i]);
                }
            }
        }
    }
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
