//! 日程の表の上での編集のテスト（`schedule_edit.rs`）

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Entity, Modifiers, MouseButton, TestAppContext, WindowHandle};
use raid_room_core::Attend;
use raid_room_core::schedule::add_days;

use super::PlannerView;
use super::people_tests::person;
use super::tests::{click, frame, has, open, press, small_plan};

type Win = WindowHandle<Root>;

/// 明日から毎日 `n` 日の練習日がある日程の画面を開く
fn days(cx: &mut TestAppContext, n: i64) -> (Win, Entity<PlannerView>, Vec<String>) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "mode-schedule");
    let ids = view.update(cx, |v, cx| {
        v.edit_people(cx, |list| *list = vec![person("a", "MT", &[]), person("b", "H1", &[])]);
        let today = crate::platform::today();
        v.add_sessions(&(1..=n).map(|i| add_days(&today, i).unwrap()).collect(), "21:00", "24:00", cx);
        v.days.shifted = None; // 足した直後の押し間違いよけは、ここでは試さない
        v.room.schedule.sessions.iter().map(|s| s.id.clone()).collect()
    });
    frame(cx, window);
    (window, view, ids)
}

/// 押したまま、次々に通って、最後のところで離す
fn drag(cx: &mut TestAppContext, window: Win, over: &[String]) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let at: Vec<_> = over
            .iter()
            .map(|id| window.find(gpui_kit::ElementId::from(gpui_kit::SharedString::from(id.clone()))).bounds().center())
            .collect();
        let none = Modifiers::default();
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                button: MouseButton::Left,
                position: at[0],
                modifiers: none,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        for p in &at {
            window.render_frame(cx);
            let ev = gpui_kit::MouseMoveEvent { position: *p, pressed_button: Some(MouseButton::Left), modifiers: none };
            window.dispatch_event(gpui_kit::PlatformInput::MouseMove(ev), cx);
        }
        window.render_frame(cx);
        let ev = gpui_kit::MouseUpEvent { button: MouseButton::Left, position: at[at.len() - 1], modifiers: none, click_count: 1 };
        window.dispatch_event(gpui_kit::PlatformInput::MouseUp(ev), cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn type_in(cx: &mut TestAppContext, window: Win, view: &Entity<PlannerView>, i: usize, text: &'static str) {
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.days.inputs[i].input.update(cx, |s, cx| s.set_value(text, window, cx)))
    })
    .unwrap();
}

/// 出欠の `col` 列目（○ / △ / × / 空は .）
fn column(cx: &mut TestAppContext, view: &Entity<PlannerView>, name: &str) -> String {
    view.read_with(cx, |v, _| v.room.schedule.sessions.iter().map(|s| s.replies.get(name).map_or(".", |r| r.status.mark())).collect())
}

/// 出欠をドラッグで選んで ○ を1回。1回で元に戻り、付いていた一言は残る
#[gpui_kit::test]
fn replies_are_marked_by_dragging(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 5);
    view.update(cx, |v, cx| {
        v.edit_schedule(cx, |s, _| {
            s.set_reply(&ids[2], "MT", Some(Attend::No));
            s.get_mut(&ids[2]).unwrap().replies.get_mut("MT").unwrap().note = "旅行".into();
        });
    });
    let cell = |row: usize, col: usize| format!("reply-{}-{col}", ids[row]);
    // 下から上へ引いても同じ
    drag(cx, window, &[cell(3, 0), cell(2, 0), cell(1, 0)]);
    assert_eq!(column(cx, &view, "MT"), "..×..", "選んだだけでは変わらない");
    click(cx, window, "mark-yes");
    assert_eq!(column(cx, &view, "MT"), ".○○○.");
    view.read_with(cx, |v, _| assert_eq!(v.room.schedule.get(&ids[2]).unwrap().replies["MT"].note, "旅行"));
    assert!(!has(cx, window, "mark-yes"), "付けたら閉じる");
    press(cx, window, "ctrl-z");
    assert_eq!(column(cx, &view, "MT"), "..×..");
    // 人をまたいで
    drag(cx, window, &[cell(0, 0), cell(1, 1)]);
    click(cx, window, "mark-no");
    let names = view.read_with(cx, |v, _| v.schedule_members());
    assert_eq!((column(cx, &view, &names[0]).as_str(), column(cx, &view, &names[1]).as_str()), ("×××..", "××..."));
    // Esc でやめる。ほかの人の列には何も付かない
    drag(cx, window, &[cell(0, 0), cell(4, 0)]);
    assert!(has(cx, window, "mark-yes"));
    press(cx, window, "escape");
    assert!(!has(cx, window, "mark-yes"));
    // 少し動いて同じマスで離したら、クリックと同じ
    drag(cx, window, &[cell(4, 0), cell(4, 0)]);
    assert_eq!(column(cx, &view, "MT"), "×××.○");
    assert!(!has(cx, window, "mark-yes"));
}

