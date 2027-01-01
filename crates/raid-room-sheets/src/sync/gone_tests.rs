//! 行や列がなくなるとき、アプリが書く欄に書かれたときに、人の書いたものが知らせなしに消えないことを確かめる
//! （docs/specs/sheet-sync.md の 5.6・5.8）。

use raid_room_core::{Attend, DamageType, Reply};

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

/// タブのどこか（セルかセルのメモ。隠し列の「書き出したときの値」は除く）に、その文字がある数
fn count(s: &FakeSheets, tab: &str, text: &str) -> usize {
    let mut b = s.book();
    let t = b.tab(tab);
    let cells = t.cells.iter().flatten().filter(|v| cell_text(v).contains(text) && !cell_text(v).starts_with('{')).count();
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
        assert!(all.contains("消えた行から移しました"), "{in_app} {all}");
        assert!(all.contains("F12・AM12: "), "1つにまとめる: {all}");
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

/// 「日程」に人が足した列は、出欠として読めなくても、アプリの列にしない（式・時刻・同じ見出しの列）
#[test]
fn own_columns_of_the_schedule_stay_as_they_are() {
    let (s, mut a, _) = start();
    let mut first = 0;
    let own = [("集合", json!(0.8541666666666666)), ("費用", json!("=100*3")), ("備考", json!("会場予約")), ("備考", json!("駐車場"))];
    s.edit(|b| {
        first = own_column(b, "日程");
        (1..own.len()).for_each(|_| {
            own_column(b, "日程");
        });
        let t = b.tab("日程");
        for (i, (head, v)) in own.iter().enumerate() {
            t.put(0, first + i, json!(head));
            t.put(1, first + i, v.clone());
        }
        // 日付のない行にも
        t.put(4, first + 1, json!("未定"));
    });
    for i in 0..3 {
        let all = told(&a.sync(&s));
        assert!(!all.contains("移しました") && !all.contains("消えた列"), "{i} {all}");
        let mut b = s.book();
        let t = b.tab("日程");
        for (n, (head, v)) in own.iter().enumerate() {
            assert_eq!((&t.cells[0][first + n], &t.cells[1][first + n]), (&json!(head), v), "{i}");
        }
        for text in ["会場予約", "駐車場", "未定"] {
            assert_eq!(count(&s, "日程", text), 1, "{i} {text}");
        }
    }
    // 練習日を消しても、自分の列に書いたものは残る
    let id = a.schedule.sessions[0].id.clone();
    a.schedule.remove(&id);
    for _ in 0..2 {
        a.sync(&s);
        for text in ["=100*3", "会場予約", "駐車場"] {
            assert_eq!(count(&s, "日程", text), 1, "{text}");
        }
    }
}

/// 人の列を写して同じ見出しが2つあっても、両方の値が残り、行は増えない
#[test]
fn two_columns_of_the_same_member_both_stay() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let c = col(b, "日程", 0, "ST");
        let new = own_column(b, "日程");
        let t = b.tab("日程");
        t.put(1, c, json!("たぶん"));
        t.put(0, new, json!("ST"));
        t.put(1, new, json!("やめる"));
    });
    for i in 0..3 {
        a.sync(&s);
        let b = s.book();
        let cells = &b.tabs.iter().find(|t| t.title == "日程").unwrap().cells;
        for text in ["たぶん", "やめる"] {
            assert_eq!(cells.iter().flatten().filter(|v| *v == text).count(), 1, "{i} {text}");
        }
    }
}

