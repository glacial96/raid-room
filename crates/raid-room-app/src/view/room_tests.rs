//! 部屋に入る・作る・移る、軽減表を部屋に出す・外す操作のテスト（docs/specs/rooms.md）

use gpui_kit::{AppContext, Context, Entity, TestAppContext, WindowHandle};
use raid_room_core::Plan;
use raid_room_sheets::{RoomReport, TakenPlan};
use raid_room_store::{LOCAL_ROOM, PlanMeta, Room, Storage, SyncedState, UiSettings};

use super::sheets::{Sent, SentPlan};
use super::tests::{click, frame, has, in_room, open, open_with, plan_report, small_plan};
use super::{Mode, PlannerView, Selection, Startup};

type Opened = (WindowHandle<gpui_kit::base::Root>, Entity<PlannerView>);

/// 保存してあるもの（`fill` で書く）から起動する
fn start(cx: &mut TestAppContext, fill: impl FnOnce(&Storage)) -> Opened {
    let storage = Storage::memory();
    fill(&storage);
    open_with(cx, Startup { offline: true, ..Startup::load(storage) })
}

fn titled(title: &str) -> Plan {
    Plan { title: title.into(), ..small_plan() }
}

/// 部屋 `room` と一度同期した、プラン `id` を置く
fn put_synced(s: &Storage, id: &str, room: &str, title: &str) {
    let plan = titled(title);
    s.save_plan_file(id, &plan).unwrap();
    let synced = Some(SyncedState { spreadsheet_id: room.into(), plan_json: plan.to_json() });
    s.save_meta(id, &PlanMeta { room: Some(room.into()), sheet_plan: Some(format!("s-{id}")), synced, ..Default::default() });
}

fn set_text(
    cx: &mut TestAppContext,
    window: WindowHandle<gpui_kit::base::Root>,
    input: Entity<gpui_kit::component::input::InputState>,
    text: &'static str,
) {
    cx.update_window(window.into(), |_, window, cx| input.update(cx, |s, cx| s.set_value(text, window, cx))).unwrap();
}

/// 開いている軽減表（変わっていない）だけを出した同期が、`report` で終わった
fn synced(v: &mut PlannerView, sheet: &str, plans: Vec<SentPlan>, report: RoomReport, cx: &mut Context<PlannerView>) {
    let sent = Sent { sheet: sheet.into(), schedule: v.room.schedule.clone(), plans };
    let done = v.room_synced(report, sent, cx);
    v.tell_sheet_result(done);
}

/// 初めて起動したら、部屋に入る・作る画面。作った覚えのない軽減表は出さない。見本は「自分だけ」で、消すと初めの画面に戻る
#[gpui_kit::test]
fn the_first_launch_asks_which_room(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |_| {});
    frame(cx, window);
    assert!(has(cx, window, "start") && !has(cx, window, "room"));
    view.read_with(cx, |v, _| assert!(v.mode == Mode::Start && v.plan_list.is_empty()));
    click(cx, window, "start-sample");
    frame(cx, window);
    assert!(has(cx, window, "room") && !has(cx, window, "start"));
    view.update(cx, |v, cx| {
        assert!(v.mode == Mode::Plan && v.room_id == LOCAL_ROOM && v.meta.room_id() == LOCAL_ROOM);
        v.delete_plan(cx);
        assert!(v.mode == Mode::Start && v.plan_id.is_empty() && v.storage.list_plans().is_empty());
    });
    frame(cx, window);
    // 軽減表も部屋もなくても、ログは見られ、初めの画面に戻れる
    click(cx, window, "start-log");
    frame(cx, window);
    assert!(view.read_with(cx, |v, _| v.mode == Mode::Log));
    click(cx, window, "room-start");
    assert!(view.read_with(cx, |v, _| v.mode == Mode::Start));
}

/// 名前やリンクが入っていなければ、ブラウザを開く前に知らせる
#[gpui_kit::test]
fn the_start_screen_checks_what_was_typed(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |_| {});
    frame(cx, window);
    for (button, text) in [("room-create", "名前を入れて"), ("room-join", "リンク")] {
        click(cx, window, button);
        assert!(view.read_with(cx, |v, _| v.sheets.busy.is_none() && v.sheets.msg.as_ref().is_some_and(|m| m.contains(text))));
        frame(cx, window);
        assert!(has(cx, window, "start-msg"));
    }
}

