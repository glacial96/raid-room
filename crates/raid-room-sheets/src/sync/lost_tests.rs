//! 評価で見つかった、書いたものが知らせなしに消える場面（2026-12-24）を、二度と起こさないためのテスト
//! （docs/specs/sheet-sync.md の 5.4・5.6・5.7）。

use raid_room_core::DamageType;

use super::fake::{Book, FakeSheets};
use super::people_tests::{YELLOW, attacks, bg, copy_row, mine, row_of};
use super::race_tests::{assert_settled, attack_row, start};
use super::*;
use crate::layout::{COL_TAG, COL_TIME};
use crate::member_view::M_NAME;
use crate::schedule_view::S_DATE;

/// 練習日・攻撃・枠の行をコピーして上に貼り、写しの日付などを直し、下の元の行でも別のところを直した。元のものは残る
#[test]
fn the_original_row_is_edited_together_with_its_copy() {
    let (s, mut a, _) = start();
    let day = a.schedule.sessions[0].id.clone();
    let attack = a.plan.events[0].id.clone();
    s.edit(|b| {
        copy_row(b, "日程", 1, 1);
        let t = b.tab("日程");
        t.put(1, S_DATE, json!(raid_room_core::schedule::serial_from_date("2027-01-15").unwrap()));
        let c = t.cells[0].iter().position(|v| v == "ST").unwrap();
        t.put(2, c, json!("○"));
        let r = attack_row(b, "全体攻撃");
        copy_row(b, "軽減表", r, r);
        b.tab("軽減表").put(r, COL_TIME, json!(200.0 / 1440.0));
        b.tab("軽減表").put(r + 1, COL_TAG, json!("全体"));
        copy_row(b, "メンバー", 1, 1);
        b.tab("メンバー").put(1, M_NAME, json!("助っ人"));
        b.tab("メンバー").put(2, M_NAME + 1, json!("暗黒騎士"));
    });
    let r = a.sync(&s);
    assert!(r.sheet_edits.warnings.is_empty(), "{:?}", r.sheet_edits.warnings);
    let days: Vec<_> = a.schedule.sessions.iter().map(|x| (x.date.as_str(), x.replies.contains_key("ST"))).collect();
    assert_eq!(days, [("2027-01-08", true), ("2027-01-15", false)]);
    assert_eq!(a.schedule.sessions[0].id, day);
    let e = a.plan.event(&attack).unwrap();
    assert_eq!((e.time, e.raidwide), (20.0, true));
    assert!(attacks(&a.plan).contains(&("全体攻撃", 200.0)));
    let m1 = a.plan.member("m1").unwrap();
    assert_eq!((m1.name.as_str(), m1.job.as_str()), ("MT", "DRK"));
    assert!(a.plan.placements.iter().any(|p| p.member_id == "m1" && p.time == 19.0), "元の枠のスキル");
    assert_settled(&s, &mut a);
}

/// 同じ時刻・同じ名前の攻撃を2行に打つと、2つ目は足さずに、残して知らせる
#[test]
fn the_same_attack_typed_twice_is_reported() {
    for t in [0.0, 120.0] {
        let (s, mut a, _) = start();
        s.edit(|b| {
            let r = b.tab("軽減表").below();
            for k in 0..2 {
                b.tab("軽減表").put(r + k, COL_NAME, json!("連続攻撃"));
                b.tab("軽減表").put(r + k, COL_TIME, json!(t / 1440.0));
            }
        });
        for _ in 0..2 {
            let r = a.sync(&s);
            assert_eq!(r.sheet_edits.kept.len(), 1, "{:?}", r.sheet_edits);
            assert_eq!(a.plan.events.iter().filter(|e| e.name == "連続攻撃" && e.time == t).count(), 1);
            let shown = s.book().tab("軽減表").cells.iter().filter(|r| r.iter().any(|v| v == "連続攻撃")).count();
            assert_eq!(shown, 2, "書いた行は残っている");
        }
    }
}