/// 名前を押すと、その人のこれからの日だけを選ぶ。過ぎた日の答えは変えない
#[gpui_kit::test]
fn a_member_is_marked_by_name_from_today_on(cx: &mut TestAppContext) {
    let (window, view, _) = days(cx, 3);
    view.update(cx, |v, cx| {
        let past = add_days(&crate::platform::today(), -1).unwrap();
        v.add_sessions(&[past].into(), "21:00", "", cx);
    });
    click(cx, window, "member-head-0");
    click(cx, window, "mark-yes");
    assert_eq!(column(cx, &view, "MT"), ".○○○");
    click(cx, window, "member-head-0");
    click(cx, window, "mark-clear");
    assert_eq!(column(cx, &view, "MT"), "....");
}

/// 選んでいるあいだに同期でその日が消えたら、何も付けない
#[gpui_kit::test]
fn a_selected_day_deleted_by_the_sync_is_not_marked(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 3);
    drag(cx, window, &[format!("reply-{}-0", ids[0]), format!("reply-{}-0", ids[1])]);
    view.update(cx, |v, cx| {
        v.room.schedule.remove(&ids[1]);
        cx.notify();
    });
    frame(cx, window);
    assert!(!has(cx, window, "mark-yes"));
    assert_eq!(column(cx, &view, "MT"), "..");
}

/// 時刻は一覧から選ぶ。打ち込んでもよい。Esc でやめると変わらない
#[gpui_kit::test]
fn times_are_picked_from_the_list(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 2);
    let clock = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let s = v.room.schedule.get(&ids[0]).unwrap();
            (s.start.clone(), s.end.clone())
        })
    };
    let is = |a: &str, b: &str| (a.to_string(), b.to_string());
    click(cx, window, format!("start-{}", ids[0]));
    click(cx, window, "time-20:30");
    assert_eq!(clock(cx), is("20:30", "24:00"));
    assert!(!has(cx, window, "session-editor"), "選んだら閉じる");
    click(cx, window, format!("end-{}", ids[0]));
    click(cx, window, "time-23:30");
    assert_eq!(clock(cx), is("20:30", "23:30"));
    // 30分きざみでない時刻は打ち込む
    click(cx, window, format!("start-{}", ids[0]));
    frame(cx, window);
    type_in(cx, window, &view, 1, "2115");
    press(cx, window, "enter");
    assert_eq!(clock(cx), is("21:15", "23:30"));
    assert!(!has(cx, window, "session-editor"));
    // Esc でやめる
    click(cx, window, format!("start-{}", ids[0]));
    frame(cx, window);
    type_in(cx, window, &view, 1, "19:00");
    press(cx, window, "escape");
    assert!(!has(cx, window, "session-editor"));
    assert_eq!(clock(cx), is("21:15", "23:30"));
    // 読めないものは、Enter では閉じずに理由を出し、外を押すと捨てて知らせる
    click(cx, window, format!("start-{}", ids[0]));
    frame(cx, window);
    type_in(cx, window, &view, 1, "夜");
    press(cx, window, "enter");
    assert!(has(cx, window, "session-refused"));
    click(cx, window, format!("memo-{}", ids[1]));
    frame(cx, window);
    assert_eq!(clock(cx), is("21:15", "23:30"));
    view.read_with(cx, |v, _| assert!(v.status.contains("「夜」"), "{}", v.status));
    // 前の日の欄を閉じて、次に押した欄が開く
    assert!(has(cx, window, "memo-editor") && !has(cx, window, "session-editor"));
}

