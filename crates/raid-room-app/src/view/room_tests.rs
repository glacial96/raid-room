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
    let sent = Sent {
        sheet: sheet.into(),
        schedule: v.room.schedule.clone(),
        names: v.room.names.clone(),
        left: v.room.left.clone(),
        order: v.room.order.clone(),
        plans,
    };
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
        let list = |room: &str| raid_room_store::plans_in(&v.plan_list, room, &[]).iter().map(|p| p.title.clone()).collect::<Vec<_>>();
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
        let sent = vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true }];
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
        assert!(v.plan_is_in_room(), "左の列の「追加する」は、部屋に足す");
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
    v.follow_room();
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
        let sent = SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true };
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
            assert_eq!(v.status.contains("部屋のメンバー「MT」の名前を"), name == "ST", "{}", v.status);
            let replies = &v.room.schedule.sessions[0].replies;
            (replies.keys().cloned().collect::<Vec<_>>(), v.schedule_members())
        })
    };
    assert_eq!(rename(cx, "D1"), (vec!["MT".to_string()], vec!["MT".to_string(), "H1".into(), "D1".into()]));
    view.update(cx, |v, cx| v.undo(cx));
    assert_eq!(rename(cx, "ST"), (vec!["ST".to_string()], vec!["ST".to_string(), "H1".into(), "D1".into()]));
}

/// 名前の欄で交代しても、交代のボタンと同じ（ジョブはその人のもの、前の人の最大 HP は消す）。
/// まだ同期していない人とも交代できる
#[gpui_kit::test]
fn typing_a_known_name_is_the_same_as_the_swap_button(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        room_of_three(v);
        v.plan.members[0].max_hp = Some(200_000);
        v.room_people.push(person("", "助っ人", "賢者"));
        v.selection = Selection::Member("m1".into());
    });
    frame(cx, window);
    assert!(has(cx, window, "swap-D1") && has(cx, window, "swap-助っ人"));
    let input = view.read_with(cx, |v, _| v.member_name.input.clone());
    set_text(cx, window, input, "D1");
    view.update(cx, |v, cx| {
        v.commit_member_name(cx);
        let m = &v.plan.members[0];
        assert_eq!((m.name.as_str(), m.job.as_str(), m.max_hp), ("D1", "NIN", None));
    });
}

/// ログで置き換えた軽減表には、部屋の人の名前が入る。枠は前のものの改名にならない
#[gpui_kit::test]
fn a_log_that_replaces_the_plan_keeps_the_people(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mut log = small_plan();
        for (m, (name, job)) in log.members.iter_mut().zip([("ログの人", "NIN"), ("ログの人2", "WHM")]) {
            (m.name, m.job) = (name.into(), job.into());
        }
        let old = v.plan.clone();
        v.apply_import(log, super::ImportMode::Replace, cx);
        assert_eq!((v.plan.members[0].name.as_str(), v.plan.members[1].name.as_str()), ("D1", "H1"));
        assert!(old.renames_to(&v.plan).is_empty());
        assert!(v.plan.placements.iter().all(|p| v.plan.member(&p.member_id).is_some()));
    });
}

/// 同期を待つあいだに直した「自分」の名前は、取り込んだあとも直したまま。次の同期で書く
#[gpui_kit::test]
fn a_name_changed_during_a_sync_is_kept(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.ui.me.insert("sheet".into(), "MT".into());
        let there = v.room.schedule.clone();
        let sent = Sent {
            sheet: "sheet".into(),
            schedule: there.clone(),
            plans: vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true }],
            ..Default::default()
        };
        v.name_seat("m1", "まあ".into(), cx);
        let mut people = v.room.people.clone();
        people[1].name = "H9".into();
        let report = RoomReport { title: "固定A".into(), schedule: Some(there), people: Some(people), ..Default::default() };
        v.room_synced(report, sent, cx);
        assert_eq!(v.my_name(), Some("まあ"));
        assert_eq!(v.room.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["まあ"]);
        assert_eq!(v.plan.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["まあ", "H9"]);
        assert_eq!(v.schedule_members(), ["まあ", "H9", "D1"]);
        assert!(v.room.names.len() == 1 && v.room_dirty());
    });
}

