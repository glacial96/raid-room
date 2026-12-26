//! シートの書き間違いや、取り込めない書き込みが、黙って別の意味になったり消えたりしないことを確かめる
//! （docs/specs/sheet-sync.md の 5.6・5.7・5.9）。

use raid_room_core::{Attend, DamageType};

use super::fake::Book;
use super::race_tests::{assert_settled, attack_row, start};
use super::*;
use crate::layout::{COL_NAME, COL_PHASE, COL_TIME, KEY_ROW, a1_col};
use crate::roster::R_NAME;

/// タブのどこかのセルのメモに、この文がある
fn noted(book: &mut Book, tab: &str, text: &str) -> bool {
    let cells = book.tab(tab).paints.iter().flatten().map(|p| p.cell()["note"].as_str().unwrap_or_default().to_string());
    cells.collect::<Vec<_>>().iter().any(|n| n.contains(text))
}

/// 行ごと消した攻撃と時刻だけの行は戻り、戻したことと、消すときのやり方を知らせる。次の同期では、もう言わない
#[test]
fn deleted_rows_come_back_with_a_reason() {
    let (s, mut a, _) = start();
    a.plan.add_placement("m2", "rampart", 100.0);
    a.plan.add_placement("m2", "rampart", 200.0); // 同じセルになるので、時刻だけの行に
    a.sync(&s);
    let before = a.plan.to_json();
    s.edit(|b| {
        let free = b
            .tab("1層")
            .cells
            .iter()
            .position(|r| r.get(COL_TIME).is_some_and(|v| v.as_f64().is_some_and(|t| (t * 1440.0 - 200.0).abs() < 0.1)))
            .unwrap();
        b.tab("1層").resize(false, true, free, free + 1).unwrap();
        let r = attack_row(b, "全体攻撃");
        b.tab("1層").resize(false, true, r, r + 1).unwrap();
    });
    let r = a.sync(&s);
    assert_eq!(a.plan.to_json(), before);
    assert_eq!(r.notes.len(), 2, "{:?}", r.notes);
    assert!(r.notes[0].contains("「全体攻撃」（0:20）") && r.notes[0].contains("名前を消すと"), "{:?}", r.notes);
    assert!(r.notes[1].contains("3:20") && r.notes[1].contains("チェック"), "{:?}", r.notes);
    let mut b = s.book();
    let row = attack_row(&mut b, "全体攻撃");
    assert!(b.tab("1層").paint(row, COL_NAME).cell()["note"].as_str().unwrap().contains("名前を消すと"));
    assert!(noted(&mut b, "1層", "チェックを外し、メモを消すと"));
    assert!(a.sync(&s).notes.is_empty());
    // 名前を消した・時刻を動かした・見えている列だけ並べ替えたのは、行を消したのとは違う
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        b.tab("1層").put(r, COL_NAME, json!(""));
        let r = attack_row(b, "強攻撃");
        b.tab("1層").put(r, COL_TIME, json!("1:10"));
    });
    let r = a.sync(&s);
    assert_eq!((a.plan.events.len(), r.notes.len()), (1, 0), "{:?}", r.notes);
}

/// 出欠の答えと一言は、ひと組で選ぶ。片方の印に、もう片方の一言が付かない
#[test]
fn a_reply_and_its_note_are_chosen_together() {
    let (mut base, mut local) = (Schedule::default(), Schedule::default());
    let day = base.add("2027-01-08", "21:00", "", "");
    local.clone_from(&base);
    let mut remote = base.clone();
    local.set_reply(&day, "MT", Some(Attend::Maybe));
    remote.set_reply(&day, "MT", Some(Attend::Yes));
    remote.get_mut(&day).unwrap().replies.get_mut("MT").unwrap().note = "行けます".into();
    let (_, conflicts, _) = merge_schedule(&base, &local, &remote, &HashMap::new());
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!((conflicts[0].local.as_str(), conflicts[0].remote.as_str()), ("△", "○ 行けます"));
    for (choice, want) in [(Choice::Local, &local), (Choice::Remote, &remote)] {
        let (m, left, _) = merge_schedule(&base, &local, &remote, &HashMap::from([(conflicts[0].key.clone(), choice)]));
        assert!(left.is_empty());
        assert_eq!(&m, want);
    }
}