/// 時刻だけの行・戦闘前の行の時間を直すと、その行のスキルが動く。読めない時間は残して知らせる
#[test]
fn times_of_rows_without_an_attack_can_be_edited() {
    let (s, mut a, _) = start();
    // 全体攻撃にかからないスキルは、時刻だけの行になる
    a.plan.events.iter_mut().for_each(|e| e.raidwide = true);
    for t in [-3.0, 25.0, 57.0, 59.0] {
        a.plan.add_placement("m1", "rampart", t);
    }
    a.sync(&s);
    let times = |p: &Plan| {
        let mut v: Vec<f32> = p.placements.iter().filter(|p| p.skill_id == "rampart").map(|p| p.time).collect();
        v.sort_by(f32::total_cmp);
        v
    };
    let ids: Vec<String> = a.plan.placements.iter().map(|p| p.id.clone()).collect();
    s.edit(|b| {
        let (free, pre) = (row_of(b, "軽減表", crate::layout::FREE_LABEL), row_of(b, "軽減表", crate::layout::PREPULL_LABEL));
        b.tab("軽減表").put(free, COL_TIME, json!(250.0 / 1440.0));
        b.tab("軽減表").put(pre, COL_TIME, json!("-0:08"));
    });
    let r = a.sync(&s);
    assert_eq!((times(&a.plan).len(), r.sheet_edits.changed), (4, 2));
    assert!(times(&a.plan).contains(&250.0) && times(&a.plan).contains(&-8.0), "{:?}", times(&a.plan));
    assert!(ids.iter().all(|i| a.plan.placement(i).is_some()), "同じスキルが動く");
    assert_settled(&s, &mut a);
    let before = times(&a.plan);
    s.edit(|b| {
        let pre = row_of(b, "軽減表", crate::layout::PREPULL_LABEL);
        b.tab("軽減表").put(pre, COL_TIME, json!("開幕前"));
    });
    let r = a.sync(&s);
    assert_eq!((times(&a.plan), r.sheet_edits.kept.len(), r.sheet_edits.warnings.len()), (before, 1, 1));
    // スキルのない戦闘前の行は、時間だけを直しても残らないので知らせる
    let (s, mut a, _) = start();
    s.edit(|b| {
        let pre = row_of(b, "軽減表", crate::layout::PREPULL_LABEL);
        b.tab("軽減表").put(pre, COL_TIME, json!("-0:08"));
    });
    assert_eq!(a.sync(&s).sheet_edits.warnings.len(), 1);
}

/// 見出しのない列に書いた式と、途中に足した行の、人の列にだけ書いたものは消えない
#[test]
fn formulas_and_rows_only_in_peoples_columns_are_kept() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let t = b.tab("軽減表");
        // 表の途中の、見出しのない列に式だけ
        t.resize(true, false, COL_NAME + 1, COL_NAME + 2).unwrap();
        t.put(HEADER_ROWS + 1, COL_NAME + 1, json!("=1+1"));
        let end = t.cells[KEY_ROW].len();
        t.resize(true, false, end, end + 1).unwrap();
        t.put(0, end, json!("相談"));
        for (tab, r) in [("軽減表", HEADER_ROWS + 2), ("コメント", 1)] {
            let t = b.tab(tab);
            let c = t.cells.iter().map(Vec::len).max().unwrap() - usize::from(tab == "軽減表");
            if tab != "軽減表" {
                t.resize(true, false, c, c + 1).unwrap();
            }
            t.resize(true, true, r, r + 1).unwrap();
            t.put(r, c, json!("ここで集合"));
            t.dress(r, c, bg(YELLOW));
        }
        // 書きかけの行にも
        let t = b.tab("軽減表");
        t.resize(true, true, HEADER_ROWS + 1, HEADER_ROWS + 2).unwrap();
        t.put(HEADER_ROWS + 1, COL_NAME, json!("時間はあとで"));
        t.put(HEADER_ROWS + 1, end, json!("要確認"));
    });
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "アプリのメモ");
    for t in [90.0, 5.0, 300.0] {
        a.sync(&s);
        let mut b = s.book();
        let count = |b: &mut Book, tab: &str, text: &str| b.tab(tab).cells.iter().flatten().filter(|v| *v == text).count();
        for (tab, text) in [("軽減表", "=1+1"), ("軽減表", "ここで集合"), ("コメント", "ここで集合"), ("軽減表", "要確認")]
        {
            assert_eq!(count(&mut b, tab, text), 1, "{t} {tab} {text}");
        }
        let r = row_of(&mut b, "軽減表", "要確認");
        assert_eq!(b.tab("軽減表").cells[r][COL_NAME], "時間はあとで", "同じ行のまま");
        let r = row_of(&mut b, "軽減表", "ここで集合");
        let c = b.tab("軽減表").cells[r].iter().position(|v| v == "ここで集合").unwrap();
        assert_eq!(mine(&mut b, "軽減表", r, c), json!({ "userEnteredFormat": bg(YELLOW) }));
        a.plan.add_event("足す攻撃", t, DamageType::Magic);
    }
}