/// 直した名前は、元に戻すと、出欠と「自分」も戻る。替わった人の枠は、その人の今の名前になる
#[gpui_kit::test]
fn undoing_a_rename_or_a_swap_follows_the_person(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.ui.me.insert("sheet".into(), "MT".into());
        let reply = |v: &PlannerView| v.room.schedule.sessions[0].replies.keys().cloned().collect::<Vec<_>>();
        v.name_seat("m1", "まあ".into(), cx);
        assert_eq!((reply(v), v.my_name()), (vec!["まあ".to_string()], Some("まあ")));
        // 直したあとに交代しても、直した名前と出欠は本人のもの
        v.name_seat("m1", "D1".into(), cx);
        assert_eq!((reply(v), v.schedule_members()), (vec!["まあ".into()], vec!["まあ".into(), "H1".into(), "D1".into()]));
        v.undo(cx);
        assert_eq!((v.plan.members[0].name.as_str(), reply(v)), ("まあ", vec!["まあ".into()]));
        v.undo(cx);
        assert_eq!((v.plan.members[0].name.as_str(), reply(v), v.my_name()), ("MT", vec!["MT".into()], Some("MT")));
        assert!(v.room.names.is_empty());
        v.redo(cx);
        v.redo(cx);
        assert_eq!((v.plan.members[0].name.as_str(), reply(v), v.my_name()), ("D1", vec!["まあ".into()], Some("まあ")));
    });
}

/// 枠を消した人は、ほかの軽減表にもいなければ、部屋のメンバーからも外れる。元に戻せば戻る。交代しただけなら残る
#[gpui_kit::test]
fn a_removed_seat_takes_the_person_out_of_the_room(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.remove_member("m2", cx);
        v.refresh_plan_list();
        assert_eq!((v.schedule_members(), v.room.left.clone()), (vec!["MT".to_string(), "D1".into()], vec!["b".to_string()]));
        assert!(v.room_dirty());
        v.undo(cx);
        v.refresh_plan_list();
        assert_eq!((v.schedule_members().len(), v.room.left.len()), (3, 0));
        v.name_seat("m2", "D1".into(), cx);
        assert_eq!((v.schedule_members().len(), v.room.left.len()), (3, 0));
        // もう入っている人の名前にはできない
        v.name_seat("m2", "MT".into(), cx);
        assert_eq!(v.plan.members[1].name, "D1");
        assert!(v.status.contains("もうこの軽減表に参加"), "{}", v.status);
    });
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

/// `from` を引っぱって `to` に落とす
fn drag(cx: &mut TestAppContext, window: WindowHandle<gpui_kit::base::Root>, from: &'static str, to: &'static str) {
    cx.update_window(window.into(), |_, w, cx| gpui_kit::test::TestWindowExt::drag_to(w, from, to, cx)).unwrap();
}

/// 左の列の軽減表は、引っぱって並べ替えられる。部屋の順は次の同期で送り、同期の結果の順にそろう。「自分だけ」はこの PC だけ
#[gpui_kit::test]
fn plans_are_sorted_by_dragging(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |s| {
        for (id, title) in [("plan-1", "4層"), ("plan-2", "1層"), ("plan-3", "2層")] {
            put_synced(s, id, "r1", title);
        }
        for id in ["plan-8", "plan-9"] {
            s.save_plan_file(id, &titled(id)).unwrap();
            s.save_meta(id, &super::plans::private_meta());
        }
        s.save_ui_settings(&UiSettings { current_plan: "plan-1".into(), ..Default::default() });
    });
    let shown = |cx: &mut TestAppContext, private: bool| {
        view.read_with(cx, |v, _| v.plans_shown(private).iter().map(|p| p.id.clone()).collect::<Vec<_>>())
    };
    assert!(view.read_with(cx, |v, _| !v.room_dirty()));
    drag(cx, window, "plan-plan-1", "plan-plan-3");
    assert_eq!(shown(cx, false), ["plan-2", "plan-3", "plan-1"]);
    assert!(view.read_with(cx, |v, _| v.plan_id == "plan-1" && v.room_dirty() && v.storage.load_room("r1").order_changed));
    drag(cx, window, "plan-plan-1", "plan-plan-2");
    assert_eq!(shown(cx, false), ["plan-1", "plan-2", "plan-3"]);
    drag(cx, window, "plan-plan-1", "plans-private");
    assert_eq!(shown(cx, false), ["plan-2", "plan-3", "plan-1"], "一覧の下に落とすと、いちばん後ろ");
    // 部屋と「自分だけ」のあいだは動かない
    drag(cx, window, "plan-plan-8", "plan-plan-2");
    assert_eq!(shown(cx, false).len() + shown(cx, true).len(), 5);
    drag(cx, window, "plan-plan-8", "plan-plan-9");
    assert_eq!(shown(cx, true), ["plan-9", "plan-8"]);
    drag(cx, window, "plan-plan-8", "plans-private");
    assert_eq!(shown(cx, true), ["plan-8", "plan-9"], "見出しに落とすと、そのすぐ下");
    drag(cx, window, "plan-plan-8", "plans-end");
    drag(cx, window, "plan-plan-2", "plans-end");
    assert_eq!((shown(cx, false)[0].as_str(), shown(cx, true)[1].as_str()), ("plan-2", "plan-8"), "下の空きは、すぐ上の「自分だけ」のもの");
    view.update(cx, |v, cx| {
        assert_eq!(v.storage.load_ui_settings().private_order, ["plan-9", "plan-8"]);
        let order = |ids: [&str; 3]| Some(ids.map(|n| format!("s-plan-{n}")).to_vec());
        // 待つあいだに並べ替えたら、その順のまま、まだ同期していないものとして残る
        let sent = Sent { sheet: "r1".into(), ..Default::default() };
        v.room_synced(RoomReport { order: order(["1", "2", "3"]), ..Default::default() }, sent, cx);
        assert!(v.room.order == ["plan-2", "plan-3", "plan-1"] && v.room_dirty());
        synced(v, "r1", Vec::new(), RoomReport { order: order(["3", "1", "2"]), ..Default::default() }, cx);
        assert!(v.room.order == ["plan-3", "plan-1", "plan-2"] && !v.room_dirty());
    });
}

