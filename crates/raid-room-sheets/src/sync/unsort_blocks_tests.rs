//! 「日程」「コメント」で一部の列だけを並べ替えても、出欠や本文が別の行のものにならないことを確かめる
//! （docs/specs/sheet-sync.md の 5.7）。

use raid_room_core::{Attend, CommentTarget};

use super::fake::{Book, FakeSheets};
use super::people_tests::{YELLOW, bg, mine, row_of, sort_visible};
use super::race_tests::{App, assert_settled, start};
use super::*;
use crate::layout::{C_AUTHOR, C_BODY, C_MEMBER, C_REPLY, C_TIME};
use crate::schedule_view::{S_DATE, S_MEMO, S_START, reply_text};

const DAYS: [&str; 5] = ["2027-01-08", "2027-01-15", "2027-01-22", "2027-01-29", "2027-02-05"];
const MT: usize = SCHEDULE_HEADERS.len();
const ST: usize = MT + 1;

/// 毎週同じ時刻の練習日。出欠は日ごとに違う。`vary` なら、開始とメモも違う
fn weeks(vary: bool) -> (FakeSheets, App) {
    let (s, mut a, _) = start();
    for d in &DAYS[1..] {
        a.schedule.add(d, "21:00", "24:00", "a");
    }
    let marks = [(Some(Attend::Yes), Some(Attend::No)), (None, Some(Attend::Yes)), (Some(Attend::Maybe), None)];
    for (i, x) in a.schedule.sessions.clone().iter().enumerate() {
        a.schedule.set_reply(&x.id, "MT", marks[i % 3].0);
        a.schedule.set_reply(&x.id, "ST", marks[(i / 2) % 3].1);
        if vary {
            let x = a.schedule.get_mut(&x.id).unwrap();
            x.start = ["21:00", "20:00", "22:00", "21:30", "20:30"][i].into();
            x.memo = ["3層", "", "練習", "4層", "予備"][i].into();
        }
    }
    a.sync(&s);
    (s, a)
}

/// 対象と書いた人の違うコメント
fn talk() -> (FakeSheets, App) {
    let (s, mut a, _) = start();
    for (m, t, who, body) in [
        ("m1", 10.0, "MT", "ここで使う"),
        ("m2", 25.0, "ST", "あとにずらす"),
        ("m1", 40.0, "H1", "足りないかも"),
        ("m2", 55.0, "MT", "了解"),
        ("m1", 70.0, "D1", "北で受ける"),
    ] {
        a.plan.add_comment(CommentTarget::Member { member: m.into(), time: t }, who, body);
    }
    a.plan.add_comment(CommentTarget::Plan, "H1", "今日は3層から");
    a.sync(&s);
    (s, a)
}

fn counts(r: &SyncReport) -> (usize, usize, usize) {
    (r.sheet_edits.added, r.sheet_edits.changed, r.sheet_edits.removed)
}

/// 一部の列だけの並べ替えの知らせ
fn told(r: &SyncReport) -> Vec<String> {
    notice_texts(&r.sheet_edits.warnings).into_iter().filter(|n| n.contains("一部の列だけが並べ替えられていた")).collect()
}

fn session<'a>(a: &'a App, date: &str) -> &'a raid_room_core::Session {
    a.schedule.sessions.iter().find(|x| x.date == date).unwrap()
}

fn serial(date: &str) -> Value {
    json!(raid_room_core::schedule::serial_from_date(date).unwrap())
}

fn day_row(b: &mut Book, date: &str) -> usize {
    b.tab("日程").cells.iter().position(|r| r.get(S_DATE).and_then(Value::as_f64) == serial(date).as_f64()).unwrap()
}

fn sort_dates(b: &mut Book, down: bool) {
    let end = b.tab("日程").below();
    sort_visible(b, "日程", 1..end, S_DATE..S_DATE + 1, S_DATE, down);
}

/// `cols` の列の、どこからどこまでを、どの列で並べ替えるかの全部（逆順も）
fn every_sort(cols: std::ops::Range<usize>) -> Vec<(std::ops::Range<usize>, usize, bool)> {
    let ranges = cols.clone().flat_map(|a| (a + 1..=cols.end).map(move |b| a..b));
    ranges.flat_map(|r| r.clone().flat_map(move |by| [(r.clone(), by, true), (r.clone(), by, false)])).collect()
}

