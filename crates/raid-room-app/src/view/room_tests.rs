//! 部屋に入る・作る・移る、軽減表を部屋に出す・外す操作のテスト（docs/specs/rooms.md）

use gpui_kit::{AppContext, Context, Entity, TestAppContext, WindowHandle};
use raid_room_core::Plan;
use raid_room_sheets::{RoomReport, TakenPlan};
use raid_room_store::{LOCAL_ROOM, PlanMeta, Room, Storage, SyncedState, UiSettings};

use super::people_tests::person;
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

pub(super) fn set_text(
    cx: &mut TestAppContext,
    window: WindowHandle<gpui_kit::base::Root>,
    input: Entity<gpui_kit::component::input::InputState>,
    text: &'static str,
) {
    cx.update_window(window.into(), |_, window, cx| input.update(cx, |s, cx| s.set_value(text, window, cx))).unwrap();
}

/// 開いている軽減表（変わっていない）だけを出した同期が、`report` で終わった
pub(super) fn synced(v: &mut PlannerView, sheet: &str, plans: Vec<SentPlan>, report: RoomReport, cx: &mut Context<PlannerView>) {
    let sent = Sent {
        sheet: sheet.into(),
        schedule: v.room.schedule.clone(),
        people: v.room.members().to_vec(),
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
        v.delete_plan(&v.plan_id.clone(), cx);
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
            s.save_room(room, &Room { title: format!("部屋{room}"), ..Default::default() }).unwrap();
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
    let (window, view) = start(cx, |s| s.save_room("new", &Room { title: "火曜固定".into(), ..Default::default() }).unwrap());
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
        v.share_plan(&v.plan_id.clone(), false, cx);
        let removed = |v: &PlannerView| v.storage.load_room("r1").removed.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert!(!v.plan_is_in_room() && v.room_id == "r1" && v.room_dirty(), "部屋にはいたまま");
        assert_eq!(removed(v), ["s-a"]);
        v.share_plan(&v.plan_id.clone(), true, cx);
        assert!(v.plan_is_in_room() && v.meta.synced.is_some() && removed(v).is_empty(), "同期の前なら、外さなかったことになる");
        assert_eq!(v.meta.sheet_plan.as_deref(), Some("s-a"));
        v.share_plan(&v.plan_id.clone(), false, cx);
        assert!(v.open_plan("b".into(), v.storage.load_plan("b").unwrap(), cx));
        v.delete_plan(&v.plan_id.clone(), cx);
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

/// 左の列の「…」から、開いていない軽減表を消せる。見ている軽減表と、その「元に戻す」はそのまま
#[gpui_kit::test]
fn a_plan_is_deleted_from_its_row(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |s| {
        put_synced(s, "plan-1", "r1", "1層");
        put_synced(s, "plan-2", "r1", "2層");
        s.save_plan_file("plan-3", &titled("練習")).unwrap();
        s.save_meta("plan-3", &PlanMeta { room: Some(LOCAL_ROOM.into()), ..Default::default() });
        s.save_ui_settings(&UiSettings { current_plan: "plan-1".into(), ..Default::default() });
    });
    frame(cx, window);
    let titles = |v: &PlannerView| v.plan_list.iter().map(|p| p.title.clone()).collect::<Vec<_>>();
    view.update(cx, |v, cx| {
        assert_eq!((v.plan_id.as_str(), v.room_id.as_str()), ("plan-1", "r1"));
        // 確認を出しても、ほかの行には出ない
        v.confirm_delete = Some("plan-2".into());
        v.delete_plan("plan-2", cx);
        assert_eq!((v.plan_id.as_str(), v.plan.title.as_str()), ("plan-1", "1層"));
        assert!(!titles(v).contains(&"2層".to_string()) && v.confirm_delete.is_none());
        assert_eq!(v.storage.load_room("r1").removed.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["s-plan-2"]);
        v.delete_plan("plan-3", cx);
        assert_eq!((titles(v), v.room.removed.len()), (vec!["1層".to_string()], 1), "自分だけのものは、部屋に関係しない");
        assert_eq!(v.plan_id, "plan-1");
    });
}

/// 左の列の「…」から、開いていない軽減表を自分だけにする・部屋に出す・複製する
#[gpui_kit::test]
fn a_plan_is_moved_and_copied_from_its_row(cx: &mut TestAppContext) {
    let (_, view) = start(cx, |s| {
        put_synced(s, "plan-1", "r1", "1層");
        put_synced(s, "plan-2", "r1", "2層");
        s.save_ui_settings(&UiSettings { current_plan: "plan-1".into(), ..Default::default() });
    });
    view.update(cx, |v, cx| {
        let room_of = |v: &PlannerView, id: &str| v.storage.load_meta(id).room_id().to_string();
        v.share_plan("plan-2", false, cx);
        assert_eq!((room_of(v, "plan-2").as_str(), v.room.removed.len()), (LOCAL_ROOM, 1));
        assert!(v.plan_id == "plan-1" && v.plan_is_in_room());
        v.share_plan("plan-2", true, cx);
        let meta = v.storage.load_meta("plan-2");
        assert!(meta.room_id() == "r1" && meta.synced.is_some() && v.room.removed.is_empty());
        assert_eq!(meta.sheet_plan.as_deref(), Some("s-plan-2"));
        v.duplicate_plan("plan-2", cx);
        assert!(v.plan.title == "2層（コピー）" && v.plan_is_in_room());
    });
}

/// アプリが作った空の軽減表は、手つかずなら、別の軽減表を追加したときに消える。触ったものと、人が作ったものは残る
#[gpui_kit::test]
fn an_untouched_blank_plan_goes_away(cx: &mut TestAppContext) {
    for touched in [false, true] {
        let (_, view) = start(cx, |s| {
            put_synced(s, "plan-1", "r1", "1層");
            s.save_ui_settings(&UiSettings { current_plan: "plan-1".into(), ..Default::default() });
        });
        view.update(cx, |v, cx| {
            v.delete_plan("plan-1", cx);
            let blank = v.plan_id.clone();
            assert!(v.meta.auto && v.is_untouched(&v.plan_id, cx));
            if touched {
                v.plan.title = "4層".into();
                v.changed(cx);
            }
            v.new_plan(4, cx);
            let mine = v.plan_id.clone();
            assert_eq!(v.storage.load_plan_file(&blank).is_some(), touched);
            v.new_plan(8, cx);
            assert!(v.storage.load_plan_file(&mine).is_some(), "人が足した空の軽減表は消さない");
        });
    }
}

/// ほかの人の部屋で、手つかずの空の軽減表が消えたら、「自分だけ」に残さない。見ている画面は変えない
#[gpui_kit::test]
fn an_untouched_plan_removed_by_others_is_not_kept(cx: &mut TestAppContext) {
    let (_, view) = start(cx, |s| {
        put_synced(s, "plan-1", "r1", "1層");
        put_synced(s, "plan-2", "r1", "2層");
        let skills = raid_room_core::SkillLibrary::bundled();
        let blank = raid_room_core::blank_plan(8, &skills.latest().game_version);
        s.save_plan_file("plan-2", &blank).unwrap();
        s.save_ui_settings(&UiSettings { current_plan: "plan-2".into(), ..Default::default() });
    });
    view.update(cx, |v, cx| {
        assert!(v.plan_id == "plan-2" && v.is_untouched(&v.plan_id, cx));
        v.mode = Mode::Schedule;
        let sent = vec![SentPlan { id: "plan-2".into(), plan: v.plan.clone(), had_base: true }];
        let report = RoomReport { title: "固定A".into(), gone: vec!["plan-2".into()], ..Default::default() };
        synced(v, "r1", sent, report, cx);
        assert!(v.plan_id == "plan-1" && v.mode == Mode::Schedule && v.plan_list.len() == 1);
        assert!(v.sheets.warnings.len() == 1 && v.sheets.warnings[0].contains("消しました"), "{:?}", v.sheets.warnings);
    });
}

/// 手つかずに見えても、ほかのウィンドウが書いた・コメントを書きかけている空の軽減表は消さない。「…」を開いた行が消えたら閉じる
#[gpui_kit::test]
fn a_blank_plan_in_use_is_not_dropped(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |s| {
        put_synced(s, "plan-1", "r1", "1層");
        s.save_ui_settings(&UiSettings { current_plan: "plan-1".into(), ..Default::default() });
    });
    view.update(cx, |v, cx| v.delete_plan("plan-1", cx));
    frame(cx, window);
    let blank = view.update(cx, |v, cx| {
        let id = v.plan_id.clone();
        assert!(v.is_untouched(&id, cx));
        let other = Plan { title: "ほかのウィンドウ".into(), ..v.plan.clone() };
        v.storage.save_plan_file(&id, &other).unwrap();
        assert!(!v.is_untouched(&id, cx), "開いている画面では空でも、ファイルは直されている");
        v.storage.save_plan_file(&id, &v.plan).unwrap();
        v.selection = Selection::Notes;
        cx.notify();
        id
    });
    frame(cx, window);
    let input = view.read_with(cx, |v, _| v.comments.input.clone());
    set_text(cx, window, input, "ここは相談");
    view.update(cx, |v, cx| {
        v.new_plan(8, cx);
        assert!(v.storage.load_plan_file(&blank).is_some(), "書きかけのコメントがある");
        v.row_menu = Some("もうない".into());
        cx.notify();
    });
    frame(cx, window);
    assert!(view.read_with(cx, |v, _| v.row_menu.is_none()));
}