/// 部屋のリンクは見えていて、コピーできる
#[gpui_kit::test]
fn the_invite_link_can_be_copied(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    assert!(!has(cx, window, "room-invite"), "部屋に入っていなければ出さない");
    view.update(cx, |v, _| in_room(v));
    frame(cx, window);
    assert!(has(cx, window, "invite-open"));
    click(cx, window, "invite-copy");
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("https://docs.google.com/spreadsheets/d/sheet/edit"));
}

/// 続けて追加した軽減表は、どれを開いていても、左の列の順にシートへ送る。同期したことのあるものは、開いているものが先
#[gpui_kit::test]
fn new_plans_are_sent_in_the_order_shown(cx: &mut TestAppContext) {
    let (_, view) = start(cx, |s| {
        for id in ["plan-1", "plan-2"] {
            put_synced(s, id, "r1", id);
        }
        for id in ["plan-3", "plan-4"] {
            s.save_plan_file(id, &titled(id)).unwrap();
            s.save_meta(id, &PlanMeta { room: Some("r1".into()), ..Default::default() });
        }
        s.save_ui_settings(&UiSettings { current_plan: "plan-4".into(), ..Default::default() });
    });
    view.update(cx, |v, cx| {
        let sent = |v: &mut PlannerView, order: &[String]| v.plans_to_sync("r1", order).into_iter().map(|p| p.key).collect::<Vec<_>>();
        assert_eq!(sent(v, &[]), ["plan-1", "plan-2", "plan-3", "plan-4"]);
        assert_eq!(sent(v, &["plan-4".into(), "plan-1".into()]), ["plan-4", "plan-1", "plan-2", "plan-3"]);
        assert!(v.open_plan("plan-2".into(), titled("plan-2"), cx));
        assert_eq!(sent(v, &[]), ["plan-2", "plan-1", "plan-3", "plan-4"]);
    });
}

/// ウィンドウを2つ開いていても、並べ替えたほうの順が残り、同期したほうの順にそろう
#[gpui_kit::test]
fn the_order_is_shared_between_windows(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        in_room(v);
        let set = |r: &mut Room, id: &str, changed: bool| (r.order, r.order_changed) = (vec![id.into()], changed);
        let is = |v: &PlannerView, id: &str, changed: bool| {
            let file = v.storage.load_room("sheet");
            v.room.order == [id] && v.room.order_changed == changed && file.order == v.room.order && file.order_changed == changed
        };
        let write = |v: &PlannerView, id: &str, changed: bool| {
            let mut other = v.storage.load_room("sheet");
            set(&mut other, id, changed);
            v.storage.save_room("sheet", &other);
        };
        write(v, "a", true);
        v.save_room();
        assert!(is(v, "a", true), "ほかのウィンドウで並べ替えた");
        write(v, "a", false);
        v.save_room();
        assert!(is(v, "a", false), "ほかのウィンドウで同期した");
        write(v, "b", true);
        set(&mut v.room, "c", false);
        v.save_room();
        assert!(is(v, "b", true), "同期を待つあいだに、ほかのウィンドウで並べ替えた");
        write(v, "a", false);
        set(&mut v.room, "d", true);
        v.save_room();
        assert!(is(v, "d", true), "このウィンドウで並べ替えたばかり");
    });
}