/// メモは表のその場で書ける。ほかを押すと入る
#[gpui_kit::test]
fn a_memo_is_written_in_the_table(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 2);
    click(cx, window, format!("memo-{}", ids[0]));
    frame(cx, window);
    type_in(cx, window, &view, 3, "零式4層");
    click(cx, window, format!("memo-{}", ids[1]));
    frame(cx, window);
    type_in(cx, window, &view, 3, "予備日");
    press(cx, window, "enter");
    view.read_with(cx, |v, _| {
        assert_eq!(v.room.schedule.sessions.iter().map(|s| s.memo.as_str()).collect::<Vec<_>>(), ["零式4層", "予備日"]);
    });
    assert!(!has(cx, window, "memo-editor") && !has(cx, window, "side"));
}

/// 足す日もドラッグで選べる。もう練習日のある日は飛ばす。選んだ日から引くと外れる
#[gpui_kit::test]
fn days_to_add_are_dragged_on_the_calendar(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "mode-schedule");
    view.update(cx, |v, cx| v.add_sessions(&["2090-01-11".to_string()].into(), "21:00", "", cx));
    click(cx, window, "schedule-add");
    view.update(cx, |v, cx| {
        v.days.calendar.show("2090-01-01");
        cx.notify();
    });
    let day = |d: u32| format!("day-2090-01-{d:02}");
    let picked = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| v.days.calendar.picked.iter().map(|d| d[8..].to_string()).collect::<Vec<_>>().join(" "))
    };
    drag(cx, window, &[day(9), day(10), day(13)]);
    assert_eq!(picked(cx), "09 10 12 13");
    drag(cx, window, &[day(12), day(13)]);
    assert_eq!(picked(cx), "09 10");
    // 時刻も一覧から選べる
    click(cx, window, "clock-1");
    click(cx, window, "time-23:00");
    click(cx, window, "new-sessions-add");
    view.read_with(cx, |v, _| {
        let s = &v.room.schedule.sessions[0];
        assert_eq!((v.room.schedule.sessions.len(), s.start.as_str(), s.end.as_str()), (3, "21:00", "23:00"));
    });
}

/// 重ねて出したものを閉じるために表を押しても、下にあるマスの答えは変わらない
#[gpui_kit::test]
fn closing_a_popup_does_not_change_a_reply(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 12);
    // 重なっていない、離れた行のマス
    let far = format!("reply-{}-1", ids[11]);
    let name = view.read_with(cx, |v, _| v.schedule_members()[1].clone());
    for open in [format!("date-{}", ids[0]), format!("start-{}", ids[0]), "member-head-0".into(), "schedule-add".into()] {
        click(cx, window, open.clone());
        frame(cx, window);
        // 追加のカレンダーは下の行に重なるので、上の行を押す
        let cell = if open == "schedule-add" { format!("reply-{}-1", ids[0]) } else { far.clone() };
        click(cx, window, cell.clone());
        frame(cx, window);
        assert_eq!(column(cx, &view, &name), "............", "{open}");
        let shut = ["session-editor", "mark-yes", "new-sessions"].iter().all(|id| !has(cx, window, *id));
        assert!(shut, "{open} が閉じていない");
        // 閉じたあとは、いつもどおり
        click(cx, window, cell);
        assert!(column(cx, &view, &name).contains('○'), "{open}");
        press(cx, window, "ctrl-z");
    }
    // 直している欄の中を押しても閉じない
    click(cx, window, format!("start-{}", ids[0]));
    frame(cx, window);
    click(cx, window, format!("start-{}", ids[0]));
    assert!(has(cx, window, "session-editor"));
}