/// 「…」を押すとメニューが開き、確認してから消える。行を押したことにはならない
#[gpui_kit::test]
fn the_row_menu_asks_before_deleting(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |s| {
        put_synced(s, "plan-1", "r1", "1層");
        put_synced(s, "plan-2", "r1", "2層");
        s.save_ui_settings(&UiSettings { current_plan: "plan-1".into(), ..Default::default() });
    });
    view.update(cx, |v, cx| {
        v.row_menu = Some("plan-2".into());
        cx.notify();
    });
    frame(cx, window);
    click(cx, window, "plan-more-plan-2");
    frame(cx, window);
    click(cx, window, "plan-delete");
    frame(cx, window);
    assert!(view.read_with(cx, |v, _| v.plan_id == "plan-1" && v.plan_list.len() == 2), "確認するまでは消さない");
    click(cx, window, "plan-delete-yes");
    frame(cx, window);
    view.read_with(cx, |v, _| {
        assert_eq!((v.plan_id.as_str(), v.plan_list.len()), ("plan-1", 1));
        assert!(v.row_menu.is_none());
    });
}

/// 「…」のメニューで、開いていない軽減表の名前を変える。開いている軽減表の名前は変わらない
#[gpui_kit::test]
fn a_plan_is_renamed_from_its_row(cx: &mut TestAppContext) {
    let (window, view) = start(cx, |s| {
        put_synced(s, "plan-1", "r1", "1層");
        put_synced(s, "plan-2", "r1", "2層");
        s.save_ui_settings(&UiSettings { current_plan: "plan-1".into(), ..Default::default() });
    });
    frame(cx, window);
    view.update(cx, |v, cx| {
        v.row_menu = Some("plan-2".into());
        cx.notify();
    });
    frame(cx, window);
    click(cx, window, "plan-more-plan-2");
    frame(cx, window);
    let input = view.read_with(cx, |v, _| v.plan_title.input.clone());
    assert_eq!(input.read_with(cx, |i, _| i.value().to_string()), "2層");
    set_text(cx, window, input.clone(), "2層（本番）");
    frame(cx, window);
    click(cx, window, "mode-schedule");
    frame(cx, window);
    view.read_with(cx, |v, _| {
        let now = v.storage.load_plan("plan-2").unwrap();
        assert_eq!((v.plan_id.as_str(), v.plan.title.as_str(), now.title.as_str()), ("plan-1", "1層", "2層（本番）"));
        assert!(v.plan_list.iter().any(|p| p.title == "2層（本番）" && p.unsynced), "次の同期で部屋に届く");
    });
    view.update(cx, |v, cx| {
        v.row_menu = None;
        cx.notify();
    });
    frame(cx, window);
    assert_eq!(input.read_with(cx, |i, _| i.value().to_string()), "1層", "閉じたら、上の帯の欄は開いている軽減表の名前に戻る");
}

