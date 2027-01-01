//! 同期で変わったものの一覧の、集め方と画面のテスト

use gpui_kit::TestAppContext;
use raid_room_core::{Attend, Plan, Schedule};

use raid_room_sheets::{RoomReport, TakenPlan};

use super::people_tests::person;
use super::room_tests::synced;
use super::sheets::SentPlan;
use super::tests::{click, finish_sync, frame, has, in_room, open, plan_report, small_plan};
use super::{PlannerView, Selection};

/// 一覧の、場所と1行の文
fn told(v: &PlannerView) -> Vec<(String, String)> {
    v.sheets.news.changes.iter().map(|t| (t.place.clone(), t.change.text())).collect()
}

/// 直したのはほかの人だけのとき、何が変わったかが1つずつ出る。自分で直したものは出ない。
/// パネルを閉じていれば下の帯と印で分かり、もう一度同期しても読み返せる
#[gpui_kit::test]
fn what_others_changed_is_listed(cx: &mut TestAppContext) {
    let base = small_plan();
    let (window, view) = open(cx, base.clone());
    let mut days = Schedule::default();
    let day = days.add("2090-01-06", "21:00", "", "");
    view.update(cx, |v, cx| {
        in_room(v);
        v.ui.me.insert("sheet".into(), "MT".into());
        v.room.schedule = days.clone();
        // 自分で直した
        v.plan.event_mut("e1").unwrap().name = "自分の直し".into();
        let sent = v.plan.clone();
        let mut there = sent.clone().with_id_salt("s");
        there.move_event("e2", 50.0);
        there.add_placement("m1", "rampart", 100.0);
        there.add_placement("m2", "whm_temperance", 110.0);
        days.set_reply(&day, "H1", Some(Attend::Yes));
        finish_sync(v, &sent, Some(&base), &there, &days, cx);
        let told = told(v);
        let has = |place: &str, text: &str| told.iter().any(|t| t.0 == place && t.1.starts_with(text));
        assert!(has("テスト", "時刻") && has("テスト", "追加 暗黒騎士 ランパート 1:40"), "{told:?}");
        assert!(has("テスト", "追加 白魔道士 テンパランス 1:50") && has("日程", "出欠 H1"), "{told:?}");
        assert!(told.iter().all(|t| !t.1.contains("自分の直し")), "{told:?}");
        assert!(v.sheets.unread && v.status.contains("変わりました"), "{}", v.status);
        assert_eq!(v.sheets.msg.as_deref(), Some("同期しました。"));
        v.selection = Selection::Sheets;
    });
    frame(cx, window);
    view.read_with(cx, |v, _| assert!(!v.sheets.unread && v.status.is_empty()));
    assert!(!has(cx, window, "news-past"));
    // もう一度同期して、何も変わらなくても、前のものを読み返せる
    view.update(cx, |v, cx| {
        let n = v.sheets.news.changes.len();
        for _ in 0..2 {
            v.sheets.start_sync();
            let (plan, days) = (v.plan.clone(), v.room.schedule.clone());
            finish_sync(v, &plan, Some(&plan), &plan, &days, cx);
        }
        assert!(n > 0 && told(v).is_empty() && !v.sheets.unread);
    });
    frame(cx, window);
    click(cx, window, "news-past");
    frame(cx, window);
    assert!(has(cx, window, "news-past"));
}

/// 多いときは畳み、押すと全部出る
#[gpui_kit::test]
fn a_long_list_is_folded(cx: &mut TestAppContext) {
    let base = small_plan();
    let (window, view) = open(cx, base.clone());
    view.update(cx, |v, cx| {
        let mut there = v.plan.clone().with_id_salt("s");
        for i in 0..20 {
            there.add_event("足した", 100.0 + i as f32 * 10.0, raid_room_core::DamageType::Magic);
        }
        let sent = v.plan.clone();
        finish_sync(v, &sent, Some(&base), &there, &Default::default(), cx);
        assert_eq!(told(v).len(), 20);
        v.selection = Selection::Sheets;
    });
    frame(cx, window);
    click(cx, window, "news-all");
    frame(cx, window);
    assert!(!has(cx, window, "news-all"));
}