/// どの列からどの列までを選んで、どの列で並べ替えても、日程は変わらない。
/// 日付を含めずに、2行だけ、または1つの列だけが変わったものは、直したものとして読む（曜日と参加はアプリが計算する式なので、並べ替えの基準にしない）
#[test]
fn sorting_some_columns_of_the_schedule_changes_nothing() {
    for vary in [false, true] {
        let (s, a) = weeks(vary);
        for (cols, by, down) in every_sort(S_DATE..ST + 1).into_iter().filter(|x| ![S_WEEKDAY, S_COUNT].contains(&x.1)) {
            let mut b = s.book();
            sort_visible(&mut b, "日程", 1..6, cols.clone(), by, down);
            let mut now = a.schedule.clone();
            let e = apply_schedule_edits(&mut now, &b.tab("日程").cells, "x", "2026-12-24").unwrap();
            // 1つの列だけが変わったものは、付け替えたのと見分けられない
            let (was, is) = (s.book().tab("日程").cells.clone(), b.tab("日程").cells.clone());
            let moved = |c: usize| (1..6).any(|r| was[r].get(c) != is[r].get(c));
            let one = cols.clone().filter(|c| ![S_WEEKDAY, S_COUNT].contains(c) && moved(*c)).count() < 2;
            let edit = cols.start > S_DATE && (e.changed == 2 || one);
            assert!(now == a.schedule || edit, "{vary} {cols:?} {by} {down} {e:?}");
        }
    }
}

/// どの列からどの列までを選んで、どの列で並べ替えても、コメントは変わらない。
/// 内容を含めずに、2行だけ、またはメンバーの列だけが変わったものは、直したものとして読む
#[test]
fn sorting_some_columns_of_the_comments_changes_nothing() {
    let (s, a) = talk();
    for (cols, by, down) in every_sort(C_TIME..C_REPLY + 1) {
        let mut b = s.book();
        sort_visible(&mut b, "コメント", 1..7, cols.clone(), by, down);
        let mut now = a.plan.clone();
        let e = apply_comment_edits(&mut now, &b.tab("コメント").cells).unwrap();
        let edit = !cols.contains(&C_BODY) && e.changed == 2 || cols == (C_MEMBER..C_MEMBER + 1) || cols == (C_MEMBER..C_BODY);
        assert!(now.to_json() == a.plan.to_json() || edit, "{cols:?} {by} {down} {e:?}");
    }
}

/// 日付の列だけの並べ替えは、元に戻して知らせる。色も日付についていく
#[test]
fn sorted_dates_are_put_back_and_reported() {
    for down in [true, false] {
        let (s, mut a) = weeks(false);
        let before = a.schedule.clone();
        s.edit(|b| {
            b.tab("日程").dress(2, S_DATE, bg(YELLOW));
            sort_dates(b, true);
            if !down {
                // 2行だけ
                sort_dates(b, false);
                sort_visible(b, "日程", 2..4, S_DATE..S_DATE + 1, S_DATE, true);
            }
        });
        let r = a.sync(&s);
        assert_eq!((told(&r).len(), r.sheet_edits.warnings.len()), (1, 1), "{:?}", r.sheet_edits);
        assert_eq!(a.schedule, before);
        let mut b = s.book();
        let r = day_row(&mut b, DAYS[1]);
        assert_eq!(mine(&mut b, "日程", r, S_DATE), json!({ "userEnteredFormat": bg(YELLOW) }));
        assert_settled(&s, &mut a);
    }
}

/// 並べ替えと一緒に足した・直した・消した練習日は、それぞれの日のものになる
#[test]
fn sessions_added_moved_or_deleted_with_the_sort_are_read() {
    for down in [true, false] {
        // 足した（2日。時刻は同じ）
        let (s, mut a) = weeks(false);
        let before = a.schedule.clone();
        s.edit(|b| {
            for d in ["2027-01-10", "2027-01-30"] {
                let r = b.tab("日程").below();
                b.tab("日程").put(r, S_DATE, serial(d));
                b.tab("日程").put(r, S_START, json!("20:00"));
            }
            sort_dates(b, down);
        });
        let r = a.sync(&s);
        assert_eq!((counts(&r), told(&r).len()), ((2, 0, 0), 1), "{:?} {:?}", r.sheet_edits, r.notes);
        for d in DAYS {
            assert_eq!(Some(session(&a, d)), before.sessions.iter().find(|x| x.date == d));
        }
        for d in ["2027-01-10", "2027-01-30"] {
            assert_eq!((session(&a, d).start.as_str(), session(&a, d).replies.len()), ("20:00", 0));
        }
        assert_settled(&s, &mut a);

        // 1日を直した
        let (s, mut a) = weeks(false);
        let was = session(&a, DAYS[2]).clone();
        s.edit(|b| {
            b.tab("日程").put(3, S_DATE, serial("2027-02-20"));
            sort_dates(b, down);
        });
        let r = a.sync(&s);
        // 古い順だと、どの日も後ろへ動いて見えるので、延ばしたものとして読む（見分けられない）
        assert_eq!((counts(&r), told(&r).len()), if down { ((0, 1, 0), 1) } else { ((0, 3, 0), 0) }, "{:?}", r.sheet_edits);
        if down {
            assert_eq!(session(&a, "2027-02-20").id, was.id);
            assert_eq!(session(&a, "2027-02-20").replies, was.replies);
        }

        // 1日を消した
        let (s, mut a) = weeks(false);
        let mut left = a.schedule.clone();
        left.sessions.remove(1);
        s.edit(|b| {
            b.tab("日程").put(2, S_DATE, json!(""));
            sort_dates(b, down);
        });
        let r = a.sync(&s);
        assert_eq!((counts(&r), told(&r).len()), ((0, 0, 1), 1), "{:?}", r.sheet_edits);
        assert!(told(&r)[0].ends_with("\n消したもの: 2027/01/15"), "{:?}", told(&r));
        assert_eq!(a.schedule, left);
        assert_settled(&s, &mut a);
    }
}

