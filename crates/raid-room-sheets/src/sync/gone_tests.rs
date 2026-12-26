//! 行や列がなくなるとき、アプリが書く欄に書かれたときに、人の書いたものが知らせなしに消えないことを確かめる
//! （docs/specs/sheet-sync.md の 5.6・5.8）。

use raid_room_core::DamageType;

use super::fake::{Book, FakeSheets};
use super::people_tests::{mine, row_of};
use super::race_tests::{assert_settled, attack_row, rename_attack, start};
use super::*;
use crate::layout::{COL_DAMAGE, COL_TAG, COL_TIME};
use crate::roster::R_NAME;
use crate::schedule_view::{S_DATE, S_MEMO};

/// 知らせの全部
fn told(r: &SyncReport) -> String {
    let e = &r.sheet_edits;
    [r.notes.clone(), notice_texts(&e.warnings), notice_texts(&e.notes)].concat().join("\n")
}

/// タブのどこか（セルかセルのメモ）に、その文字がある数
fn count(s: &FakeSheets, tab: &str, text: &str) -> usize {
    let mut b = s.book();
    let t = b.tab(tab);
    let cells = t.cells.iter().flatten().filter(|v| cell_text(v).contains(text)).count();
    let notes = t.paints.iter().flatten().filter(|p| p.by_people().cell()["note"].as_str().is_some_and(|n| n.contains(text))).count();
    cells + notes
}

fn cell_text(v: &Value) -> String {
    crate::layout::cell_str(v)
}

fn col(b: &mut Book, tab: &str, row: usize, key: &str) -> usize {
    b.tab(tab).cells[row].iter().position(|v| v == key).unwrap()
}

/// 途中に人の列を足す（軽減表の右端）。列の番号
fn own_column(b: &mut Book, tab: &str) -> usize {
    let t = b.tab(tab);
    let end = t.cells.iter().map(Vec::len).max().unwrap();
    t.resize(true, false, end, end + 1).unwrap();
    end
}

/// U75: アプリが書く欄に書いたものは、セルのメモに移して知らせる。表の下なら、そのまま残す
#[test]
fn text_in_the_apps_columns_is_not_lost() {
    let (s, mut a, _) = start();
    let mut below = 0;
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        let t = b.tab("1層");
        t.put(r, COL_DAMAGE, json!("約12万"));
        t.put(r, COL_MITIGATION, json!("最低15%"));
        let r = attack_row(b, "強攻撃");
        b.tab("1層").put(r, COL_DAMAGE, json!(98765));
        let r = row_of(b, "1層", crate::layout::PREPULL_LABEL);
        b.tab("1層").put(r, COL_TAG, json!("全体"));
        let t = b.tab("1層");
        below = t.below() + 2;
        t.put(below, COL_DAMAGE, json!("下の欄"));
        let t = b.tab("日程");
        t.put(1, S_COUNT, json!("7人いれば"));
        t.put(1, S_WEEKDAY, json!("祝日"));
        t.put(5, S_COUNT, json!("下の人数"));
    });
    let r = a.sync(&s);
    let all = told(&r);
    for (tab, text) in [("1層", "約12万"), ("1層", "最低15%"), ("1層", "98765"), ("日程", "7人いれば"), ("日程", "祝日")] {
        assert_eq!(count(&s, tab, text), 1, "{text}\n{all}");
    }
    assert!(all.contains("J11・J12・K11・I10: アプリが書く欄"), "{all}");
    assert!(all.contains("日程の D2・日程の H2: アプリが書く欄"), "{all}");
    assert_eq!(count(&s, "1層", "書かれていた「全体」"), 1, "{all}");
    let mut b = s.book();
    let r = attack_row(&mut b, "全体攻撃");
    assert!(mine(&mut b, "1層", r, COL_DAMAGE)["note"].as_str().unwrap().contains("約12万"));
    for t in [90.0, 5.0] {
        assert_eq!(b.tab("1層").cells.iter().filter(|r| r.get(COL_DAMAGE).is_some_and(|v| v == "下の欄")).count(), 1);
        assert_eq!(b.tab("日程").cells.iter().filter(|r| r.get(S_COUNT).is_some_and(|v| v == "下の人数")).count(), 1);
        a.plan.add_event("足す攻撃", t, DamageType::Magic);
        assert_eq!(told(&a.sync(&s)), "", "2回は知らせない");
        b = s.book();
    }
    assert_settled(&s, &mut a);
}

