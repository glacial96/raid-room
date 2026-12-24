//! シートの書き間違いや、取り込めない書き込みが、黙って別の意味になったり消えたりしないことを確かめる
//! （docs/specs/sheet-sync.md の 5.6・5.7・5.9）。

use raid_room_core::{Attend, CommentTarget, DamageType};

use super::fake::Book;
use super::race_tests::{assert_settled, attack_row, start};
use super::*;
use crate::layout::COL_TIME;

/// タブのどこかのセルのメモに、この文がある
fn noted(book: &mut Book, tab: &str, text: &str) -> bool {
    let cells = book.tab(tab).paints.iter().flatten().map(|p| p.cell()["note"].as_str().unwrap_or_default().to_string());
    cells.collect::<Vec<_>>().iter().any(|n| n.contains(text))
}

/// 読めないメンバー・時刻のコメントは、全員あて・0:00 にせず、書かれたまま残す。直せば取り込む
#[test]
fn comments_with_an_unreadable_member_or_time_wait_for_a_fix() {
    let (s, mut a, _) = start();
    // (時刻, メンバー, メモの理由)
    let odd = [("0:20", "MT、ST", "メンバー"), ("0:20", "H9", "メンバー"), ("", "MT", "時刻"), ("あとで", "全体", "時刻")];
    s.edit(|b| {
        for (i, (time, member, _)) in odd.iter().enumerate() {
            b.tab("コメント").type_row(0, &[(1, time), (2, member), (4, &format!("メモ{i}"))]);
        }
        // 全角・小文字・前後の空白は、同じ名前として読む
        b.tab("コメント").type_row(0, &[(1, "0:30"), (2, " ｍt "), (4, "読める")]);
    });
    for _ in 0..2 {
        let r = a.sync(&s);
        assert_eq!(a.plan.comments.len(), 1, "{:?}", a.plan.comments);
        assert_eq!(a.plan.comments[0].target, CommentTarget::Member { member: "m1".into(), time: 30.0 });
        assert_eq!(r.sheet_edits.warnings.len(), odd.len(), "{:?}", r.sheet_edits.warnings);
        for (i, (time, member, _)) in odd.iter().enumerate() {
            let t = s.book().tab("コメント").clone();
            let row = t.cells.iter().find(|r| r.get(4).is_some_and(|v| *v == format!("メモ{i}"))).expect("残る");
            assert_eq!((row[1].as_str().unwrap_or_default(), row[2].as_str().unwrap_or_default()), (*time, *member));
        }
    }
    s.edit(|b| {
        let t = b.tab("コメント");
        let r = t.cells.iter().position(|r| r.get(4).is_some_and(|v| v == "メモ0")).unwrap();
        t.put(r, 2, json!("ST"));
    });
    a.sync(&s);
    assert!(a.plan.comments.iter().any(|c| c.body == "メモ0" && c.target == CommentTarget::Member { member: "m2".into(), time: 20.0 }));
}