/// 前の版から上げたときは、手元の軽減表の部屋が一覧に入り、最後に開いていたものの部屋にいる
#[gpui_kit::test]
fn rooms_are_found_from_the_plans_of_the_older_version(cx: &mut TestAppContext) {
    let (_, view) = start(cx, |s| {
        for (id, room) in [("a", "r1"), ("b", "r2")] {
            put_synced(s, id, room, id);
            s.save_room(room, &Room { title: format!("部屋{room}"), ..Default::default() });
        }
        s.save_ui_settings(&UiSettings { current_plan: "a".into(), ..Default::default() });
    });
    view.read_with(cx, |v, _| {
        assert_eq!((v.room_id.as_str(), v.plan_id.as_str(), v.room_title()), ("r1", "a", "部屋r1"));
        let others = v.other_rooms();
        assert_eq!(others.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["部屋r2"]);
    });
}

/// 入った部屋は一覧に残り、1回で戻れる。一覧から外しても、軽減表は消えない
#[gpui_kit::test]
fn a_room_is_one_click_away_after_leaving(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |s| {
        put_synced(s, "a", "r1", "1層");
        put_synced(s, "b", "r2", "2層");
        s.save_ui_settings(&UiSettings { current_plan: "a".into(), ..Default::default() });
    });
    view.update(cx, |v, cx| assert!(v.enter_room("r2", cx) && v.plan.title == "2層"));
    cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| v.show_start(w, cx))).unwrap();
    frame(cx, window);
    click(cx, window, "start-room-r1");
    view.read_with(cx, |v, _| {
        assert!(v.room_id == "r1" && v.plan.title == "1層" && v.mode == Mode::Plan);
        let ui = v.storage.load_ui_settings();
        assert_eq!((ui.current_room.as_str(), ui.rooms), ("r1", Some(vec!["r1".into(), "r2".into()])));
    });
    cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| v.show_start(w, cx))).unwrap();
    frame(cx, window);
    click(cx, window, "start-forget-r2");
    view.read_with(cx, |v, _| {
        assert!(v.mode == Mode::Start && v.other_rooms().is_empty(), "外すだけで、入らない");
        assert!(v.storage.load_plan("b").is_ok());
    });
}

/// 招かれた部屋に入る: 軽減表がすべて手元にそろってから入る。それまでの「自分だけ」の軽減表は、そのまま残る
#[gpui_kit::test]
fn joining_brings_every_plan_of_the_room(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        let plans = ["1層", "2層"].map(|t| TakenPlan { key: None, report: plan_report(t, &titled(t)) });
        let report = RoomReport { title: "火曜固定".into(), plans: plans.into(), ..Default::default() };
        synced(v, "r1", Vec::new(), report, cx);
        assert_eq!((v.room_id.as_str(), v.room_title()), ("r1", "火曜固定"));
        assert!(v.plan_is_in_room() && !v.room_dirty(), "シートと同じ内容で始まる");
        let list = |room: &str| raid_room_store::plans_in(&v.plan_list, room).iter().map(|p| p.title.clone()).collect::<Vec<_>>();
        assert_eq!((list("r1"), list(LOCAL_ROOM)), (vec!["1層".to_string(), "2層".into()], vec!["テスト".into()]));
        assert_eq!(v.sheets.msg.as_deref(), Some("同期しました。"));
    });
    // 入る前に止まって何も取れていなければ、入らない
    view.update(cx, |v, cx| {
        let report = RoomReport { stop: Some(raid_room_sheets::RoomStop::Busy("D1".into())), ..Default::default() };
        synced(v, "r2", Vec::new(), report, cx);
        assert!(v.room_id == "r1" && v.sheets.msg.as_ref().is_some_and(|m| m.contains("D1")));
    });
    frame(cx, window);
}

/// 部屋には、いつも軽減表がある（作ったばかりの部屋も、すぐ同期できる）
#[gpui_kit::test]
fn a_new_room_starts_with_a_plan(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |s| s.save_room("new", &Room { title: "火曜固定".into(), ..Default::default() }));
    view.update(cx, |v, cx| assert!(v.enter_room("new", cx)));
    frame(cx, window);
    assert!(has(cx, window, "room-invite") && has(cx, window, "room-sync"));
    view.read_with(cx, |v, _| {
        assert_eq!((v.plan.title.as_str(), v.plan.members.len(), v.room_title()), ("新しい軽減表", 8, "火曜固定"));
        assert!(v.room_dirty() && v.meta.sheet_plan.is_some());
    });
}