/// 部屋の名前・メンバー・ほかの人が足した軽減表も出る
#[gpui_kit::test]
fn room_wide_changes_are_listed_once(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        let mut second = Plan { title: "2層".into(), ..v.plan.clone() };
        second.id_salt = "x".into();
        v.storage.save_plan_file("b", &second).unwrap();
        v.room.people = vec![person("1", "MT", &["暗黒騎士"]), person("2", "H1", &["白魔道士"])];
        let sent = [(v.plan_id.clone(), v.plan.clone()), ("b".into(), second.clone())];
        let plans = sent.iter().map(|(id, p)| TakenPlan { key: Some(id.clone()), report: plan_report(id, p) });
        let new = TakenPlan { key: None, report: plan_report("c", &Plan { title: "3層".into(), ..second.clone() }) };
        let report = RoomReport {
            title: "木曜固定".into(),
            plans: plans.chain([new]).collect(),
            people: Some(vec![person("1", "ST", &["暗黒騎士"]), person("2", "H1", &["白魔道士"]), person("3", "D1", &["侍"])]),
            ..Default::default()
        };
        let sent: Vec<SentPlan> = sent.into_iter().map(|(id, plan)| SentPlan { id, plan, had_base: true }).collect();
        synced(v, "sheet", sent, report, cx);
        let want =
            [("部屋", "追加 軽減表「3層」"), ("部屋", "名前 固定A → 木曜固定"), ("メンバー", "名前 MT → ST"), ("メンバー", "追加 D1 侍")];
        assert_eq!(told(v), want.map(|(a, b)| (a.to_string(), b.to_string())));
    });
}

/// 自分で直した部屋の名前とメンバーの名前は、開いていない軽減表があっても「変わった」と出ない
#[gpui_kit::test]
fn my_own_renames_are_not_news(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        v.storage.save_plan_file("b", &Plan { title: "2層".into(), ..v.plan.clone() }).unwrap();
        v.room.people = vec![person("1", "MT", &["暗黒騎士"])];
        v.edit_people(cx, |list| list[0].name = "ST".into());
        v.room.new_title = Some("木曜固定".into());
        let sent = vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true }];
        let report = RoomReport {
            title: "木曜固定".into(),
            plans: vec![TakenPlan { key: Some(v.plan_id.clone()), report: plan_report("a", &v.plan) }],
            people: Some(vec![person("1", "ST", &["暗黒騎士"])]),
            ..Default::default()
        };
        synced(v, "sheet", sent, report, cx);
        assert_eq!(told(v), []);
        assert!(!v.sheets.unread);
    });
}

/// 2つの軽減表で同じ攻撃が動いても、軽減表ごとに出る
#[gpui_kit::test]
fn the_same_attack_in_two_plans_stays_with_each(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        v.plan.event_mut("e2").unwrap().takers = vec!["m1".into()];
        let second = Plan { title: "2層".into(), ..v.plan.clone() };
        v.storage.save_plan_file("b", &second).unwrap();
        let moved = |p: &Plan| {
            let mut p = p.clone();
            p.event_mut("e2").unwrap().time = 70.0;
            p
        };
        let both = [(v.plan_id.clone(), v.plan.clone()), ("b".to_string(), second)];
        let plans = both.iter().map(|(id, p)| TakenPlan { key: Some(id.clone()), report: plan_report(id, &moved(p)) }).collect();
        let report = RoomReport { title: "固定A".into(), plans, ..Default::default() };
        let sent = both.into_iter().map(|(id, plan)| SentPlan { id, plan, had_base: true }).collect();
        synced(v, "sheet", sent, report, cx);
        assert_eq!(told(v).iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["テスト", "2層"], "{:?}", told(v));
    });
}