/// 並べ替えた表で答えた出欠は、どの日のものか分からないので、取り込まずに中身を知らせる
#[test]
fn answers_on_a_sorted_table_are_reported() {
    let (s, mut a) = weeks(false);
    let before = a.schedule.clone();
    s.edit(|b| {
        sort_dates(b, true);
        b.tab("日程").put(1, ST, json!("△ 遅れる"));
        b.tab("日程").put(2, MT, json!("○"));
        b.tab("日程").put(2, S_MEMO, json!("会場変更"));
    });
    let r = a.sync(&s);
    assert_eq!(a.schedule, before);
    let end = "\n2027/2/5 21:00: ST △ 遅れる\n2027/1/29 21:00: メモ「会場変更」、MT ○";
    assert!(told(&r)[0].replace("/0", "/").ends_with(end), "{:?}", told(&r));
    assert_settled(&s, &mut a);
}

/// 日を直しただけのものは、並べ替えとみなさない
#[test]
fn moved_sessions_are_not_a_sort() {
    // 全部を1週ずつ、途中から1週ずつ延ばした
    for first in [0, 2] {
        let (s, mut a) = weeks(false);
        let ids: Vec<String> = a.schedule.sessions.iter().map(|x| x.id.clone()).collect();
        let late = [&DAYS[1..], &["2027-02-12"]].concat();
        s.edit(|b| (first..5).for_each(|i| b.tab("日程").put(i + 1, S_DATE, serial(late[i]))));
        let r = a.sync(&s);
        assert_eq!((counts(&r), told(&r).len()), ((0, 5 - first, 0), 0), "{:?}", r.sheet_edits);
        (first..5).for_each(|i| assert_eq!(session(&a, late[i]).id, ids[i]));
    }
    // 出欠を2日分書き間違えて、切り取って移した
    let (s, mut a) = weeks(false);
    s.edit(|b| {
        let t = b.tab("日程");
        for c in [MT, ST] {
            let (x, y) = (t.cells[1].get(c).cloned().unwrap_or_default(), t.cells[2].get(c).cloned().unwrap_or_default());
            t.put(1, c, y);
            t.put(2, c, x);
        }
    });
    let r = a.sync(&s);
    assert!(told(&r).is_empty() && counts(&r).1 > 0, "{:?}", r.sheet_edits);
}

/// ふつうの直しは、ほかの行と同じ値になっても、並べ替えとみなさない（直した値がそのまま入り、知らせない）
#[test]
fn ordinary_edits_are_not_taken_for_a_sort() {
    // 直すセル（行, 列, 値）と、変わる・消える練習日の数
    type Edit<'a> = (&'a str, Vec<(usize, usize, Value)>, (usize, usize));
    let day = |r: usize, d: &str| (r, S_DATE, serial(d));
    let answers = |v: [&str; 4]| v.iter().enumerate().map(|(i, v)| (i + 1, MT, json!(v))).collect::<Vec<_>>();
    let edits: Vec<Edit> = vec![
        ("1人の出欠を1行ずつずらす", answers(["", "○", "", "△"]), (4, 0)),
        ("○ と空を付け替える", answers(["", "○", "△", ""]), (3, 0)),
        ("休みの週をはさんで延ばす", vec![day(2, DAYS[2]), day(3, DAYS[3]), day(4, DAYS[4]), day(5, "2027-02-19")], (4, 0)),
        ("1日をやめて、前の日をそこへ延ばす", vec![day(1, DAYS[1]), (2, S_DATE, json!(""))], (1, 1)),
        ("1日をやめて、次の日をそこへ早める", vec![(1, S_DATE, json!("")), day(2, DAYS[0])], (1, 1)),
    ];
    for (what, cells, want) in edits {
        for vary in [false, true] {
            let (s, mut a) = weeks(vary);
            let ids: Vec<String> = a.schedule.sessions.iter().map(|x| x.id.clone()).collect();
            s.edit(|b| cells.iter().for_each(|(r, c, v)| b.tab("日程").put(*r, *c, v.clone())));
            let r = a.sync(&s);
            assert_eq!((counts(&r), told(&r).len()), ((0, want.0, want.1), 0), "{what} {vary} {:?}", r.sheet_edits);
            for (row, c, v) in &cells {
                let x = a.schedule.get(&ids[row - 1]);
                match (*c == MT, x) {
                    (true, Some(x)) => assert_eq!(json!(x.replies.get("MT").map(reply_text).unwrap_or_default()), *v, "{what}"),
                    (false, Some(x)) => assert_eq!(serial(&x.date), *v, "{what}"),
                    (_, None) => assert_eq!(*v, "", "{what}"),
                }
            }
        }
    }
    // 日付を消して、下の行に同じ日で書き直す
    let (s, mut a) = weeks(false);
    s.edit(|b| {
        let t = b.tab("日程");
        t.put(2, S_DATE, json!(""));
        let r = t.below();
        t.put(r, S_DATE, serial(DAYS[1]));
        t.put(r, S_START, json!("19:00"));
        t.put(r, ST, json!("○"));
    });
    let r = a.sync(&s);
    assert_eq!((counts(&r), told(&r).len()), ((1, 0, 1), 0), "{:?}", r.sheet_edits);
    assert_eq!((session(&a, DAYS[1]).start.as_str(), session(&a, DAYS[1]).replies.len()), ("19:00", 1));
}

