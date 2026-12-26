//! 同期で行・列がなくなるとき、アプリが書く欄に書かれたときの、人の書いたものの行き先（docs/specs/sheet-sync.md の 5.6）。
//!
//! 残せるものは場所を変えて残し、残す場所のないもの（なくなった列）は中身を知らせる。通信はしない。

use raid_room_core::schedule::day_label;
use raid_room_core::{Plan, Schedule, Session, format_time};
use serde_json::Value;

use super::ViewKind;
use super::align::{Shape, Tab, Typed};
use crate::canon::Canon;
use crate::layout::{
    COL_DAMAGE, COL_MITIGATION, COL_TAG, COL_TYPE, COL_TYPE_ICON, FIXED_KEYS, Grid, HEADER_ROWS, IN_MEMBERS, IN_MITIGATION, IN_SCHEDULE,
    KEY_ROW, Kept, Notice, VISIBLE_HEADER_ROWS, a1_col, cell_str, memo_owner,
};
use crate::schedule_view::{S_COUNT, S_MEMO, S_WEEKDAY, SCHEDULE_HEADERS, reply_text};

/// アプリが書く欄に書かれていたものを、同じセルのメモに移すときの文
pub(super) fn was_here(text: &str) -> String {
    format!("書かれていた「{text}」")
}

/// なくなった行・列の、人に見せる名前。シートに前に書いたときのもの
pub(super) struct Names<'a> {
    plan: Option<&'a Plan>,
    days: Schedule,
    people: Vec<crate::canon::Person>,
    /// 軽減表の今の中身（見出しからスキルの名前を読む）
    grid: &'a Grid,
    /// 名前の変わった人（前の名前, 今の名前）
    renames: &'a [(String, String)],
}

impl<'a> Names<'a> {
    pub(super) fn new(plan: Option<&'a Plan>, canon: &Canon, grid: &'a Grid, renames: &'a [(String, String)]) -> Self {
        Self { plan, days: canon.read_schedule(&mut Vec::new()), people: canon.read_people(), grid, renames }
    }

    /// 行（「1:05「全体攻撃」」「1/8（金）」）。時間はシートの見え方と同じに、秒まで
    pub(super) fn row(&self, id: &str) -> String {
        if let Some(e) = self.plan.and_then(|p| p.event(id)) {
            return format!("{}「{}」", format_time(e.time.trunc()), e.name);
        }
        if let Some(t) = id.strip_prefix("t:").and_then(|t| t.parse::<f32>().ok()) {
            return format_time(t.trunc());
        }
        if let Some(s) = self.days.get(id) {
            return day_label(&s.date);
        }
        self.people.iter().find(|p| p.id == id).map(|p| format!("「{}」", p.name)).unwrap_or_default()
    }

    /// 列（「ST リプライザル」「ST のメモ」）。1行目が見出しのタブなら、見出しのまま
    pub(super) fn col(&self, key: &str) -> String {
        let name = |m: &str| self.plan.and_then(|p| p.member(m)).map(|m| m.name.clone()).unwrap_or_default();
        if let Some(Some(m)) = memo_owner(key) {
            return format!("{} のメモ", name(m));
        }
        let Some((member, _)) = key.split_once('|') else { return key.to_string() };
        let at = self.grid.get(KEY_ROW).and_then(|r| r.iter().position(|v| cell_str(v) == key));
        let skill = at.and_then(|c| self.grid[VISIBLE_HEADER_ROWS - 1].get(c)).map(cell_str).unwrap_or_default();
        format!("{} {skill}", name(member))
    }

    /// 「日程」の読めない書き込みの列を、名前の変わった人の今の名前にする
    pub(super) fn rename_columns(&self, kept: &mut [Kept]) {
        let rename = |key: &mut String| {
            if let Some((_, new)) = self.renames.iter().find(|r| r.0 == *key) {
                key.clone_from(new);
            }
        };
        for k in kept {
            match k {
                Kept::Cell { tab, key, .. } if *tab == IN_SCHEDULE => rename(key),
                Kept::Line { tab, cells, .. } if *tab == IN_SCHEDULE => cells.iter_mut().for_each(|c| rename(&mut c.0)),
                _ => {}
            }
        }
    }
}