/// ぶつかりを選ぶために止まった同期の続きでは、止まる前に取り込んだ分も一覧に残る
#[gpui_kit::test]
fn the_list_continues_after_choosing(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        let send = |v: &PlannerView| vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true }];
        let report = |v: &PlannerView, name: &str, stop| {
            let mut plan = v.plan.clone();
            plan.add_event(name, 200.0, raid_room_core::DamageType::Magic);
            let plans = vec![TakenPlan { key: Some(v.plan_id.clone()), report: plan_report("a", &plan) }];
            RoomReport { title: "固定A".into(), plans, stop, ..Default::default() }
        };
        let stop = raid_room_sheets::RoomStop::Conflicts { key: "b".into(), conflicts: Vec::new() };
        let first = report(v, "先", Some(stop));
        synced(v, "sheet", send(v), first, cx);
        v.sheets.start_sync();
        let next = report(v, "続き", None);
        synced(v, "sheet", send(v), next, cx);
        let texts: Vec<String> = told(v).into_iter().map(|t| t.1).collect();
        assert_eq!(texts, ["追加 先 3:20", "追加 続き 3:20"]);
    });
}

/// 矢印は同期、ベルは知らせ。点と件数は別々に付き、隠れ合わない
#[gpui_kit::test]
fn the_arrow_syncs_and_the_bell_tells(cx: &mut TestAppContext) {
    use super::sheets::{Bell, SheetConfirm};
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        let plan = v.plan.clone();
        let days = v.room.schedule.clone();
        finish_sync(v, &plan, Some(&plan), &plan, &days, cx);
        v.room.synced_schedule = Some(v.room.schedule.clone());
        v.room.people = v.room.members().to_vec();
        cx.notify();
    });
    frame(cx, window);
    assert!(!has(cx, window, "sync-waiting") && !has(cx, window, "bell-mark"));
    // 知らせも、自分の変更もある
    view.update(cx, |v, cx| {
        let sent = v.plan.clone();
        let mut there = sent.clone().with_id_salt("s");
        there.add_placement("m1", "rampart", 100.0);
        let days = v.room.schedule.clone();
        finish_sync(v, &sent, Some(&sent), &there, &days, cx);
        v.plan.title = "自分の直し".into();
        v.changed(cx);
        assert_eq!(v.sheets.bell(), Some(Bell::Count(1)));
    });
    frame(cx, window);
    assert!(has(cx, window, "sync-waiting") && has(cx, window, "bell-mark"));
    // ベルは開いて閉じるだけ。点は残る
    for open in [true, false] {
        click(cx, window, "room-bell");
        frame(cx, window);
        assert!(view.read_with(cx, |v, _| (v.selection == Selection::Sheets) == open && v.sheets.busy.is_none()));
        assert!(has(cx, window, "sync-waiting") && !has(cx, window, "bell-mark"));
    }
    // 同期できなかった
    view.update(cx, |v, cx| {
        let e = raid_room_sheets::Error::Http("切れた".into());
        v.sheets.start_sync();
        v.sheet_failed("sheet", &e);
        v.tell_sheet_result(false);
        assert!(v.status.contains("同期できませんでした") && v.sheets.bell() == Some(Bell::Alert), "{}", v.status);
        // やり直して済めば、消える
        v.sheets.start_sync();
        assert!(v.sheets.bell().is_none());
        // 選ぶものがあるあいだは、欄を閉じても残る
        v.sheets.confirm = Some(SheetConfirm::Conflicts { key: "k".into(), title: String::new(), conflicts: Vec::new() });
        v.tell_sheet_result(false);
        assert!(v.selection == Selection::Sheets && v.sheets.bell() == Some(Bell::Alert));
        cx.notify();
    });
    click(cx, window, "room-bell");
    frame(cx, window);
    assert!(has(cx, window, "bell-mark"));
}

/// シート側の確かめは、自分のまだ同期していない直しでなく、前に同期したときのものと比べる
#[gpui_kit::test]
fn the_sheet_is_compared_with_the_last_sync(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        assert!(v.room_as_synced().is_none(), "部屋にいない");
        in_room(v);
        assert!(v.room_as_synced().is_none(), "まだ同期していない");
        let synced = v.plan.clone();
        let days = v.room.schedule.clone();
        finish_sync(v, &synced, Some(&synced), &synced, &days, cx);
        v.plan.title = "自分の直し".into();
        v.changed(cx);
        let seen = v.room_as_synced().unwrap();
        assert_eq!(seen.plans.len(), 1);
        assert_eq!(seen.plans[0].1.to_json(), synced.to_json());
    });
}