/// 部屋にいるまま「自分だけ」の軽減表を直しても、部屋の日程のメンバーは変わらない
#[gpui_kit::test]
fn a_private_plan_does_not_touch_the_room(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        let people = vec![person("a", "MT", &[]), person("b", "H1", &[])];
        v.room.set_members(people);
        let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
        v.room.schedule.set_reply(&day, "MT", Some(raid_room_core::Attend::Yes));
        v.save_room();
        v.open_sample(cx);
        assert!(v.room_id == "sheet" && !v.plan_is_in_room());
        assert_eq!(v.schedule_members(), ["MT", "H1"]);
        v.duplicate_plan(&v.plan_id.clone(), cx);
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

/// 左の列の幅は、境目を引っぱって変えられる。狭くても広くても止まるところがあり、次に開いても残る
#[gpui_kit::test]
fn the_column_is_resized_by_its_edge(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| in_room(v));
    frame(cx, window);
    let width = |cx: &mut TestAppContext| {
        frame(cx, window);
        // 表は、列のすぐ右から始まる
        view.read_with(cx, |v, _| f32::from(v.board.body_bounds.get().origin.x)).round()
    };
    let pull = |cx: &mut TestAppContext, to: f32| {
        use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px};
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            let position = w.find("room-width").bounds().center();
            let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
            w.dispatch_event(PlatformInput::MouseDown(down), cx);
            let position = position + point(px(to), px(40.0));
            w.render_frame(cx);
            w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: Some(button), modifiers }), cx);
            w.render_frame(cx);
            w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }), cx);
        })
        .unwrap();
    };
    assert_eq!(width(cx), 230.0);
    pull(cx, 70.0);
    assert_eq!(width(cx), 300.0);
    assert_eq!(view.read_with(cx, |v, _| v.storage.load_ui_settings().room_width), 300.0);
    pull(cx, -290.0);
    assert_eq!(width(cx), 200.0);
    pull(cx, 1000.0);
    assert_eq!(width(cx), 480.0);
    // 小さい窓では表が見えるところまでにし、触っただけでは、大きい窓で決めた幅を忘れない
    cx.simulate_window_resize(window.into(), gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(900.0)));
    assert_eq!(width(cx), 230.0);
    pull(cx, 50.0);
    assert_eq!(view.read_with(cx, |v, _| v.storage.load_ui_settings().room_width), 480.0);
    cx.simulate_window_resize(window.into(), gpui_kit::size(gpui_kit::px(1400.0), gpui_kit::px(900.0)));
    // 畳んで広げても、幅は同じ
    click(cx, window, "room-narrow");
    frame(cx, window);
    assert!(!has(cx, window, "room-width"));
    click(cx, window, "room-narrow");
    assert_eq!(width(cx), 480.0);
}

/// 前の版で、部屋とは別に出していた練習日は、上げたあとも足すか聞く。答えるまでは、開き直しても聞く
#[gpui_kit::test]
fn sessions_kept_outside_the_room_are_offered_after_the_upgrade(cx: &mut TestAppContext) {
    let storage = Storage::memory();
    put_synced(&storage, "a", "r1", "1層");
    let mut local = Room::default();
    local.schedule.add("2090-01-08", "21:00", "", "t");
    storage.save_room(LOCAL_ROOM, &local).unwrap();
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
        v.storage.save_room("sheet", &other).unwrap();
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
            v.storage.save_room("sheet", &other).unwrap();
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