/// 書いたあとの確かめが読めなければ、読み直す。だめなら、確かめられなかったことを知らせる
#[test]
fn a_failed_check_after_writing_is_retried_and_reported() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    for (fails, reported) in [(0, false), (2, false), (99, true)] {
        let (s, mut a, _) = start();
        a.plan.add_event("足す攻撃", 90.0, DamageType::Magic);
        let left = Arc::new(AtomicUsize::new(0));
        let (n, before) = (left.clone(), s.batches().len());
        s.before_batch(move |_| n.store(fails + 1, Ordering::Relaxed)); // この書き込みの次から
        let n = left.clone();
        s.on_request(Some(Box::new(move |s| {
            if s.batches().len() == before || n.load(Ordering::Relaxed) <= 1 {
                return true;
            }
            n.fetch_sub(1, Ordering::Relaxed);
            false
        })));
        let r = a.sync(&s);
        s.on_request(None);
        assert_eq!(r.notes.iter().any(|n| n.contains("確かめられませんでした")), reported, "{fails} {:?}", r.notes);
        assert_settled(&s, &mut a);
    }
}

/// 時刻だけの行の時間を直しても、行がなくなっても、人の列に書いたもの・色・読めなかった値は残る
#[test]
fn what_people_wrote_on_a_row_without_an_attack_follows_it() {
    // 動かす先: 新しい時刻の行 / もうある時刻だけの行 / 攻撃の行にまとまる時刻。None はチェックを外す
    for to in [Some(200.0), Some(59.0), Some(19.5), None] {
        let (s, mut a, _) = start();
        a.plan.events.iter_mut().for_each(|e| e.raidwide = true);
        let id = a.plan.add_placement("m1", "rampart", 25.0);
        a.plan.add_placement("m2", "war_damnation", 59.0);
        a.sync(&s);
        s.edit(|b| {
            let r = b.tab("軽減表").cells.iter().position(|r| r.first().is_some_and(|v| v == "t:25")).unwrap();
            let t = b.tab("軽減表");
            let end = t.cells[KEY_ROW].len();
            t.resize(true, false, end, end + 1).unwrap();
            t.put(r, end, json!("要確認"));
            t.dress(r, end, bg(YELLOW));
            let c = |k: &str| t.cells[KEY_ROW].iter().position(|v| v == k).unwrap();
            let (odd, on) = (c("m2|reprisal"), c("m1|rampart"));
            t.put(r, odd, json!("たぶん"));
            match to {
                Some(x) => t.put(r, COL_TIME, json!(x / 1440.0)),
                None => t.put(r, on, json!(false)),
            }
        });
        for _ in 0..3 {
            a.sync(&s);
            assert_eq!(a.plan.placement(&id).map(|p| p.time), to, "{to:?}");
            let mut b = s.book();
            for text in ["要確認", "たぶん"] {
                let n = b.tab("軽減表").cells.iter().flatten().filter(|v| *v == text).count();
                assert_eq!(n, 1, "{to:?} {text}");
            }
            let r = row_of(&mut b, "軽減表", "要確認");
            let c = b.tab("軽減表").cells[r].iter().position(|v| v == "要確認").unwrap();
            assert_eq!(mine(&mut b, "軽減表", r, c), json!({ "userEnteredFormat": bg(YELLOW) }));
            if to == Some(200.0) {
                assert_eq!(b.tab("軽減表").cells[r][0], "t:200", "動かした行のまま");
            }
            let new = a.plan.add_event("足す攻撃", 300.0 + a.plan.events.len() as f32, DamageType::Magic);
            a.plan.event_mut(&new).unwrap().raidwide = true;
        }
    }
}