/// 表の下に作った自分用の表の数は、時刻とみなさない。書かれたまま残して、別のタブを勧める
#[test]
fn numbers_below_the_table_are_not_times() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let t = b.tab("1層");
        let r = t.below() + 2;
        t.put(r, COL_NAME, json!("薬の数"));
        for (i, n) in [500, 12].iter().enumerate() {
            t.put(r + 1 + i, COL_NAME, json!(format!("薬{i}")));
            t.put(r + 1 + i, COL_TIME, json!(n));
        }
    });
    let r = a.sync(&s);
    assert_eq!(a.plan.events.len(), 2, "{:?}", a.plan.events);
    assert_eq!(crate::notice_texts(&r.sheet_edits.warnings).len(), 1, "{:?}", r.sheet_edits.warnings);
    let mut b = s.book();
    assert!(noted(&mut b, "1層", "別のタブ"));
    for (name, n) in [("薬0", "500"), ("薬1", "12")] {
        let row = attack_row(&mut b, name);
        assert_eq!(b.tab("1層").cells[row][COL_TIME].to_string().trim_matches('"'), n);
    }
}

/// 足した行のフェーズの欄に書いた文字は、フェーズになったと知らせる。前からある行に書いたときは言わない
#[test]
fn a_phase_started_from_an_added_row_is_announced() {
    let (s, mut a, _) = start();
    s.edit(|b| b.tab("1層").type_row(0, &[(COL_PHASE, "ここ注意"), (COL_TIME, "0:40"), (COL_NAME, "足した攻撃")]));
    let r = a.sync(&s);
    assert!(r.notes.iter().any(|n| n.contains("「ここ注意」") && n.contains("0:40")), "{:?}", r.notes);
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        b.tab("1層").put(r, COL_PHASE, json!("後半"));
    });
    let r = a.sync(&s);
    assert_eq!((a.plan.phases.len(), r.notes.len()), (2, 0), "{:?}", r.notes);
}

/// メンバーの行ごと消しても枠は戻り、戻したことと、消すときのやり方を知らせる
#[test]
fn a_deleted_member_row_comes_back_with_a_reason() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = b.tab("メンバー").cells.iter().position(|r| r.get(R_NAME).is_some_and(|v| v == "ST")).unwrap();
        b.tab("メンバー").resize(false, true, r, r + 1).unwrap();
    });
    let r = a.sync(&s);
    assert_eq!(a.plan.members.len(), 2);
    assert!(r.notes.len() == 1 && r.notes[0].contains("「ST」") && r.notes[0].contains("名前を消して"), "{:?}", r.notes);
    assert!(noted(&mut s.book(), "メンバー", "行を戻しました"));
    assert!(a.sync(&s).notes.is_empty());
    assert!(!noted(&mut s.book(), "メンバー", "行を戻しました"));
}

/// シートで名前を直すと、出欠も新しい名前に付いてくる。入れ替えても取り違えず、同期前のほかの PC の答えも失わない
#[test]
fn attendance_follows_names_changed_on_the_sheet() {
    let (s, mut a, mut b) = start();
    let day = a.schedule.sessions[0].id.clone();
    a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
    a.schedule.set_reply(&day, "ST", Some(Attend::No));
    a.sync(&s);
    b.sync(&s);
    let rename = |to: [&str; 2]| {
        s.edit(|b| {
            for (i, name) in to.iter().enumerate() {
                b.tab("メンバー").put(1 + i, R_NAME, json!(name));
            }
        });
    };
    let answers = |x: &Schedule| x.sessions[0].replies.iter().map(|(n, r)| (n.clone(), r.status)).collect::<Vec<_>>();
    // 入れ替え
    rename(["ST", "MT"]);
    a.sync(&s);
    assert_eq!(answers(&a.schedule), [("MT".to_string(), Attend::No), ("ST".to_string(), Attend::Yes)]);
    // まだ前の名前のほかの PC で答えを変えてから同期
    b.schedule.set_reply(&day, "MT", Some(Attend::Maybe));
    b.sync(&s);
    assert_eq!(answers(&b.schedule), [("MT".to_string(), Attend::No), ("ST".to_string(), Attend::Maybe)]);
    // 片方だけ直す
    a.sync(&s);
    rename(["ST", "H1"]);
    a.sync(&s);
    assert_eq!(answers(&a.schedule), [("H1".to_string(), Attend::No), ("ST".to_string(), Attend::Maybe)]);
    assert_settled(&s, &mut a);
}