/// 部屋の名前はアプリから変えられ、次の同期でシートの名前になる
#[gpui_kit::test]
fn the_room_can_be_renamed(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| in_room(v));
    frame(cx, window);
    let rename = |cx: &mut TestAppContext, name: &'static str| {
        let input = view.read_with(cx, |v, _| v.room_name.input.clone());
        set_text(cx, window, input, name);
        view.update(cx, |v, cx| v.commit_room_name(cx));
        frame(cx, window);
    };
    rename(cx, "木曜固定");
    view.read_with(cx, |v, _| {
        assert!(v.room_title() == "木曜固定" && v.room_dirty());
        assert_eq!(v.storage.load_room("sheet").new_title.as_deref(), Some("木曜固定"));
    });
    rename(cx, "固定A");
    view.read_with(cx, |v, _| assert!(v.room.new_title.is_none(), "元の名前に戻したら、変えない"));
    rename(cx, "木曜固定");
    view.update(cx, |v, cx| {
        synced(v, "sheet", Vec::new(), RoomReport { title: "木曜固定".into(), ..Default::default() }, cx);
        assert!(v.room.new_title.is_none() && v.room_title() == "木曜固定");
    });
}

/// 「自分だけ」と部屋のあいだを移せる。同期したものを外す・消すと、次の同期でシートからも消す
#[gpui_kit::test]
fn plans_can_be_shared_and_taken_back(cx: &mut TestAppContext) {
    let (_, view) = start(cx, |s| {
        put_synced(s, "a", "r1", "1層");
        put_synced(s, "b", "r1", "2層");
        s.save_ui_settings(&UiSettings { current_plan: "a".into(), ..Default::default() });
    });
    view.update(cx, |v, cx| {
        v.share_plan(false, cx);
        let removed = |v: &PlannerView| v.storage.load_room("r1").removed.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert!(!v.plan_is_in_room() && v.room_id == "r1" && v.room_dirty(), "部屋にはいたまま");
        assert_eq!(removed(v), ["s-a"]);
        v.share_plan(true, cx);
        assert!(v.plan_is_in_room() && v.meta.synced.is_some() && removed(v).is_empty(), "同期の前なら、外さなかったことになる");
        assert_eq!(v.meta.sheet_plan.as_deref(), Some("s-a"));
        v.share_plan(false, cx);
        assert!(v.open_plan("b".into(), v.storage.load_plan("b").unwrap(), cx));
        v.delete_plan(cx);
        assert_eq!(removed(v), ["s-a", "s-b"]);
        assert!(v.plan_is_in_room() && v.plan.title == "新しい軽減表", "部屋にはいつも1つある");
        // シートから消し終わったら忘れる。ほかの人が直していたものは、残したと知らせる
        let report = RoomReport { removed: vec!["s-a".into()], kept: vec![("s-b".into(), "2層".into())], ..Default::default() };
        synced(v, "r1", Vec::new(), report, cx);
        assert!(removed(v).is_empty() && v.sheets.warnings.iter().any(|w| w.contains("2層")), "{:?}", v.sheets.warnings);
    });
}

/// ほかの人が部屋から消した軽減表は、手元に「自分だけ」で残し、知らせる
#[gpui_kit::test]
fn a_plan_removed_by_others_stays_with_me(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        let sent = vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true, renames: Vec::new() }];
        let report = RoomReport { title: "固定A".into(), gone: vec![v.plan_id.clone()], ..Default::default() };
        synced(v, "sheet", sent, report, cx);
        assert!(!v.plan_is_in_room() && v.plan.title == "テスト" && v.sheets.unread);
        assert!(v.sheets.warnings[0].contains("自分だけ"), "{:?}", v.sheets.warnings);
    });
}

/// 部屋にいるまま「自分だけ」の軽減表を直しても、部屋の日程のメンバーは変わらない
#[gpui_kit::test]
fn a_private_plan_does_not_touch_the_room(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
        v.room.schedule.set_reply(&day, "MT", Some(raid_room_core::Attend::Yes));
        v.save_room();
        v.open_sample(cx);
        assert!(v.room_id == "sheet" && !v.plan_is_in_room());
        assert_eq!(v.schedule_members(), ["MT", "H1"]);
        v.duplicate_plan(cx);
        assert!(!v.plan_is_in_room(), "「自分だけ」のコピーも「自分だけ」");
        v.new_plan(8, cx);
        assert!(v.plan_is_in_room(), "左の列の「足す」は、部屋に足す");
    });
    frame(cx, window);
}