/// アプリで攻撃を消しても、その行の人の列に書いたものは残る
#[test]
fn notes_beside_a_removed_attack_are_kept() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        let t = b.tab("軽減表");
        let end = t.cells[KEY_ROW].len();
        t.resize(true, false, end, end + 1).unwrap();
        t.put(r, end, json!("要確認"));
    });
    let id = a.plan.events.iter().find(|e| e.name == "強攻撃").unwrap().id.clone();
    a.plan.remove_event(&id);
    for _ in 0..2 {
        a.sync(&s);
        assert!(!a.plan.events.iter().any(|e| e.name == "強攻撃"));
        row_of(&mut s.book(), "軽減表", "要確認");
        a.plan.add_event("足す攻撃", 300.0, DamageType::Magic);
    }
}

/// 足さなかった2つ目の攻撃の行に、読めない値もあるとき、名前もその値も残る
#[test]
fn a_duplicate_attack_with_an_unreadable_value_keeps_both() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = b.tab("軽減表").below();
        let t = b.tab("軽減表");
        let c = t.cells[KEY_ROW].iter().position(|v| v == "m1|rampart").unwrap();
        for k in 0..2 {
            t.put(r + k, COL_NAME, json!("連続攻撃"));
            t.put(r + k, COL_TIME, json!(120.0 / 1440.0));
        }
        t.put(r + 1, c, json!("たぶん"));
    });
    for _ in 0..2 {
        a.sync(&s);
        let mut b = s.book();
        let r = row_of(&mut b, "軽減表", "たぶん");
        assert_eq!(b.tab("軽減表").cells[r][COL_NAME], "連続攻撃");
        assert_eq!(b.tab("軽減表").cells.iter().flatten().filter(|v| *v == "連続攻撃").count(), 2);
    }
}

/// 読めない時間のある攻撃をアプリで消しても、時間だけを書いても、書いたものは何度同期しても残る
#[test]
fn a_time_alone_stays_however_often_we_sync() {
    let line = |s: &FakeSheets, note: &str| -> Vec<String> {
        let mut b = s.book();
        let r = row_of(&mut b, "軽減表", note);
        b.tab("軽減表").cells[r].iter().map(crate::layout::cell_str).filter(|v| !v.is_empty() && v != "false").collect()
    };
    // 1: 攻撃の時間・区分・種類が読めず、アプリで消した
    for (c, text) in [(COL_TIME, "あとで"), (COL_TAG, "たぶん"), (crate::layout::COL_TYPE, "なぞ")] {
        let (s, mut a, _) = start();
        s.edit(|b| {
            let r = attack_row(b, "強攻撃");
            b.tab("軽減表").put(r, c, json!(text));
        });
        let id = a.plan.events.iter().find(|e| e.name == "強攻撃").unwrap().id.clone();
        a.plan.remove_event(&id);
        for _ in 0..3 {
            a.sync(&s);
            assert!(line(&s, text).contains(&text.to_string()));
            a.plan.add_event("足す攻撃", 300.0 + a.plan.events.len() as f32, DamageType::Magic);
        }
    }
    // 2: 空いた行に時間だけ / 時刻だけの行の時間を直して、チェックを外した / 戦闘前の行の時間だけ
    for case in 0..3 {
        let (s, mut a, _) = start();
        a.plan.events.iter_mut().for_each(|e| e.raidwide = true);
        a.plan.add_placement("m1", "rampart", 25.0);
        a.sync(&s);
        s.edit(|b| {
            let t = b.tab("軽減表");
            let end = t.cells[KEY_ROW].len();
            t.resize(true, false, end, end + 1).unwrap();
            let c = t.cells[KEY_ROW].iter().position(|v| v == "m1|rampart").unwrap();
            let r = match case {
                0 => t.below(),
                1 => t.cells.iter().position(|r| r.first().is_some_and(|v| v == "t:25")).unwrap(),
                _ => t.cells.iter().position(|r| r.get(COL_NAME).is_some_and(|v| v == crate::layout::PREPULL_LABEL)).unwrap(),
            };
            t.put(r, COL_TIME, json!(105.0 / 1440.0));
            t.put(r, c, json!(false));
            t.put(r, end, json!("要確認"));
        });
        for _ in 0..3 {
            let r = a.sync(&s);
            assert_eq!(r.sheet_edits.warnings.len(), 1, "{case} {:?}", r.sheet_edits.warnings);
            assert_eq!(line(&s, "要確認"), ["（読み取れなかった行）", "1:45", "要確認"], "{case}");
            assert_eq!(a.plan.placements.iter().any(|p| p.skill_id == "rampart"), case != 1);
            a.plan.add_event("足す攻撃", 300.0 + a.plan.events.len() as f32, DamageType::Magic);
        }
        // あとからチェックを入れると、その時刻に使う
        s.edit(|b| {
            let r = row_of(b, "軽減表", "要確認");
            let t = b.tab("軽減表");
            let c = t.cells[KEY_ROW].iter().position(|v| v == "m2|war_damnation").unwrap();
            t.put(r, c, json!(true));
        });
        a.sync(&s);
        assert!(a.plan.placements.iter().any(|p| p.skill_id == "war_damnation" && p.time == 105.0), "{case}");
        assert_eq!(a.sync(&s).sheet_edits.warnings.len(), 0);
        assert_eq!(line(&s, "要確認").last().unwrap(), "要確認");
    }
}