/// 「日程」の、読めない書き込みのある人の列。`ours` はアプリの書いた列か。
/// 人が自分で足した列（「費用」など）に書いたものは、列ごとそのまま残るので、`kept` から外す
pub(super) fn unread_columns(kept: &mut Vec<Kept>, ours: impl Fn(&str) -> bool) -> Vec<String> {
    let ours = |key: &str| SCHEDULE_HEADERS.contains(&key) || ours(key);
    let mut out = Vec::new();
    kept.retain_mut(|k| match k {
        Kept::Cell { tab, key, .. } if *tab == IN_SCHEDULE => {
            out.extend(ours(key).then(|| key.clone()));
            ours(key)
        }
        Kept::Line { tab, cells, .. } if *tab == IN_SCHEDULE => {
            cells.retain(|c| ours(&c.0));
            out.extend(cells.iter().map(|c| c.0.clone()));
            true
        }
        _ => true,
    });
    out.retain(|k| !SCHEDULE_HEADERS.contains(&k.as_str()));
    out
}

/// 今の行ごとの ID（中身の持ち主が分かっていれば、そちら）
pub(super) fn row_ids(grid: &Grid, key_row: usize, key: &str, adopted: &[(&str, usize, String)], tab: &str) -> Vec<String> {
    let col = grid.get(key_row).and_then(|r| r.iter().position(|v| cell_str(v) == key));
    let mut ids: Vec<String> = grid.iter().map(|r| col.and_then(|c| r.get(c)).map(cell_str).unwrap_or_default()).collect();
    for (_, r, id) in adopted.iter().filter(|a| a.0 == tab) {
        if let Some(x) = ids.get_mut(*r) {
            x.clone_from(id);
        }
    }
    ids
}

/// アプリが書く欄（ダメージ・軽減・アイコン、日程の曜日・参加、時刻だけの行の区分・種類）に、人が書いたもの。
/// `ids` は行ごとの ID、`plan` は前に書いた軽減表。アプリが式を書く列の式は、だれが書いたか見分けられないので数えない
pub(super) fn typed_over(kind: ViewKind, grid: &Grid, ids: &[String], plan: Option<&Plan>, unsorted: bool) -> Vec<Typed> {
    let (head, key_row, keys): (_, _, Vec<&str>) = match kind {
        ViewKind::Mitigation => {
            (HEADER_ROWS, KEY_ROW, [COL_TYPE_ICON, COL_DAMAGE, COL_MITIGATION, COL_TAG, COL_TYPE].map(|c| FIXED_KEYS[c]).to_vec())
        }
        ViewKind::Schedule => (1, 0, [S_WEEKDAY, S_COUNT].map(|c| SCHEDULE_HEADERS[c]).to_vec()),
        _ => return Vec::new(),
    };
    let Some(heads) = grid.get(key_row) else { return Vec::new() };
    let mut out = Vec::new();
    for key in keys {
        let Some(col) = heads.iter().position(|v| cell_str(v) == key) else { continue };
        // 区分と種類は、攻撃の行なら読んでいる。人が足した行は、読めなければ行ごと残している
        let formulas = ![COL_DAMAGE, COL_TAG, COL_TYPE].iter().any(|c| FIXED_KEYS[*c] == key);
        let free_only = [COL_TAG, COL_TYPE].iter().any(|c| FIXED_KEYS[*c] == key);
        for (row, line) in grid.iter().enumerate().skip(head) {
            let Some(v) = line.get(col) else { continue };
            let text = cell_str(v);
            // 並べ替えやコピーで、別の攻撃のダメージが写っていることもある
            let ours = key == FIXED_KEYS[COL_DAMAGE]
                && v.as_f64().is_some_and(|n| plan.is_some_and(|p| p.events.iter().any(|e| e.max_damage.is_some_and(|d| d as f64 == n))));
            let read = free_only && (unsorted || !ids[row].starts_with("t:"));
            if !(text.is_empty() || (formulas && text.starts_with('=')) || matches!(v, Value::Bool(_)) || ours || read) {
                out.push(Typed { row, col, text });
            }
        }
    }
    out
}