/// 列を畳んでも、軽減表・日程・ログ・同期に行ける
#[gpui_kit::test]
fn the_folded_column_still_leads_everywhere(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| in_room(v));
    click(cx, window, "room-narrow");
    frame(cx, window);
    assert!(!has(cx, window, "room") && has(cx, window, "room-sync"));
    for (id, mode) in [("mode-schedule", Mode::Schedule), ("mode-log", Mode::Log), ("mode-plan", Mode::Plan)] {
        click(cx, window, id);
        assert!(view.read_with(cx, |v, _| v.mode == mode && v.selection == Selection::None));
    }
    assert!(view.read_with(cx, |v, _| v.storage.load_ui_settings().narrow_room));
    click(cx, window, "room-narrow");
    frame(cx, window);
    assert!(has(cx, window, "room"));
}

/// 前の版で、部屋とは別に出していた練習日は、上げたあとも足すか聞く。答えるまでは、開き直しても聞く
#[gpui_kit::test]
fn sessions_kept_outside_the_room_are_offered_after_the_upgrade(cx: &mut TestAppContext) {
    let storage = Storage::memory();
    put_synced(&storage, "a", "r1", "1層");
    let mut local = Room::default();
    local.schedule.add("2090-01-08", "21:00", "", "t");
    storage.save_room(LOCAL_ROOM, &local);
    storage.save_ui_settings(&UiSettings { current_plan: "a".into(), ..Default::default() });
    Startup::load(storage.clone());
    let (window, view) = open_with(cx, Startup { offline: true, ..Startup::load(storage) });
    click(cx, window, "mode-schedule");
    frame(cx, window);
    click(cx, window, "left-behind-add");
    view.read_with(cx, |v, _| {
        assert_eq!((v.room.schedule.sessions.len(), v.left_behind().len()), (1, 0));
        assert!(v.storage.load_room("r1").left_behind.sessions.is_empty());
    });
}

/// 2つのウィンドウで別々の軽減表を消しても、どちらも部屋から消える
#[gpui_kit::test]
fn removals_from_two_windows_add_up(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        in_room(v);
        let r = |id: &str| raid_room_store::RemovedPlan { id: id.into(), plan_json: String::new() };
        let mut other = v.room.clone();
        other.removed.push(r("x"));
        v.storage.save_room("sheet", &other);
        v.room.removed.push(r("y"));
        v.save_room();
        assert_eq!(v.storage.load_room("sheet").removed, [r("x"), r("y")]);
    });
}

/// 軽減表の名前は、書いてからメニューの外を押すと変わる
#[gpui_kit::test]
fn a_plan_name_is_kept_when_clicking_away(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    click(cx, window, "plan-menu-btn");
    frame(cx, window);
    let input = view.read_with(cx, |v, _| v.plan_title.input.clone());
    set_text(cx, window, input, "2層（本番）");
    frame(cx, window);
    click(cx, window, "mode-schedule");
    view.read_with(cx, |v, _| assert_eq!(v.plan.title, "2層（本番）"));
}

fn person(id: &str, name: &str, job: &str) -> raid_room_core::Person {
    raid_room_core::Person { id: id.into(), name: name.into(), job: job.into() }
}

/// 部屋には MT・H1・D1 がいて、開いている軽減表には MT と H1 が入っている。MT は出欠に答えている
fn room_of_three(v: &mut PlannerView) {
    in_room(v);
    v.room.people = vec![person("a", "MT", "暗黒騎士"), person("b", "H1", "白魔道士"), person("c", "D1", "忍者")];
    let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
    v.room.schedule.set_reply(&day, "MT", Some(raid_room_core::Attend::Yes));
    v.save_room();
    let synced = SyncedState { spreadsheet_id: "sheet".into(), plan_json: v.plan.to_json() };
    v.meta.synced = Some(synced);
    v.storage.save_meta(&v.plan_id, &v.meta);
    v.refresh_plan_list();
}