/// 知らせの番地は、同期で行が増えたり並べ直されたりしたあとの場所
#[test]
fn places_in_notices_are_where_things_are_now() {
    let (s, mut a, _) = start();
    a.plan.add_event("開幕", 5.0, DamageType::Magic);
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        b.tab("1層").put(r, COL_TIME, json!("あとで"));
        b.tab("メンバー").put(4, R_NAME + 1, json!("戦士"));
    });
    let before = attack_row(&mut s.book(), "強攻撃");
    let texts = crate::notice_texts(&a.sync(&s).sheet_edits.warnings);
    let now = attack_row(&mut s.book(), "強攻撃");
    assert_eq!(now, before + 1);
    assert_eq!(texts[0], format!("E{}: 時間が読めないので、時間は変えませんでした", now + 1));
    assert!(texts[1].starts_with("メンバーの 5行目: "), "{texts:?}");
}

/// 同期でなくなった行のことは、番地でなくタブの名前で言う
#[test]
fn a_row_that_is_gone_has_no_number() {
    let mut e = crate::SheetEdits::default();
    e.warnings.push(crate::layout::Notice::cell(crate::layout::IN_MITIGATION, 12, COL_TIME, "読めません"));
    e.warnings.push(crate::layout::Notice::row(crate::layout::IN_MEMBERS, 3, "読めません"));
    e.follow(crate::layout::IN_MITIGATION, |_| None, Some);
    assert_eq!(crate::notice_texts(&e.warnings), ["軽減表: 読めません", "メンバーの 4行目: 読めません"]);
}

/// 同期をやり直して同じ知らせが2度来ても、番地は1度だけ言う
#[test]
fn the_same_cell_is_named_once() {
    let odd = |r| crate::layout::Notice::cell(crate::layout::IN_MITIGATION, r, COL_TIME, "読めません");
    assert_eq!(crate::notice_texts(&[odd(12), odd(14), odd(12)]), ["E13・E15: 読めません"]);
}

/// どんな直し方をしても、知らせの番地のセルに、知らせた値がある
#[test]
fn a_noticed_cell_holds_the_value_it_is_about() {
    type Change = fn(&mut Book, usize);
    let cases: [(&str, Change); 4] = [
        ("攻撃の行", |b, col| {
            let r = attack_row(b, "強攻撃");
            b.tab("1層").put(r, col, json!("目印"));
        }),
        ("足した攻撃の行", |b, col| {
            let r = b.tab("1層").below();
            [(COL_TIME, json!("0:50")), (COL_NAME, json!("新しい攻撃")), (col, json!("目印"))]
                .into_iter()
                .for_each(|(c, v)| b.tab("1層").put(r, c, v));
        }),
        ("離れた空行に足した攻撃", |b, col| {
            let r = b.tab("1層").below() + 2;
            [(COL_TIME, json!("0:50")), (COL_NAME, json!("新しい攻撃")), (col, json!("目印"))]
                .into_iter()
                .for_each(|(c, v)| b.tab("1層").put(r, c, v));
        }),
        ("時間の読めない足した行", |b, col| {
            let r = b.tab("1層").below();
            [(COL_TIME, json!("あとで")), (col, json!("目印"))].into_iter().for_each(|(c, v)| b.tab("1層").put(r, c, v));
        }),
    ];
    for (case, change) in cases {
        let (s, mut a, _) = start();
        a.plan.add_event("開幕", 5.0, DamageType::Magic);
        s.edit(|b| {
            let col = b.tab("1層").cells[KEY_ROW].iter().position(|v| v == "m1|rampart").unwrap();
            change(b, col);
        });
        let texts = crate::notice_texts(&a.sync(&s).sheet_edits.warnings);
        let cell = texts[0].split(": ").next().unwrap();
        let cells = s.book().tab("1層").cells.clone();
        let said =
            cells.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().map(move |(c, v)| (format!("{}{}", a1_col(c), r + 1), v)));
        let value = said.into_iter().find(|x| x.0 == cell).unwrap().1;
        assert!(value == "目印" || value == "あとで", "{case}: {texts:?} {value}");
    }
}