/// 場所の変わったものを知らせる。返すのは、列がなくなって残せないもの（人に見せる文字）
pub(super) fn tell_moved(tab: &'static str, shape: &Shape, now: &Tab, grid: &Grid, names: &Names, out: &mut Vec<Notice>) -> Vec<String> {
    let bottom = shape.head + shape.rows.len();
    for t in &shape.typed {
        // 表の下のものは、そのまま残る
        if now.row_now(t.row).is_some_and(|r| r < bottom) {
            out.push(Notice::cell(tab, t.row, t.col, "アプリが書く欄なので、書かれていたものはセルのメモに移しました"));
        }
    }
    // 何の行のものだったかは、セルのメモに書いてある
    out.extend(now.leftover.cells.iter().map(|(r, c)| Notice::cell(tab, *r, *c, "消えた行から移しました")));
    for c in &now.leftover.cols {
        let head = grid.iter().take(shape.head).filter_map(|r| r.get(*c)).map(cell_str).find(|t| !t.is_empty());
        let head = head.map(|t| format!("「{t}」")).unwrap_or_default();
        let to = now.col_now(*c).map(a1_col).unwrap_or_default();
        out.push(about(tab, format!("途中に足した列{head}を、右の {to}列 に移しました。合計などの式は直してください")));
    }
    let key = |c: usize| grid.get(shape.key_row).and_then(|r| r.get(c)).map(cell_str).unwrap_or_default();
    let lost = |(r, c, text): &(usize, usize, String)| {
        format!("{} {}のセルのメモ「{text}」", (shape.label)(*r), names.col(&key(*c))).trim().to_string()
    };
    now.leftover.notes.iter().map(lost).collect()
}

/// タブのことの知らせ。軽減表のことは、アプリが軽減表の名前を付けて出す
fn about(tab: &'static str, text: String) -> Notice {
    if tab == IN_MITIGATION { text.into() } else { Notice::tab(tab, text) }
}

/// 列がなくなって残せないものの知らせ（タブごと）
pub(super) fn lost_notes(lost: &[(&'static str, Vec<String>)]) -> Vec<Notice> {
    let of = |tab: &'static str| {
        let all: Vec<&str> = lost.iter().filter(|l| l.0 == tab).flat_map(|l| &l.1).map(String::as_str).collect();
        (!all.is_empty()).then(|| about(tab, format!("消えた列に書かれていたもの\n{}", all.join("、"))))
    };
    [IN_MITIGATION, IN_SCHEDULE, IN_MEMBERS].into_iter().filter_map(of).collect()
}

/// この PC で消していないのになくなった練習日と、そこに書かれていたもの。`was` はアプリの日程、`now` は合わせた日程。
/// `sheet` は「日程」の今の中身と行ごとの ID（一部の列だけが並べ替えられていて、行と中身が合わなければ None）
pub(super) fn gone_days(was: &Schedule, now: &Schedule, sheet: Option<(&Grid, &[String])>) -> Option<Notice> {
    let (grid, ids) = sheet.map_or((&[][..], &[][..]), |(g, ids)| (g.as_slice(), ids));
    let head = grid.first().map(Vec::as_slice).unwrap_or_default();
    let line = |s: &Session| {
        // 日付だけを消した行には、まだ取り込んでいないものが残っている
        let row = grid.iter().zip(ids).skip(1).find(|(_, id)| **id == s.id).map(|x| x.0);
        let typed = |name: &str| {
            let c = head.iter().position(|v| cell_str(v) == name)?;
            row?.get(c).map(cell_str).filter(|t| !t.is_empty())
        };
        let mut people: Vec<String> = s.replies.keys().cloned().collect();
        let known = |n: &String| SCHEDULE_HEADERS.contains(&n.as_str()) || people.contains(n);
        let more: Vec<String> = head.iter().map(cell_str).filter(|n| !n.is_empty() && !known(n) && typed(n).is_some()).collect();
        people.extend(more);
        let answer = |n: &String| typed(n).or_else(|| s.replies.get(n).map(reply_text)).map(|t| format!("{n} {t}"));
        let memo = typed(SCHEDULE_HEADERS[S_MEMO]).unwrap_or_else(|| s.memo.clone());
        let mut items: Vec<String> = people.iter().filter_map(answer).collect();
        items.extend((!memo.is_empty()).then(|| format!("メモ「{memo}」")));
        (!items.is_empty()).then(|| format!("{}: {}", s.label(), items.join("、")))
    };
    let days: Vec<String> = was.sessions.iter().filter(|s| now.get(&s.id).is_none()).filter_map(line).collect();
    (!days.is_empty()).then(|| Notice::tab(IN_SCHEDULE, format!("消された練習日に書かれていたもの\n{}", days.join("\n"))))
}