/// 並べ替えと一緒に直した・足した・消したコメントは、それぞれのコメントのものになる
#[test]
fn comments_edited_with_the_sort_are_read() {
    for (from, to) in [(C_TIME, C_AUTHOR), (C_BODY, C_BODY + 1), (C_MEMBER, C_AUTHOR)] {
        for down in [true, false] {
            let (s, mut a) = talk();
            let find = |a: &App, body: &str| a.plan.comments.iter().find(|c| c.body == body).cloned();
            let (edited, kept) = (find(&a, "了解").unwrap(), find(&a, "あとにずらす"));
            s.edit(|b| {
                let r = row_of(b, "コメント", "了解");
                b.tab("コメント").put(r, C_BODY, json!("了解です"));
                sort_visible(b, "コメント", 1..7, from..to, C_BODY, down);
            });
            let r = a.sync(&s);
            assert_eq!((counts(&r), told(&r).len()), ((0, 1, 0), 1), "{from}..{to} {:?}", r.sheet_edits);
            let now = find(&a, "了解です").unwrap();
            assert_eq!((now.id, now.author, now.target), (edited.id, edited.author, edited.target));
            assert_eq!(find(&a, "あとにずらす"), kept);

            s.edit(|b| {
                let r = row_of(b, "コメント", "了解です");
                b.tab("コメント").put(r, C_BODY, json!(""));
                b.tab("コメント").type_row(0, &[(C_TIME, "0:50"), (C_MEMBER, "MT"), (C_BODY, "新しい"), (C_AUTHOR, "H2")]);
                sort_visible(b, "コメント", 1..8, C_TIME..C_AUTHOR, C_TIME, down);
            });
            let before = a.plan.comments.len();
            a.sync(&s);
            assert_eq!(find(&a, "あとにずらす"), kept);
            assert_eq!(find(&a, "北で受ける").unwrap().author, "D1");
            assert!(a.plan.comments.len() <= before);
        }
    }
}

/// 並べ替えた表の「返信」の欄に書いたものは、どのコメントへのものか分からないので、中身を知らせる
#[test]
fn a_reply_on_a_sorted_table_is_reported() {
    let (s, mut a) = talk();
    let before = a.plan.to_json();
    s.edit(|b| {
        sort_visible(b, "コメント", 1..7, C_TIME..C_AUTHOR, C_BODY, true);
        let r = row_of(b, "コメント", "了解");
        b.tab("コメント").put(r, C_REPLY, json!("ありがとう"));
    });
    let r = a.sync(&s);
    assert_eq!(a.plan.to_json(), before);
    assert!(told(&r)[0].ends_with("\n0:55 ST「了解」: 返信「ありがとう」"), "{:?}", told(&r));
    assert_settled(&s, &mut a);
}

/// 2つのコメントの時刻だけを入れ替えたのは、直したもの
#[test]
fn swapping_two_times_is_an_edit() {
    let (s, mut a) = talk();
    s.edit(|b| {
        let (x, y) = (row_of(b, "コメント", "ここで使う"), row_of(b, "コメント", "足りないかも"));
        let t = b.tab("コメント");
        let (vx, vy) = (t.cells[x][C_TIME].clone(), t.cells[y][C_TIME].clone());
        t.put(x, C_TIME, vy);
        t.put(y, C_TIME, vx);
    });
    let r = a.sync(&s);
    assert_eq!((counts(&r), told(&r).len()), ((0, 2, 0), 0), "{:?}", r.sheet_edits);
}