/// 残した行の理由の時間は、人の読む形で書く
#[test]
fn reasons_show_times_people_can_read() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let t = b.tab("軽減表");
        let r = t.below();
        let c = t.cells[KEY_ROW].iter().position(|v| v == "m1|rampart").unwrap();
        t.put(r, COL_TIME, json!(210.0 / 1440.0));
        t.put(r, c, json!("たぶん"));
    });
    for _ in 0..3 {
        a.sync(&s);
        let mut b = s.book();
        let r = row_of(&mut b, "軽減表", "たぶん");
        assert_eq!(b.tab("軽減表").cells[r][COL_TIME], "3:30");
        let notes = b.tab("軽減表").paints[r].iter().filter_map(|p| p.cell()["note"].as_str().map(String::from)).collect::<String>();
        assert!(notes.contains("3:30 の行"), "{notes}");
    }
}

/// 同じ理由の知らせは1つにまとめ、1つの行のことを2回知らせない。直し方はセルのメモに書く
#[test]
fn warnings_are_short_and_grouped() {
    let (s, mut a, _) = start();
    let mut first = 0;
    s.edit(|b| {
        let t = b.tab("軽減表");
        let c = t.cells[KEY_ROW].iter().position(|v| v == "m1|rampart").unwrap();
        first = t.below();
        t.put(first, COL_TIME, json!(105.0 / 1440.0));
        t.put(first + 1, COL_TIME, json!(110.0 / 1440.0));
        t.put(first + 2, COL_TIME, json!("あとで"));
        t.put(first + 2, c, json!("たぶん"));
    });
    let r = a.sync(&s);
    assert_eq!(
        crate::notice_texts(&r.sheet_edits.warnings),
        [
            format!("E{}・E{}: 時間だけの行なので、取り込んでいません", first + 1, first + 2),
            format!("E{}: 時間が読めないので、この行は読みませんでした", first + 3),
        ]
    );
    let mut b = s.book();
    let r = row_of(&mut b, "軽減表", "1:45");
    let note = b.tab("軽減表").paints[r].iter().filter_map(|p| p.cell()["note"].as_str().map(String::from)).collect::<String>();
    assert!(note.contains("使うスキルにチェックを入れるか"), "{note}");
}

/// 使う色は、チェックかメンバーの名前のときだけ。効果が続く色は、その行の時刻までに使ったものだけ
/// （表の下に残した行は時刻の順でない。シートでの見え方は、本物で確かめた）
#[test]
fn only_real_uses_are_colored() {
    let (s, _, _) = start();
    let mut b = s.book();
    let formulas: Vec<String> = b
        .tab("軽減表")
        .rules
        .iter()
        .filter_map(|r| r["booleanRule"]["condition"]["values"][0]["userEnteredValue"].as_str())
        .filter(|f| f.starts_with('='))
        .map(String::from)
        .collect();
    assert!(!formulas.is_empty() && formulas.iter().all(|f| f.contains("=TRUE)") && !f.contains("<>FALSE")), "{formulas:?}");
    let light: Vec<_> = formulas.iter().filter(|f| f.contains("SUMPRODUCT")).collect();
    assert!(light.len() * 2 == formulas.len() && light.iter().all(|f| f.contains("<=IF(ISNUMBER($E10),")), "{light:?}");
}