/// 初めて人の ID が付く同期（作ったばかりの部屋）を待つあいだに直した名前・交代・消した枠は、そのまま残る
#[gpui_kit::test]
fn edits_during_the_first_sync_are_kept(cx: &mut TestAppContext) {
    for what in ["改名", "交代", "削除", "ジョブ", "前に改名"] {
        let (_, view) = open(cx, small_plan());
        view.update(cx, |v, cx| {
            in_room(v);
            let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
            v.room.schedule.set_reply(&day, "MT", Some(raid_room_core::Attend::Yes));
            v.ui.me.insert("sheet".into(), "MT".into());
            if what == "前に改名" {
                v.name_seat("m1", "まあ".into(), cx);
            }
            let there = v.room.schedule.clone();
            let sent = Sent {
                sheet: "sheet".into(),
                schedule: there.clone(),
                plans: vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: false }],
                ..Default::default()
            };
            let people = vec![person("a", &v.plan.members[0].name, "暗黒騎士"), person("b", "H1", "白魔道士"), person("c", "D1", "忍者")];
            let mut done = v.plan.clone();
            assert!(done.follow_people(&people));
            match what {
                "改名" => v.name_seat("m1", "まあ".into(), cx),
                "交代" => v.replace_member("m1", &person("", "D1", "忍者"), cx),
                "削除" => v.remove_member("m2", cx),
                "ジョブ" => v.set_member_job("m2", "SGE", cx),
                _ => {}
            }
            let report = raid_room_sheets::SyncReport {
                plan_id: "p".into(),
                sheet_title: String::new(),
                plan: done,
                schedule: there.clone(),
                people: people.clone(),
                sheet_edits: Default::default(),
                notes: Vec::new(),
                pending: Vec::new(),
            };
            let report = RoomReport {
                title: "固定A".into(),
                plans: vec![raid_room_sheets::TakenPlan { key: Some(v.plan_id.clone()), report }],
                schedule: Some(there),
                people: Some(people),
                ..Default::default()
            };
            v.room_synced(report, sent, cx);
            assert!(v.sheets.warnings.is_empty(), "{what} {:?}", v.sheets.warnings);
            let seats: Vec<_> = v.plan.members.iter().map(|m| (m.person.as_str(), m.name.as_str(), m.job.as_str())).collect();
            let replies: Vec<_> = v.room.schedule.sessions[0].replies.keys().map(String::as_str).collect();
            let me = v.my_name().unwrap();
            match what {
                "改名" => assert_eq!((seats[0], replies, me), (("a", "まあ", "DRK"), vec!["まあ"], "まあ")),
                "交代" => assert_eq!((seats[0], replies, me), (("c", "D1", "NIN"), vec!["MT"], "MT")),
                "削除" => assert_eq!((seats.len(), v.room.left.clone()), (1, vec!["b".to_string()])),
                "ジョブ" => assert_eq!(seats[1], ("b", "H1", "SGE")),
                _ => {
                    // 同期の前に直した名前も、元に戻せる
                    v.undo(cx);
                    let seat = &v.plan.members[0];
                    assert_eq!((seat.person.as_str(), seat.name.as_str(), v.my_name()), ("a", "MT", Some("MT")));
                    assert_eq!(v.room.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["MT"]);
                }
            }
        });
    }
}

/// 枠を消したばかりの人の名前を、ほかの枠に書いたら、その人との交代
#[gpui_kit::test]
fn typing_the_name_of_someone_just_removed_is_a_swap(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.remove_member("m2", cx);
        v.refresh_plan_list();
        v.name_seat("m1", "H1".into(), cx);
        assert_eq!((v.plan.members[0].person.as_str(), v.plan.members[0].job.as_str()), ("b", "WHM"));
        assert!(v.room.names.is_empty() && v.room.left.is_empty());
        assert!(v.room.schedule.sessions[0].replies.contains_key("MT"));
    });
}

/// ログで置き換えて増えた枠を元に戻しても、その人は部屋から外れない
#[gpui_kit::test]
fn undoing_a_replace_keeps_the_people(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mut log = small_plan();
        log.members.push(raid_room_core::Member::with_job("m3", "だれか", "NIN"));
        v.apply_import(log, super::ImportMode::Replace, cx);
        assert_eq!(v.plan.members.len(), 3);
        v.undo(cx);
        assert_eq!((v.plan.members.len(), v.room.left.len()), (2, 0));
    });
}

/// ウィンドウが2つのとき: 1つが同期するあいだに、もう1つで同じ人の名前をまた直した。前の名前のまま答えた出欠も、同じ人のもの
#[gpui_kit::test]
fn names_changed_in_two_windows_meet(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.name_seat("m1", "X".into(), cx);
        // もう1つのウィンドウが X を Z に直す
        let mut other = v.storage.load_room("sheet");
        other.names.insert("a".into(), "Z".into());
        other.schedule.rename_members(&[("X".into(), "Z".into())]);
        v.storage.save_room("sheet", &other);
        // このウィンドウは X を書き終えて、X のまま答えを直す
        v.room.people[0].name = "X".into();
        v.room.names.clear();
        let day = v.room.schedule.sessions[0].id.clone();
        v.room.schedule.set_reply(&day, "X", Some(raid_room_core::Attend::No));
        v.save_room();
        let replies = &v.room.schedule.sessions[0].replies;
        assert_eq!((replies.len(), replies["Z"].status), (1, raid_room_core::Attend::No));
        assert_eq!((v.shown_people()[0].name.as_str(), v.plan.members[0].name.as_str()), ("Z", "Z"));
    });
}