/// 一部の列だけの並べ替えと、攻撃の削除が重なっても、「元の行」は書いた攻撃のもの
#[test]
fn the_row_told_is_right_after_a_partial_sort() {
    let (s, mut a, _) = start();
    for (n, t) in [("い", 80.0), ("う", 100.0), ("え", 120.0), ("お", 140.0)] {
        a.plan.add_event(n, t, DamageType::Magic);
    }
    a.sync(&s);
    let all = ["全体攻撃", "強攻撃", "い", "う", "え", "お"];
    s.edit(|b| {
        for n in all {
            let r = attack_row(b, n);
            b.tab("1層").dress(r, COL_NAME, json!({ "note": format!("メモ{n}。") }));
        }
        let below = b.tab("1層").below();
        super::people_tests::sort_visible(b, "1層", HEADER_ROWS..below, crate::layout::COL_PHASE..COL_MITIGATION + 1, COL_NAME, true);
    });
    let gone = [("い", "1:20"), ("お", "2:20"), ("強攻撃", "1:00")];
    a.plan.events.retain(|e| gone.iter().all(|g| g.0 != e.name));
    a.sync(&s);
    let b = s.book();
    let paints = &b.tabs.iter().find(|t| t.title == "1層").unwrap().paints;
    for n in all {
        let notes: Vec<String> = paints.iter().flatten().filter_map(|p| p.by_people().cell()["note"].as_str().map(String::from)).collect();
        let note = notes.iter().find(|x| x.contains(&format!("メモ{n}。"))).unwrap();
        match gone.iter().find(|g| g.0 == n) {
            Some((_, time)) => assert!(note.contains(&format!("元の行: {time}「{n}」")), "{note}"),
            None => assert!(!note.contains("元の行"), "{note}"),
        }
    }
}

/// 見えている列だけを並べ替えてから消した練習日も、その日の中身を知らせる
#[test]
fn a_day_deleted_after_a_sort_is_told_with_its_own_contents() {
    // 全部の見えている列 / 日付だけ
    for cols in [S_DATE..10, S_DATE..S_DATE + 1] {
        let (s, mut a, mut b) = start();
        a.schedule.sessions[0].memo = "メモ一".into();
        for (d, m) in [("2027-01-15", "メモ二"), ("2027-01-22", "メモ三")] {
            let id = a.schedule.add(d, "21:00", "24:00", "a");
            a.schedule.get_mut(&id).unwrap().memo = m.into();
        }
        a.sync(&s);
        b.sync(&s);
        let whole = cols.len() > 1;
        s.edit(|x| {
            super::people_tests::sort_visible(x, "日程", 1..4, cols.clone(), S_DATE, true);
            if whole {
                x.tab("日程").put(1, S_DATE, json!(""));
            }
        });
        if !whole {
            let id = a.schedule.sessions[2].id.clone();
            a.schedule.remove(&id);
            a.sync(&s);
        }
        let all = told(&b.sync(&s));
        assert!(all.contains("日程: 消された練習日") && all.contains("1/22（金）") && all.contains("メモ「メモ三」"), "{whole} {all}");
        assert!(!all.contains("メモ一") && !all.contains("メモ二"), "{whole} {all}");
    }
}

/// なくなる列の見出しのメモと、「ダメージ」に書いた式も、知らせなしに消えない
#[test]
fn header_notes_and_typed_formulas_are_told() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        let c = col(b, "1層", KEY_ROW, "m2|reprisal");
        let t = b.tab("1層");
        t.put(r, COL_DAMAGE, json!("=100000*1.2"));
        t.dress(VISIBLE_HEADER_ROWS - 1, c, json!({ "note": "見出しのメモ" }));
    });
    let m2 = a.plan.members[1].id.clone();
    a.plan.remove_member(&m2);
    let all = told(&a.sync(&s));
    assert!(all.contains("見出しのメモ"), "{all}");
    assert_eq!(count(&s, "1層", "書かれていた「=100000*1.2」"), 1, "{all}");
    assert_eq!(told(&a.sync(&s)), "");
}