/// アプリの書いたダメージは、人が書いたものとまちがえない（並べ替え・コピー・人の足した攻撃でも）
#[test]
fn numbers_the_app_wrote_are_not_taken_for_peoples() {
    let (s, mut a, _) = start();
    a.plan.events.iter_mut().zip([111_000, 222_000]).for_each(|(e, d)| e.max_damage = Some(d));
    a.sync(&s);
    let ids: Vec<String> = a.plan.events.iter().map(|e| e.id.clone()).collect();
    a.plan.event_mut(&ids[0]).unwrap().max_damage = Some(333_000);
    a.plan.event_mut(&ids[1]).unwrap().time = 5.0;
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        super::people_tests::copy_row(b, "1層", r, r + 1);
        b.tab("1層").put(r + 1, COL_TIME, json!(200.0 / 1440.0));
    });
    assert_eq!(told(&a.sync(&s)), "");
    assert_eq!(count(&s, "1層", "書かれていた"), 0);
    assert_settled(&s, &mut a);
}

/// U48・U94: 攻撃の行がなくなっても、セルのメモと自分の列に書いたものは、何の行のものかと一緒に残る
#[test]
fn what_was_on_a_deleted_attack_says_where_it_was() {
    // アプリで消す / シートで名前を消す
    for in_app in [true, false] {
        let (s, mut a, _) = start();
        s.edit(|b| {
            let r = attack_row(b, "強攻撃");
            let c = own_column(b, "1層");
            let t = b.tab("1層");
            t.put(r, c, json!("要確認"));
            t.dress(r, COL_NAME, json!({ "note": "ここは無敵" }));
        });
        a.sync(&s);
        let id = a.plan.events.iter().find(|e| e.name == "強攻撃").unwrap().id.clone();
        if in_app {
            a.plan.remove_event(&id);
        } else {
            s.edit(|b| rename_attack(b, "強攻撃", ""));
        }
        let all = told(&a.sync(&s));
        assert!(all.contains("1:00「強攻撃」"), "{in_app} {all}");
        for t in [90.0, 5.0] {
            let mut b = s.book();
            for text in ["要確認", "ここは無敵"] {
                assert_eq!(count(&s, "1層", text), 1, "{in_app} {text}");
            }
            let r = row_of(&mut b, "1層", "要確認");
            let notes: String =
                (0..200).filter_map(|c| mine(&mut b, "1層", r, c)["note"].as_str().map(String::from)).collect::<Vec<_>>().join("|");
            assert_eq!(notes.matches("1:00「強攻撃」").count(), 2, "{in_app} {notes}");
            a.plan.add_event("足す攻撃", t, DamageType::Magic);
            assert_eq!(told(&a.sync(&s)), "");
        }
    }
}

/// U47: 読めない値のある時刻だけの行が、ほかの読めない値の行とまとまっても、両方残る
#[test]
fn unreadable_values_of_merged_rows_both_stay() {
    let (s, mut a, _) = start();
    a.plan.events.iter_mut().for_each(|e| e.raidwide = true);
    a.plan.add_placement("m1", "rampart", 25.0);
    a.plan.add_placement("m2", "rampart", 33.0);
    a.sync(&s);
    s.edit(|b| {
        let c = col(b, "1層", KEY_ROW, "m2|reprisal");
        let at = |b: &mut Book, id: &str| b.tab("1層").cells.iter().position(|r| r.first().is_some_and(|v| v == id)).unwrap();
        let (x, y) = (at(b, "t:25"), at(b, "t:33"));
        let t = b.tab("1層");
        t.put(x, c, json!("たぶん"));
        t.put(y, c, json!("やめる"));
        t.put(x, COL_TIME, json!(33.0 / 1440.0));
    });
    for _ in 0..3 {
        a.sync(&s);
        for text in ["たぶん", "やめる"] {
            assert_eq!(count(&s, "1層", text), 1, "{text}");
        }
    }
}

/// U46: 読めない値のある練習日を、アプリで消した
#[test]
fn unreadable_answers_of_a_deleted_day_stay() {
    let (s, mut a, _) = start();
    a.schedule.add("2027-01-15", "21:00", "24:00", "a");
    a.sync(&s);
    s.edit(|b| {
        let c = col(b, "日程", 0, "ST");
        b.tab("日程").put(1, c, json!("たぶん"));
        b.tab("日程").dress(1, S_MEMO, json!({ "note": "会場" }));
    });
    let id = a.schedule.sessions[0].id.clone();
    a.schedule.remove(&id);
    for _ in 0..3 {
        a.sync(&s);
        assert_eq!(count(&s, "日程", "たぶん"), 1);
        assert_eq!(count(&s, "日程", "会場"), 1);
        assert_eq!(a.schedule.sessions.len(), 1);
    }
}