/// 日付や開始を直して、ほかの練習日と同じ日・同じ開始にはできない
#[gpui_kit::test]
fn two_sessions_cannot_share_a_date_and_start(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 2);
    let shown = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.room.schedule.sessions.clone());
    let before = shown(cx);
    // カレンダーで
    click(cx, window, format!("date-{}", ids[1]));
    view.update(cx, |v, cx| {
        v.days.calendar.show(&before[0].date);
        cx.notify();
    });
    click(cx, window, format!("day-{}", before[0].date));
    assert_eq!(shown(cx), before);
    view.read_with(cx, |v, _| assert!(v.status.contains("もうあります"), "{}", v.status));
    // 打ち込んで。Enter なら、欄を閉じずに理由を出す
    click(cx, window, format!("date-{}", ids[1]));
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.days.inputs[0].input.update(cx, |s, cx| s.set_value(before[0].date.replace('-', "/"), window, cx)))
    })
    .unwrap();
    press(cx, window, "enter");
    assert!(has(cx, window, "session-refused"));
    press(cx, window, "escape");
    assert_eq!(shown(cx), before);
    // 昼と夜の2回はよい。そのあと、開始を同じにはできない
    click(cx, window, format!("start-{}", ids[1]));
    click(cx, window, "time-20:30");
    click(cx, window, format!("date-{}", ids[1]));
    view.update(cx, |v, cx| {
        v.days.calendar.show(&before[0].date);
        cx.notify();
    });
    click(cx, window, format!("day-{}", before[0].date));
    let two = shown(cx);
    assert_eq!(two[0].date, two[1].date);
    click(cx, window, format!("start-{}", ids[1]));
    click(cx, window, "time-21:00");
    assert_eq!(shown(cx), two);
}

/// まだ答えていない人の数は、次の練習日だけでなく、今日からの練習日すべてに出す。全員答えた日と過ぎた日には出さない
#[gpui_kit::test]
fn unanswered_members_are_shown_on_every_coming_day(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 3);
    let past = view.update(cx, |v, cx| {
        let day = |n| add_days(&crate::platform::today(), n).unwrap();
        v.add_sessions(&[day(-1), day(0)].into(), "21:00", "", cx);
        let members = v.schedule_members();
        v.edit_schedule(cx, |s, _| members.iter().for_each(|m| s.set_reply(&ids[1], m, Some(Attend::No))));
        v.room.schedule.sessions.iter().take(2).map(|s| s.id.clone()).collect::<Vec<_>>()
    });
    frame(cx, window);
    let shown = [&past[0], &past[1], &ids[0], &ids[1], &ids[2]].map(|id| has(cx, window, format!("unanswered-{id}")));
    assert_eq!(shown, [false, true, true, false, true]);
}

/// 左の列の人数は、1週間以内の練習日に、まだ答えていない日がある人だけ。助っ人は、表でも左の列でも数えない
#[gpui_kit::test]
fn the_sidebar_counts_people_who_have_not_answered_within_a_week(cx: &mut TestAppContext) {
    let (window, view, ids) = days(cx, 10);
    let reply = |cx: &mut TestAppContext, rows: std::ops::Range<usize>, name: &'static str| {
        view.update(cx, |v, cx| {
            v.edit_schedule(cx, |s, _| ids[rows].iter().for_each(|id| s.set_reply(id, name, Some(Attend::Yes))));
        });
        frame(cx, window);
    };
    let waiting = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.waiting_soon().map(|w| w.0));
    view.update(cx, |v, _| {
        let person = |n: &str| raid_room_core::Person { id: n.into(), name: n.into(), ..Default::default() };
        v.room.set_members(["MT", "ST"].map(person).into());
    });
    reply(cx, 0..1, "助っ人");
    assert_eq!(waiting(cx), Some(2));
    assert!(has(cx, window, "schedule-waiting"));
    // 明日から6日分で、今日からの7日間が埋まる
    reply(cx, 0..6, "MT");
    assert_eq!(waiting(cx), Some(1));
    reply(cx, 0..6, "ST");
    assert_eq!(waiting(cx), None);
    assert!(!has(cx, window, "schedule-waiting"));
    // 表の印は、先の日にも出る
    assert!(!has(cx, window, format!("unanswered-{}", ids[0])) && has(cx, window, format!("unanswered-{}", ids[9])));
}
