//! 「日程」の古い行を隠す（docs/specs/schedule.md の 4）。

use raid_room_core::Attend;
use serde_json::json;

use super::fake::Book;
use super::people_tests::sort_visible;
use super::race_tests::{assert_settled, start};
use crate::schedule_view::S_DATE;

/// 「日程」で隠れている行の日付
fn folded_days(b: &mut Book) -> Vec<String> {
    let t = b.tab("日程");
    let date = |r: &usize| raid_room_core::schedule::date_from_serial(t.cells[*r][S_DATE].as_f64().unwrap());
    t.hidden_rows.iter().map(date).collect()
}

/// 古い練習日の行は隠すだけで、消さない。人が並べ替えても行を足しても、次の同期で、隠すのは古い日だけに戻る
#[test]
fn old_practices_are_hidden_not_removed() {
    let (s, mut a, _) = start();
    // 今日は 2026-12-24
    for d in ["2026-12-18", "2026-12-19", "2026-12-20", "2026-12-22", "2026-12-23", "2026-12-24", "2026-12-26"] {
        a.schedule.add(d, "21:00", "", "a");
    }
    let old = a.schedule.sessions[1].id.clone();
    a.schedule.set_reply(&old, "MT", Some(Attend::Yes));
    a.sync(&s);
    let want = ["2026-12-18", "2026-12-19", "2026-12-20"];
    assert_eq!(folded_days(&mut s.book()), want);
    let days = a.schedule.clone();
    assert_settled(&s, &mut a);
    assert_eq!(a.schedule, days, "隠れた行も読める");
    // 中身だけが動いて、先の日が隠れた行に入っても戻る（本物の並べ替えは、隠れた行を動かさない）
    s.edit(|b| {
        let end = b.tab("日程").cells[0].len();
        sort_visible(b, "日程", 1..9, 2..end, S_DATE, true);
    });
    assert_ne!(folded_days(&mut s.book()), want);
    a.sync(&s);
    assert_eq!((folded_days(&mut s.book()), &a.schedule), (want.map(String::from).to_vec(), &days));
    // 表の下に古い日を足す・隠れた行に読めない出欠を書く（矢印で出して書いた）
    s.edit(|b| {
        let t = b.tab("日程");
        let col = t.cells[0].iter().position(|v| v == "ST").unwrap();
        t.put(2, col, json!("たぶん"));
        let date = raid_room_core::schedule::serial_from_date("2026-12-10").unwrap();
        let r = t.below();
        t.put(r, S_DATE, json!(date));
    });
    let r = a.sync(&s);
    let told = crate::notice_texts(&r.sheet_edits.notes);
    assert!(told.iter().any(|n| n.contains("2026/12/10 は過ぎた日なので")), "{told:?}");
    assert!(r.notes.is_empty(), "同じ知らせを、軽減表の知らせにも重ねない: {:?}", r.notes);
    assert_eq!(a.schedule.sessions.len(), 9);
    assert_eq!(folded_days(&mut s.book()), ["2026-12-10", "2026-12-18", "2026-12-20"], "読めない値のある行は出しておく");
}