/// U46: 読めない値のある列の人が、名前を変えた・部屋から外れた
#[test]
fn unreadable_answers_follow_a_renamed_member() {
    for new in ["サブ", ""] {
        let (s, mut a, _) = start();
        s.edit(|b| {
            let c = col(b, "日程", 0, "ST");
            b.tab("日程").put(1, c, json!("たぶん"));
            b.tab("日程").dress(1, c, json!({ "note": "電話で確認" }));
            // 日付のない、書きかけの行にも
            b.tab("日程").put(4, c, json!("○"));
            let r = row_of(b, "メンバー", "ST");
            b.tab("メンバー").put(r, R_NAME, json!(new));
        });
        for _ in 0..3 {
            a.sync(&s);
            assert_eq!(count(&s, "日程", "たぶん"), 1, "{new}");
            assert_eq!(count(&s, "日程", "電話で確認"), 1, "{new}");
            let mut b = s.book();
            let r = row_of(&mut b, "日程", "たぶん");
            let c = b.tab("日程").cells[r].iter().position(|v| v == "たぶん").unwrap();
            assert_eq!(b.tab("日程").cells[0][c], if new.is_empty() { "ST" } else { new });
            assert_eq!(b.tab("日程").cells.iter().filter(|x| x.get(c).is_some_and(|v| v == "○")).count(), 1, "{new}");
        }
    }
}

/// U202: シートで練習日を消すと、その日の出欠とメモを、消した人にも、ほかの人にも知らせる
#[test]
fn a_deleted_day_is_told_with_its_answers() {
    for whole_row in [false, true] {
        let (s, mut a, mut b) = start();
        s.edit(|x| {
            let c = col(x, "日程", 0, "ST");
            x.tab("日程").put(1, c, json!("△ 30分遅れ"));
            x.tab("日程").put(1, S_MEMO, json!("2層から"));
        });
        a.sync(&s);
        b.sync(&s);
        s.edit(|x| {
            if whole_row {
                x.tab("日程").resize(false, true, 1, 2).unwrap();
            } else {
                x.tab("日程").put(1, S_DATE, json!(""));
            }
        });
        for app in [&mut a, &mut b] {
            let all = told(&app.sync(&s));
            assert!(["1/8（金）", "ST △ 30分遅れ", "2層から"].iter().all(|t| all.contains(t)), "{whole_row} {all}");
            assert!(app.schedule.sessions.is_empty());
        }
        assert_eq!(told(&a.sync(&s)), "");
    }
}

/// 外れた人の列にあったもの（読めない値、セルのメモ、残した行のチェック）は、中身を知らせる
#[test]
fn what_was_in_a_dropped_column_is_told() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let c = col(b, "1層", KEY_ROW, "m2|war_damnation");
        let odd = col(b, "1層", KEY_ROW, "m2|reprisal");
        let r = attack_row(b, "全体攻撃");
        let t = b.tab("1層");
        t.put(r, odd, json!("たぶん"));
        t.dress(r, c, json!({ "note": "相談中" }));
        let below = t.below();
        t.put(below, COL_TIME, json!("あとで"));
        t.put(below, c, json!(true));
    });
    a.sync(&s);
    let m2 = a.plan.members[1].id.clone();
    a.plan.remove_member(&m2);
    let all = told(&a.sync(&s));
    for text in ["たぶん", "相談中", "ダムネーション"] {
        assert!(all.contains(text), "{text}\n{all}");
    }
    assert!(!told(&a.sync(&s)).contains("たぶん"));
}

/// U39: 途中に入れた自分の列が右端へ移ったことを知らせる
#[test]
fn a_column_moved_to_the_end_is_told() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        let t = b.tab("1層");
        t.resize(true, false, COL_NAME + 1, COL_NAME + 2).unwrap();
        t.put(0, COL_NAME + 1, json!("相談"));
        t.put(r, COL_NAME + 1, json!("要確認"));
    });
    assert!(told(&a.sync(&s)).contains("「相談」"));
    assert_eq!(count(&s, "1層", "要確認"), 1);
    assert_eq!(told(&a.sync(&s)), "");
    assert_settled(&s, &mut a);
}

/// U167: 写しただけの練習日の行は、何度同期しても元の日付が分かる
#[test]
fn a_copied_day_keeps_its_date_in_the_reason() {
    let (s, mut a, _) = start();
    s.edit(|b| super::people_tests::copy_row(b, "日程", 1, 2));
    for i in 0..3 {
        a.sync(&s);
        let b = s.book();
        let notes: String = b.tabs.iter().find(|t| t.title == "日程").unwrap().paints[1..]
            .iter()
            .flatten()
            .filter_map(|p| p.cell()["note"].as_str().map(String::from))
            .collect();
        assert!(notes.contains("元の日付 2027"), "{i} {notes}");
    }
}