/// 今あるコメントのメンバー・時刻を読めない値にしても、あて先は変わらず、ほかの直しは入る
#[test]
fn an_unreadable_target_does_not_move_an_existing_comment() {
    let (s, mut a, _) = start();
    let was = CommentTarget::Member { member: "m1".into(), time: 30.0 };
    a.plan.add_comment(was.clone(), "app", "ベル");
    a.sync(&s);
    for (time, member) in [("0:30", "H9"), ("あとで", "MT"), ("", "MT")] {
        s.edit(|b| {
            let t = b.tab("コメント");
            t.put(1, 1, json!(time));
            t.put(1, 2, json!(member));
            t.put(1, 4, json!(format!("ベル {member}{time}")));
        });
        let r = a.sync(&s);
        assert_eq!((&a.plan.comments[0].target, a.plan.comments[0].body.as_str()), (&was, format!("ベル {member}{time}").as_str()));
        assert_eq!(r.sheet_edits.warnings.len(), 1, "{:?}", r.sheet_edits.warnings);
        let row = s.book().tab("コメント").cells[1].clone();
        // 読めない値は残し、空にした時刻は元に戻す
        assert_eq!((row[1].clone(), row[2].clone()), (json!(if time.is_empty() { "0:30" } else { time }), json!(member)));
    }
    s.edit(|b| {
        b.tab("コメント").put(1, 1, json!("0:40"));
        b.tab("コメント").put(1, 2, json!("ST"));
    });
    a.sync(&s);
    assert_eq!(a.plan.comments[0].target, CommentTarget::Member { member: "m2".into(), time: 40.0 });
    assert_settled(&s, &mut a);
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
            .tab("軽減表")
            .cells
            .iter()
            .position(|r| r.get(COL_TIME).is_some_and(|v| v.as_f64().is_some_and(|t| (t * 1440.0 - 200.0).abs() < 0.1)))
            .unwrap();
        b.tab("軽減表").resize(false, true, free, free + 1).unwrap();
        let r = attack_row(b, "全体攻撃");
        b.tab("軽減表").resize(false, true, r, r + 1).unwrap();
    });
    let r = a.sync(&s);
    assert_eq!(a.plan.to_json(), before);
    assert_eq!(r.notes.len(), 2, "{:?}", r.notes);
    assert!(r.notes[0].contains("「全体攻撃」（0:20）") && r.notes[0].contains("名前を消して"), "{:?}", r.notes);
    assert!(r.notes[1].contains("3:20") && r.notes[1].contains("チェック"), "{:?}", r.notes);
    let mut b = s.book();
    let row = attack_row(&mut b, "全体攻撃");
    assert!(b.tab("軽減表").paint(row, COL_NAME).cell()["note"].as_str().unwrap().contains("名前を消して"));
    assert!(noted(&mut b, "軽減表", "チェックを外して"));
    assert!(a.sync(&s).notes.is_empty());
    // 名前を消した・時刻を動かした・見えている列だけ並べ替えたのは、行を消したのとは違う
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        b.tab("軽減表").put(r, COL_NAME, json!(""));
        let r = attack_row(b, "強攻撃");
        b.tab("軽減表").put(r, COL_TIME, json!("1:10"));
    });
    let r = a.sync(&s);
    assert_eq!((a.plan.events.len(), r.notes.len()), (1, 0), "{:?}", r.notes);
}

/// 「担当」タブに書かれたものは、取り込めないと知らせ、書かれた場所のメモに残す
#[test]
fn text_written_on_the_duty_tab_is_kept_as_a_note() {
    let (s, mut a, _) = start();
    a.plan.add_placement("m1", "rampart", 58.0);
    a.sync(&s);
    s.edit(|b| {
        let t = b.tab("担当");
        let r = t.cells.iter().position(|r| r.iter().any(|v| v == "ランパート")).unwrap();
        t.put(r, 1, json!("ここは無敵")); // 上書き
        t.put(r, 4, json!("ST も備える")); // 空いている欄
        t.put(r + 1, 0, json!("表の下")); // 表の下
        t.resize(true, true, 2, 3).unwrap(); // 行の挿入だけでは、書いたことにならない
    });
    let r = a.sync(&s);
    assert_eq!(r.sheet_edits.warnings.len(), 3, "{:?}", r.sheet_edits.warnings);
    for text in ["ここは無敵", "ST も備える", "表の下"] {
        assert!(r.sheet_edits.warnings.iter().any(|w| w.contains(text)), "{:?}", r.sheet_edits.warnings);
    }
    // ほかのところが変わっても、メモは残る。同じことは2度言わない
    for i in 0..2 {
        a.plan.add_event("足す攻撃", 100.0 + i as f32, DamageType::Magic);
        assert!(a.sync(&s).sheet_edits.warnings.is_empty());
        let mut b = s.book();
        for text in ["ここは無敵", "ST も備える", "表の下"] {
            assert!(noted(&mut b, "担当", text), "{text}");
        }
        assert!(b.tab("担当").cells.iter().flatten().all(|v| v != "ここは無敵"));
    }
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