/// シートで答えを読めない字に書き換えたら、前の答えは残さない（全員そろう日に見えるため）。
/// 書いた字は残り、あとからアプリで答えれば、その答えになる
#[test]
fn an_answer_overwritten_with_unreadable_text_is_gone() {
    // 部屋のメンバーと、答えにだけ出てくる助っ人
    for who in ["ST", "助っ人"] {
        let (s, mut a, mut b) = start();
        let id = a.schedule.sessions[0].id.clone();
        let answer = |x: &mut super::race_tests::App, r: Attend| {
            x.schedule.get_mut(&id).unwrap().replies.insert(who.into(), Reply { status: r, note: String::new() });
        };
        let of = |x: &super::race_tests::App| x.schedule.get(&id).unwrap().replies.get(who).map(|r| r.status);
        answer(&mut a, Attend::Yes);
        a.sync(&s);
        b.sync(&s);
        s.edit(|x| {
            let c = col(x, "日程", 0, who);
            x.tab("日程").put(1, c, json!("むり"));
        });
        for _ in 0..3 {
            for app in [&mut a, &mut b] {
                let all = told(&app.sync(&s));
                assert_eq!(of(app), None, "{who}");
                assert!(all.contains("むり") && all.contains("まだ答えていない"), "{who} {all}");
                let mut x = s.book();
                let c = col(&mut x, "日程", 0, who);
                assert_eq!(x.tab("日程").cells[1][c], "むり", "{who}");
            }
        }
        // アプリで答えると、次の同期でも消えない
        answer(&mut b, Attend::No);
        let all = told(&b.sync(&s));
        assert!(all.contains("むり") && all.contains("「×」にしました"), "{who} {all}");
        for app in [&mut a, &mut b] {
            let all = told(&app.sync(&s));
            assert_eq!((of(app), all.as_str()), (Some(Attend::No), ""), "{who}");
        }
        assert_eq!(count(&s, "日程", "むり"), 0);
        let mut x = s.book();
        let c = col(&mut x, "日程", 0, who);
        assert_eq!(x.tab("日程").cells[1][c], "×");
        assert_eq!(count(&s, "日程", "出欠が読めない"), 0, "理由のメモも消える");
    }
}

/// 同期の前に、アプリでも答えていたら、シートに書かれた字を残して、まだ答えていないことにする。
/// それを見てからアプリで答え直せば、その答えになる。同じ同期で名前が変わっても同じ
#[test]
fn unreadable_text_wins_over_an_unsynced_app_answer() {
    for (before, new) in [(None, "ST"), (Some(Attend::Yes), "ST"), (Some(Attend::Yes), "サブ")] {
        let (s, mut a, _) = start();
        let id = a.schedule.sessions[0].id.clone();
        a.schedule.set_reply(&id, "ST", before);
        a.sync(&s);
        let rename = |x: &mut Book, to: &str| {
            let r = row_of(x, "メンバー", "ST");
            x.tab("メンバー").put(r, R_NAME, json!(to));
        };
        s.edit(|x| {
            let c = col(x, "日程", 0, "ST");
            x.tab("日程").put(1, c, json!("むり"));
            rename(x, new);
        });
        a.schedule.set_reply(&id, "ST", Some(Attend::Maybe));
        let all = told(&a.sync(&s));
        assert!(all.contains("「むり」が読めないので、まだ答えていない") && all.contains("アプリの「△」は入れていません"), "{all}");
        assert!(!all.contains("消されました"), "{all}");
        // 答えの控えに混ぜると、前の版のアプリが「変わっていない」と読んで、字を消してしまう
        let snap = s.book().tab("日程").cells[1][S_SNAP].as_str().unwrap().to_string();
        let snap: crate::schedule_view::SessionSnap = serde_json::from_str(&snap).unwrap();
        assert!(snap.replies.is_empty() && snap.unread[new] == "むり", "{snap:?}");
        assert!(a.schedule.get(&id).unwrap().replies.is_empty());
        assert_eq!(count(&s, "日程", "むり"), 1);
        a.schedule.set_reply(&id, new, Some(Attend::No));
        assert!(told(&a.sync(&s)).contains("アプリで答えた「×」にしました"));
        for _ in 0..2 {
            assert_eq!(told(&a.sync(&s)), "");
            assert_eq!(a.schedule.get(&id).unwrap().replies[new].status, Attend::No);
        }
    }
}

/// 読めない字を残したまま、同じ同期で名前を変えてアプリで答えても、答えは消えない
#[test]
fn an_answer_survives_a_rename_over_unreadable_text() {
    let (s, mut a, _) = start();
    let id = a.schedule.sessions[0].id.clone();
    s.edit(|x| {
        let c = col(x, "日程", 0, "ST");
        x.tab("日程").put(1, c, json!("むり"));
    });
    a.sync(&s);
    s.edit(|x| {
        let r = row_of(x, "メンバー", "ST");
        x.tab("メンバー").put(r, R_NAME, json!("サブ"));
    });
    a.schedule.set_reply(&id, "ST", Some(Attend::No));
    for _ in 0..3 {
        a.sync(&s);
        assert_eq!(a.schedule.get(&id).unwrap().replies["サブ"].status, Attend::No);
        assert_eq!(count(&s, "日程", "むり"), 0);
    }
}