/// 枠の人は、部屋のほかのメンバーと入れ替えられる。前の人の名前が変わったことにはしない
#[gpui_kit::test]
fn a_seat_is_given_to_another_member_of_the_room(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        room_of_three(v);
        v.ui.me.insert("sheet".into(), "MT".into());
        v.selection = Selection::Member("m1".into());
    });
    frame(cx, window);
    assert!(!has(cx, window, "swap-H1"), "もう入っている人は出さない");
    click(cx, window, "swap-D1");
    frame(cx, window);
    assert!(has(cx, window, "swap-MT") && !has(cx, window, "swap-D1"), "替わった人を戻せる");
    view.update(cx, |v, cx| {
        assert_eq!((v.plan.members[0].name.as_str(), v.plan.members[0].job.as_str()), ("D1", "NIN"));
        assert_eq!(v.schedule_members(), ["MT", "H1", "D1"]);
        assert_eq!(v.my_name(), Some("MT"));
        assert!(v.room.schedule.sessions[0].replies.contains_key("MT"));
        // 同期しても、MT が D1 になったことにはならない
        let base = Plan::from_json(&v.meta.synced.as_ref().unwrap().plan_json).unwrap();
        let sent = SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true, renames: base.renames_to(&v.plan) };
        let report = RoomReport {
            title: "固定A".into(),
            schedule: Some(v.room.schedule.clone()),
            people: Some(v.room.people.clone()),
            ..Default::default()
        };
        synced(v, "sheet", vec![sent], report, cx);
        assert_eq!(v.my_name(), Some("MT"));
        assert!(v.room.schedule.sessions[0].replies.contains_key("MT"));
    });
}

/// 名前の欄に、部屋のほかの人の名前を入れたら交代。いない名前なら、その人の名前が変わる
#[gpui_kit::test]
fn typing_a_name_is_a_swap_only_for_a_known_member(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| room_of_three(v));
    let rename = |cx: &mut TestAppContext, name: &'static str| {
        view.update(cx, |v, _| v.selection = Selection::Member("m1".into()));
        frame(cx, window);
        let input = view.read_with(cx, |v, _| v.member_name.input.clone());
        set_text(cx, window, input, name);
        view.update(cx, |v, cx| {
            v.commit_member_name(cx);
            let replies = &v.room.schedule.sessions[0].replies;
            (replies.keys().cloned().collect::<Vec<_>>(), v.schedule_members())
        })
    };
    assert_eq!(rename(cx, "D1"), (vec!["MT".to_string()], vec!["MT".to_string(), "H1".into(), "D1".into()]));
    view.update(cx, |v, cx| v.undo(cx));
    assert_eq!(rename(cx, "ST"), (vec!["ST".to_string()], vec!["ST".to_string(), "H1".into(), "D1".into()]));
}

/// シートでメンバーの名前が変わったら、出欠と「自分」も変わる。どの軽減表にも入っていない人でも
#[gpui_kit::test]
fn a_member_renamed_in_the_sheet_keeps_the_replies(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let day = v.room.schedule.sessions[0].id.clone();
        v.room.schedule.set_reply(&day, "D1", Some(raid_room_core::Attend::No));
        v.ui.me.insert("sheet".into(), "D1".into());
        let mut there = v.room.schedule.clone();
        there.rename_members(&[("D1".into(), "D9".into())]);
        let mut people = v.room.people.clone();
        people[2].name = "D9".into();
        let report = RoomReport { title: "固定A".into(), schedule: Some(there), people: Some(people), ..Default::default() };
        synced(v, "sheet", Vec::new(), report, cx);
        assert_eq!(v.my_name(), Some("D9"));
        assert_eq!(v.schedule_members(), ["MT", "H1", "D9"]);
        assert_eq!(v.room.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["D9", "MT"]);
        assert_eq!(v.storage.load_room("sheet").people[2].name, "D9", "次に開いても覚えている");
    });
}

/// 新しい軽減表には、部屋のメンバーがロールに合わせて入る。「自分だけ」はひな形のまま
#[gpui_kit::test]
fn a_new_plan_starts_with_the_members_of_the_room(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.new_plan(4, cx);
        assert_eq!(v.plan.members, raid_room_core::blank_plan(4, "").members);
        assert!(v.open_plan(v.plan_list.iter().find(|p| p.title == "テスト").unwrap().id.clone(), small_plan(), cx));
        room_of_three(v);
        v.new_plan(4, cx);
        let seats: Vec<_> = v.plan.members.iter().map(|m| (m.name.as_str(), m.job.as_str())).collect();
        assert_eq!(seats, [("MT", "DRK"), ("H1", "WHM"), ("D1", "NIN"), ("D2", "")]);
    });
}
