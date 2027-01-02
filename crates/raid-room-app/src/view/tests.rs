//! 画面の結合テスト（ヘッドレスのウィンドウでクリックして、状態と表示を確かめる）。
//! 保存先やネットワークには触れない（`Startup::offline`）。

// `use super::*` は gpui_kit の `test` マクロまで取り込み、`#[test]` の展開が循環するので、必要なものだけ取り込む
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, ElementId, Entity, TestAppContext, WindowHandle, px, size};
use raid_room_core::{BossEvent, DamageType, Member, Plan};

use super::{PlannerView, Selection, Startup};

/// MT（暗黒騎士）と H1（白魔道士）、全体攻撃とタンク強攻撃が1つずつのプラン
pub(super) fn small_plan() -> Plan {
    let mut p = Plan {
        title: "テスト".into(),
        members: vec![Member::with_job("m1", "MT", "DRK"), Member::with_job("m2", "H1", "WHM")],
        ..Default::default()
    };
    p.events.push(BossEvent {
        id: "e1".into(),
        time: 20.0,
        name: "全体攻撃".into(),
        damage_type: DamageType::Magic,
        raidwide: true,
        tankbuster: false,
        memo: String::new(),
        hits: None,
        max_damage: None,
        party_damage: None,
        tank_damage: None,
        takers: Vec::new(),
        autos: None,
        logged: None,
    });
    p.events.push(BossEvent {
        id: "e2".into(),
        time: 60.0,
        name: "強攻撃".into(),
        damage_type: DamageType::Physical,
        raidwide: false,
        tankbuster: true,
        memo: String::new(),
        hits: None,
        max_damage: None,
        party_damage: None,
        tank_damage: None,
        takers: Vec::new(),
        autos: None,
        logged: None,
    });
    p.add_placement("m1", "rampart", 58.0);
    p.label_members();
    p
}

pub(super) fn open(cx: &mut TestAppContext, plan: Plan) -> (WindowHandle<Root>, Entity<PlannerView>) {
    open_with(cx, Startup::offline(plan))
}

pub(super) fn open_with(cx: &mut TestAppContext, start: Startup) -> (WindowHandle<Root>, Entity<PlannerView>) {
    cx.update(gpui_kit::init);
    let mut view = None;
    let window = cx.open_window(size(px(1400.0), px(900.0)), |window, cx| {
        let v = cx.new(|cx| PlannerView::with_startup(start, window, cx));
        view = Some(v.clone());
        Root::new(v, window, cx)
    });
    (window, view.expect("ウィンドウが作られた"))
}

pub(super) fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx)).unwrap();
}

pub(super) fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
}

pub(super) fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &'static str) {
    cx.dispatch_keystroke(window.into(), gpui_kit::Keystroke::parse(key).unwrap());
    frame(cx, window);
}

pub(super) fn has(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    cx.update_window(window.into(), |_, window, _| window.try_find(id).is_some()).unwrap()
}

#[gpui_kit::test]
fn side_panel_is_closed_when_there_is_nothing_to_show(cx: &mut TestAppContext) {
    let (window, _) = open(cx, small_plan());
    frame(cx, window);
    assert!(!has(cx, window, "side"), "何も選んでいなくて、競合もないなら右パネルは閉じる");
    // 競合がないので、警告のボタンも出ない
    assert!(!has(cx, window, "conflicts"));
}

#[gpui_kit::test]
fn toolbar_buttons_toggle_their_panel(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "open-import");
    assert!(view.read_with(cx, |v, _| v.selection == Selection::Import));
    frame(cx, window);
    assert!(has(cx, window, "side"));
    // もう一度押すと閉じる
    click(cx, window, "open-import");
    assert!(view.read_with(cx, |v, _| v.selection == Selection::None));
    click(cx, window, "open-notes");
    assert!(view.read_with(cx, |v, _| v.selection == Selection::Notes));
}

#[gpui_kit::test]
fn conflict_badge_jumps_to_the_first_conflict(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    // ランパート（リキャスト90秒）を 30秒差で置くと、後ろが競合する
    let late = plan.add_placement("m1", "rampart", 88.0);
    let (window, view) = open(cx, plan);
    frame(cx, window);
    assert!(has(cx, window, "conflicts"), "競合があれば警告のボタンが出る");
    click(cx, window, "conflicts");
    let sel = view.read_with(cx, |v, _| v.selection.clone());
    assert_eq!(sel, Selection::Placement(late));
}

/// 先に使うスキルがないもの（サンサイン）も、同じ警告で知らせる。先のスキルを置くと消える
#[gpui_kit::test]
fn a_skill_without_the_one_it_needs_is_told(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.members.push(raid_room_core::Member::with_job("m9", "H2", "AST"));
    let sun = plan.add_placement("m9", "ast_sun_sign", 40.0);
    let (window, view) = open(cx, plan);
    frame(cx, window);
    click(cx, window, "conflicts");
    view.read_with(cx, |v, _| {
        assert_eq!(v.selection, Selection::Placement(sun.clone()));
        let text = v.table().unusable_text(&v.board.conflicts[&sun]);
        assert!(text.contains("「ニュートラルセクト」") && text.contains("30秒"), "{text}");
    });
    view.update(cx, |v, cx| {
        v.plan.add_placement("m9", "ast_neutral_sect", 35.0);
        v.changed(cx);
    });
    frame(cx, window);
    assert!(!has(cx, window, "conflicts"));
}

#[gpui_kit::test]
fn picking_a_skill_places_it(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Slot { member_id: "m2".into(), time: 19.0 };
        cx.notify();
    });
    frame(cx, window);
    let before = view.read_with(cx, |v, _| v.plan.placements.len());
    click(cx, window, "pick-whm_temperance");
    let (after, sel) = view.read_with(cx, |v, _| (v.plan.placements.len(), v.selection.clone()));
    assert_eq!(after, before + 1);
    assert!(matches!(sel, Selection::Placement(_)), "置いたスキルが選ばれる");
    // 元に戻すで消える
    click(cx, window, "undo");
    assert_eq!(view.read_with(cx, |v, _| v.plan.placements.len()), before);
}

#[gpui_kit::test]
fn placement_detail_moves_and_deletes(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let id = view.read_with(cx, |v, _| v.plan.placements[0].id.clone());
    view.update(cx, |v, cx| {
        v.selection = Selection::Placement(id.clone());
        cx.notify();
    });
    click(cx, window, "mv+5");
    assert_eq!(view.read_with(cx, |v, _| v.plan.placement(&id).map(|p| p.time)), Some(63.0));
    click(cx, window, "mv-1");
    assert_eq!(view.read_with(cx, |v, _| v.plan.placement(&id).map(|p| p.time)), Some(62.0));
    click(cx, window, "delete");
    assert!(view.read_with(cx, |v, _| v.plan.placement(&id).is_none()));
}

/// スキルの「タイミングを合わせる攻撃」: なしにする・選ぶ。攻撃を動かすと、結び付けたものだけが動く
#[gpui_kit::test]
fn a_skill_can_be_linked_and_unlinked(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let id = view.read_with(cx, |v, _| v.plan.placements[0].id.clone());
    let link =
        |cx: &mut TestAppContext, view: &Entity<PlannerView>| view.read_with(cx, |v, _| v.plan.placement(&id).unwrap().event.clone());
    view.update(cx, |v, cx| {
        v.selection = Selection::Placement(id.clone());
        cx.notify();
    });
    assert_eq!(link(cx, &view), None, "T強の2秒前");
    click(cx, window, "link-btn");
    frame(cx, window);
    assert_eq!(view.read_with(cx, |v, _| v.link_menu.clone()), Some(id.clone()), "開いているあいだは説明を出さない");
    click(cx, window, "link-1");
    assert_eq!(view.read_with(cx, |v, _| v.link_menu.clone()), None);
    assert_eq!(link(cx, &view).as_deref(), Some("e2"));
    view.update(cx, |v, cx| v.move_by(&Selection::Event("e2".into()), 5.0, cx));
    assert_eq!(view.read_with(cx, |v, _| v.plan.placement(&id).unwrap().time), 63.0);
    click(cx, window, "link-btn");
    frame(cx, window);
    click(cx, window, "link-0");
    assert_eq!(link(cx, &view), None);
    view.update(cx, |v, cx| v.move_by(&Selection::Event("e2".into()), 5.0, cx));
    assert_eq!(view.read_with(cx, |v, _| v.plan.placement(&id).unwrap().time), 63.0);
    // 元に戻すと、結び付きも戻る
    view.update(cx, |v, cx| {
        v.undo(cx);
        v.undo(cx);
    });
    assert_eq!(link(cx, &view).as_deref(), Some("e2"));
}

/// 自分に使えないスキル: 対象に使う人は出ない。置いただけで相方のタンクに効き、選び直せる
#[gpui_kit::test]
fn a_skill_for_others_is_aimed_at_the_partner(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.members = vec![Member::with_job("m1", "MT", "PLD"), Member::with_job("m2", "ST", "WAR"), Member::with_job("m3", "H1", "WHM")];
    plan.placements.clear();
    let id = plan.add_placement("m1", "pld_intervention", 30.0);
    let (window, view) = open(cx, plan);
    view.update(cx, |v, cx| {
        v.selection = Selection::Placement(id.clone());
        cx.notify();
    });
    let aimed = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let p = v.plan.placement(&id).unwrap();
            v.plan.aimed_at(p, v.book.get(&p.skill_id).unwrap()).map(str::to_string)
        })
    };
    assert_eq!(aimed(cx).as_deref(), Some("m2"));
    frame(cx, window);
    assert!(has(cx, window, "tgt-m2") && !has(cx, window, "tgt-m1"), "使う人は選べない");
    click(cx, window, "tgt-m3");
    assert_eq!(aimed(cx).as_deref(), Some("m3"));
}

/// ドラッグの途中で別の攻撃を通っても、結び付きは離したところで決まる
#[gpui_kit::test]
fn a_dragged_skill_is_linked_where_it_is_dropped(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    let id = view.read_with(cx, |v, _| v.plan.placements[0].id.clone());
    let drag = |cx: &mut TestAppContext, to: &[f32]| {
        view.update(cx, |v, cx| {
            let start_time = v.plan.placement(&id).unwrap().time;
            v.drag = Some(super::Drag { id: id.clone(), start_y: 0.0, start_time, moved: true });
            for t in to {
                v.plan.placement_mut(&id).unwrap().time = *t;
            }
            v.drop_drag(cx);
            let p = v.plan.placement(&id).unwrap();
            (p.time, p.event.clone())
        })
    };
    assert_eq!(drag(cx, &[60.0, 45.0]), (45.0, None), "通っただけの攻撃には付かない");
    assert_eq!(drag(cx, &[60.0]), (60.0, Some("e2".into())));
    assert_eq!(drag(cx, &[50.0]), (50.0, Some("e2".into())), "効果がまだ届く");
    assert_eq!(drag(cx, &[20.0]), (20.0, Some("e1".into())));
    assert_eq!(drag(cx, &[100.0]), (100.0, None));
}

/// 矢印で1秒ずつ動かしても、通っただけの攻撃には付かない（ドラッグと同じ）。選び直したら、そこから
#[gpui_kit::test]
fn a_skill_moved_by_arrows_keeps_its_attack_past_others(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let id = view.read_with(cx, |v, _| v.plan.placements[0].id.clone());
    let press = |cx: &mut TestAppContext, times: usize, delta: f32| {
        view.update(cx, |v, cx| {
            for _ in 0..times {
                v.move_by(&Selection::Placement(id.clone()), delta, cx);
            }
            let p = v.plan.placement(&id).unwrap();
            (p.time, p.event.clone())
        })
    };
    view.update(cx, |v, _| {
        v.plan.add_event("小技", 52.0, raid_room_core::DamageType::Magic);
        v.plan.placement_mut(&id).unwrap().event = Some("e2".into());
        v.selection = Selection::Placement(id.clone());
    });
    let small = view.read_with(cx, |v, _| v.plan.events.iter().find(|e| e.name == "小技").unwrap().id.clone());
    assert_eq!(press(cx, 6, -1.0), (52.0, Some(small.clone())), "重なっているあいだは、その攻撃");
    assert_eq!(press(cx, 2, -1.0), (50.0, Some("e2".into())), "通り過ぎたら、動かし始めの攻撃");
    // 途中で自分で選んだら、それを残す
    view.update(cx, |v, _| v.plan.placement_mut(&id).unwrap().event = Some(small.clone()));
    assert_eq!(press(cx, 1, -1.0), (49.0, Some(small.clone())));
    // 小技に重ねて止め、ほかを選んでから戻ったら、小技が動かし始め
    view.update(cx, |v, _| v.plan.placement_mut(&id).unwrap().event = Some("e2".into()));
    assert_eq!(press(cx, 3, 1.0), (52.0, Some(small.clone())));
    for sel in [Selection::None, Selection::Placement(id.clone())] {
        view.update(cx, |v, cx| {
            v.selection = sel;
            cx.notify();
        });
        frame(cx, window);
    }
    assert_eq!(press(cx, 2, -1.0), (50.0, Some(small)));
}

#[gpui_kit::test]
fn every_panel_renders(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let pid = view.read_with(cx, |v, _| v.plan.placements[0].id.clone());
    for sel in [
        Selection::Event("e1".into()),
        Selection::Event("e2".into()),
        Selection::Placement(pid),
        Selection::Slot { member_id: "m1".into(), time: 30.0 },
        Selection::Notes,
        Selection::Import,
        Selection::Sheets,
    ] {
        view.update(cx, |v, cx| {
            v.selection = sel;
            cx.notify();
        });
        frame(cx, window);
        assert!(has(cx, window, "side"));
    }
}

#[gpui_kit::test]
fn shortfall_badge_jumps_to_weak_attacks(cx: &mut TestAppContext) {
    // 全体攻撃（20秒）には軽減がなく、T強（60秒）はランパートで足りている
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    assert!(has(cx, window, "shortfalls"));
    click(cx, window, "shortfalls");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Event("e1".into()));
    // 全体攻撃にリプライザルとバリアを足すと、警告は消える
    view.update(cx, |v, cx| {
        v.plan.add_placement("m1", "reprisal", 18.0);
        v.plan.add_placement("m2", "whm_temperance", 18.0);
        v.changed(cx);
    });
    frame(cx, window);
    assert!(!has(cx, window, "shortfalls"));
}

#[gpui_kit::test]
fn event_panel_edits_the_attack(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    // 名前の入力欄は選んだ攻撃の名前になる
    assert_eq!(view.read_with(cx, |v, cx| v.event_name.input.read(cx).value().to_string()), "全体攻撃");
    click(cx, window, "ev-tb");
    click(cx, window, "ev-type-物理");
    click(cx, window, "mv+1");
    let e = view.read_with(cx, |v, _| v.plan.event("e1").cloned().unwrap());
    assert!(e.tankbuster && e.raidwide);
    assert_eq!(e.damage_type, DamageType::Physical);
    assert_eq!(e.time, 21.0);
    // 名前を変えて確定する
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| {
            v.event_name.input.update(cx, |s, cx| s.set_value("散開攻撃", window, cx));
            v.commit_event_name(cx);
        });
    })
    .unwrap();
    assert_eq!(view.read_with(cx, |v, _| v.plan.event("e1").map(|e| e.name.clone())), Some("散開攻撃".into()));
    // 削除
    click(cx, window, "delete");
    assert!(view.read_with(cx, |v, _| v.plan.event("e1").is_none()));
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::None);
}

#[gpui_kit::test]
fn double_click_on_the_attack_lane_adds_an_attack(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    let before = view.read_with(cx, |v, _| v.plan.events.len());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("event-lane", cx);
    })
    .unwrap();
    assert_eq!(view.read_with(cx, |v, _| v.plan.events.len()), before, "1回のクリックでは足さない");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.double_click("event-lane", cx);
    })
    .unwrap();
    let (after, sel) = view.read_with(cx, |v, _| (v.plan.events.len(), v.selection.clone()));
    assert_eq!(after, before + 1);
    assert!(matches!(sel, Selection::Event(_)));
}

#[gpui_kit::test]
fn member_header_opens_the_member_editor(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.add_placement("m1", "drk_vigil", 30.0); // 暗黒騎士だけのスキル
    let (window, view) = open(cx, plan);
    click(cx, window, "mhead-m1");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Member("m1".into()));
    frame(cx, window);
    // ジョブを戦士に変えると、暗黒騎士のスキルは外れて知らせが出る（タンク共通のランパートは残る）
    click(cx, window, "job-WAR");
    let (job, n, status) =
        view.read_with(cx, |v, _| (v.plan.member("m1").unwrap().job.clone(), v.plan.placements.len(), v.status.to_string()));
    assert_eq!(job, "WAR");
    assert_eq!(n, 1);
    assert!(status.contains("1 件"));
    // 並び替え
    click(cx, window, "mem-right");
    assert_eq!(view.read_with(cx, |v, _| v.plan.members[1].id.clone()), "m1");
    // 元のジョブに戻すと、外れたスキルも戻る
    frame(cx, window);
    click(cx, window, "job-DRK");
    assert_eq!(view.read_with(cx, |v, _| v.plan.placements.len()), 2);
}

#[gpui_kit::test]
fn unfinished_name_is_kept_when_selecting_another_attack(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let select = |cx: &mut TestAppContext, id: &str| {
        let id = id.to_string();
        view.update(cx, |v, cx| {
            v.selection = Selection::Event(id);
            cx.notify();
        });
        frame(cx, window);
    };
    select(cx, "e1");
    // e1 の名前を打ちかけ（Enter なし）で e2 を選ぶ → e1 に確定される
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.event_name.input.update(cx, |s, cx| s.set_value("打ちかけ", window, cx)));
    })
    .unwrap();
    select(cx, "e2");
    let names = view.read_with(cx, |v, _| (v.plan.event("e1").unwrap().name.clone(), v.plan.event("e2").unwrap().name.clone()));
    assert_eq!(names, ("打ちかけ".to_string(), "強攻撃".to_string()));
    assert_eq!(view.read_with(cx, |v, cx| v.event_name.input.read(cx).value().to_string()), "強攻撃");
}

#[gpui_kit::test]
fn undo_refreshes_the_name_field_without_writing_it_back(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| {
            v.event_name.input.update(cx, |s, cx| s.set_value("新しい名前", window, cx));
            v.commit_event_name(cx);
        });
    })
    .unwrap();
    click(cx, window, "undo");
    frame(cx, window);
    // 入力欄は元の名前に戻り、もう一度確定しても何も書き戻さない
    assert_eq!(view.read_with(cx, |v, cx| v.event_name.input.read(cx).value().to_string()), "全体攻撃");
    view.update(cx, |v, cx| v.commit_event_name(cx));
    assert_eq!(view.read_with(cx, |v, _| v.plan.event("e1").unwrap().name.clone()), "全体攻撃");
    assert!(view.read_with(cx, |v, _| v.history.can_redo()), "やり直しの履歴は残る");
}

#[gpui_kit::test]
fn moving_an_attack_moves_the_skills_placed_for_it(cx: &mut TestAppContext) {
    // T強（60秒）の2秒前のランパート（58秒）は、結び付いていないので動かない。重ねて置いた（59.5秒）ものは一緒に動く
    let mut plan = small_plan();
    let near = plan.add_placement("m1", "reprisal", 59.5);
    let (window, view) = open(cx, plan);
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e2".into());
        cx.notify();
    });
    click(cx, window, "mv+5");
    let (ev, near_t, far_t) =
        view.read_with(cx, |v, _| (v.plan.event("e2").unwrap().time, v.plan.placement(&near).unwrap().time, v.plan.placements[0].time));
    assert_eq!((ev, near_t, far_t), (65.0, 64.5, 58.0));
    // 元に戻すと消えた攻撃の選択は外れる（新しく足した攻撃の場合）
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.double_click("event-lane", cx);
    })
    .unwrap();
    click(cx, window, "undo");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::None);
}

#[gpui_kit::test]
fn new_and_duplicated_plans_start_fresh(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| v.duplicate_plan(&v.plan_id.clone(), cx));
    let (title, n_events, undo) = view.read_with(cx, |v, _| (v.plan.title.clone(), v.plan.events.len(), v.history.can_undo()));
    assert_eq!(title, "テスト（コピー）");
    assert_eq!(n_events, 2);
    assert!(!undo, "プランを開き直したら元に戻す履歴は空");
    view.update(cx, |v, cx| {
        v.new_plan(8, cx);
    });
    let (members, events) = view.read_with(cx, |v, _| (v.plan.members.len(), v.plan.events.len()));
    assert_eq!((members, events), (8, 0));
    frame(cx, window);
    // 攻撃がまだないプランでは、攻撃の列に最初の一歩（取り込み）を出し、右パネルは閉じたまま
    assert!(has(cx, window, "empty-import"));
    assert!(!has(cx, window, "side"));
    click(cx, window, "empty-import");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Import);
}

#[gpui_kit::test]
fn importing_only_attacks_keeps_members_and_assignments(cx: &mut TestAppContext) {
    // 前のログから取り込んだ軽減表（人が足した攻撃は、ログになくても残る）
    let mut plan = small_plan();
    plan.events.iter_mut().for_each(|e| e.mark_logged());
    let (window, view) = open(cx, plan);
    let mut imported = small_plan();
    imported.events.retain(|e| e.id == "e2");
    imported.events[0].time = 61.0;
    imported.placements.clear();
    imported.members.clear();
    cx.update_window(window.into(), |_, _, cx| {
        view.update(cx, |v, cx| {
            v.apply_import(imported, super::ImportMode::EventsOnly, cx);
        })
    })
    .unwrap();
    let (members, placements, events) = view.read_with(cx, |v, _| {
        (v.plan.members.len(), v.plan.placements.len(), v.plan.events.iter().map(|e| (e.name.clone(), e.time)).collect::<Vec<_>>())
    });
    assert_eq!(members, 2);
    assert_eq!(placements, 1);
    assert_eq!(events, vec![("強攻撃".to_string(), 61.0)]);
}

#[gpui_kit::test]
fn hidden_members_leave_the_timeline(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    assert!(has(cx, window, "mhead-m1"));
    view.update(cx, |v, cx| v.toggle_member_visible("m1", cx));
    frame(cx, window);
    assert!(!has(cx, window, "mhead-m1"));
    assert!(has(cx, window, "mhead-m2"));
    // 全員は隠せない
    view.update(cx, |v, cx| v.toggle_member_visible("m2", cx));
    frame(cx, window);
    assert!(has(cx, window, "mhead-m2"));
    // もう一度押すと戻る
    view.update(cx, |v, cx| v.toggle_member_visible("m1", cx));
    frame(cx, window);
    assert!(has(cx, window, "mhead-m1"));
}

#[gpui_kit::test]
fn member_panel_lists_their_uses_and_jumps_to_them(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let pid = view.read_with(cx, |v, _| v.plan.placements[0].id.clone());
    click(cx, window, "mhead-m1");
    frame(cx, window);
    assert!(has(cx, window, ElementId::Name(format!("duty-{pid}").into())));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(ElementId::Name(format!("duty-{pid}").into()), cx);
    })
    .unwrap();
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Placement(pid));
}

#[gpui_kit::test]
fn moving_an_attack_repeatedly_does_not_pick_up_its_neighbours_skills(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let e3 = plan.add_event("隣の攻撃", 25.0, DamageType::Magic);
    let own = plan.add_placement("m2", "whm_temperance", 20.0); // 全体攻撃（20秒）のためのスキル
    let neighbour = plan.add_placement("m1", "reprisal", 24.0); // 隣の攻撃（25秒）のためのスキル
    let (window, view) = open(cx, plan);
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    for _ in 0..4 {
        click(cx, window, "mv+1");
    }
    let (own_t, nb_t, e3_t) = view.read_with(cx, |v, _| {
        (v.plan.placement(&own).unwrap().time, v.plan.placement(&neighbour).unwrap().time, v.plan.event(&e3).unwrap().time)
    });
    assert_eq!((own_t, nb_t, e3_t), (24.0, 24.0, 25.0));
}

#[gpui_kit::test]
fn replacing_attacks_keeps_comments_on_matching_attacks(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.add_comment(raid_room_core::CommentTarget::Event("e1".into()), "A", "散開");
    plan.add_comment(raid_room_core::CommentTarget::Event("e2".into()), "A", "無敵");
    plan.events.iter_mut().for_each(|e| e.mark_logged());
    let mut imported = small_plan();
    imported.events.retain(|e| e.id == "e1");
    imported.events[0].id = "x9".into();
    imported.events[0].time = 21.5; // 同じ名前で 1.5秒ずれた攻撃 → 同じ攻撃とみなす
    let mut plan2 = plan.clone();
    raid_room_core::replace_events(&mut plan2, &raid_room_core::SkillBook::bundled(), imported);
    assert_eq!(plan2.events[0].id, "e1");
    assert_eq!(plan2.events[0].time, 21.5);
    let bodies: Vec<_> = plan2.comments.iter().map(|c| c.body.clone()).collect();
    assert_eq!(bodies, vec!["散開".to_string(), "無敵".to_string()], "ログにない攻撃も、コメントがあれば残る");
    let _ = (cx, plan);
}

#[gpui_kit::test]
fn plans_cannot_be_switched_while_importing(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, _| v.importing = true);
    view.update(cx, |v, cx| {
        v.new_plan(8, cx);
    });
    let (title, status) = view.read_with(cx, |v, _| (v.plan.title.clone(), v.status.to_string()));
    assert_eq!(title, "テスト");
    assert!(status.contains("切り替えられません"));
}

#[gpui_kit::test]
fn short_attack_offers_skills_to_add_on_the_spot(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    let before = view.read_with(cx, |v, _| v.plan.placements.len());
    click(cx, window, "cand-m1-reprisal");
    click(cx, window, "cand-m2-whm_temperance");
    let (after, sel, short) = view.read_with(cx, |v, _| (v.plan.placements.len(), v.selection.clone(), v.board.shortfalls.clone()));
    assert_eq!(after, before + 2);
    assert_eq!(sel, Selection::Event("e1".into()), "選択は攻撃のまま（続けて足せる）");
    assert!(short.is_empty());
    frame(cx, window);
    assert!(!has(cx, window, "cand-m1-reprisal"), "置いたものは候補から消える");
    assert!(has(cx, window, "cand-m1-drk_missionary"), "足りていても、ほかに何が使えるかは見える");
}

#[gpui_kit::test]
fn fit_all_switches_to_compact_icons_and_back(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        v.ui.compact = false;
        v.ui.icon_only = false;
    });
    click(cx, window, "fit-all");
    assert!(view.read_with(cx, |v, _| v.table().compact() && v.table().icon_only()));
    click(cx, window, "fit-all");
    // 元の表示（スキル別・名前つき）に戻る
    assert!(view.read_with(cx, |v, _| !v.table().compact() && !v.table().icon_only()));
}

#[gpui_kit::test]
fn comparing_with_a_log_lists_deviations_without_changing_the_plan(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    // 練習のログ: MT（暗黒騎士）がランパートを 5秒遅く使った
    let mut log = small_plan();
    log.placements[0].time += 5.0;
    let before = view.read_with(cx, |v, _| v.plan.to_json());
    cx.update_window(window.into(), |_, _, cx| {
        view.update(cx, |v, cx| {
            v.selection = Selection::Import;
            v.apply_import(log, super::ImportMode::Compare, cx);
        })
    })
    .unwrap();
    let after = view.read_with(cx, |v, _| v.plan.to_json());
    assert_eq!(after, before, "照合ではプランを変えない");
    let review = view.read_with(cx, |v, _| match &v.review_log.as_ref().unwrap().result {
        super::ReviewResult::One(r) => r.clone(),
        super::ReviewResult::Night(_) => panic!("1つの戦闘との照合のはず"),
    });
    assert_eq!(review.deviations.len(), 1);
    assert_eq!(review.deviations[0].kind, raid_room_core::DeviationKind::Late(5.0));
    frame(cx, window);
    assert!(has(cx, window, "rev-0"));
    // 予定のほうを直すと、一覧はその場で更新される
    view.update(cx, |v, cx| {
        v.plan.placements[0].time += 5.0;
        v.changed(cx);
    });
    frame(cx, window);
    assert!(!has(cx, window, "rev-0"));
    // 別のプランを開くと、照合の結果は消える
    view.update(cx, |v, cx| {
        v.new_plan(8, cx);
    });
    assert!(view.read_with(cx, |v, _| v.review_log.is_none()));
}

/// ログインしてある FF Logs（通信はしない）
fn fflogs_logged_in() -> std::sync::Arc<raid_room_fflogs::login::UserLogin> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("raid-room-ff-{}-{n}.json", std::process::id()));
    std::fs::write(&path, r#"{"client_id":"id","access_token":"t"}"#).unwrap();
    let login = raid_room_fflogs::login::UserLogin::new("id", &path, raid_room_net::NativeHttp::shared());
    std::fs::remove_file(&path).unwrap();
    std::sync::Arc::new(login)
}

/// ログインが切れていたら、理由と一緒にログインの案内を開く。ログアウトしても同じ案内に戻る
#[gpui_kit::test]
fn an_expired_login_opens_the_login_steps(cx: &mut TestAppContext) {
    let (window, view) = open_import(cx, small_plan());
    assert!(!has(cx, window, "ff-login"));
    let expired = || raid_room_fflogs::Error::Auth("切れました".into());
    import_done(cx, window, &view, super::ImportMode::NewPlan, Err(expired()));
    assert!(has(cx, window, "ff-login"));
    view.read_with(cx, |v, _| {
        assert_eq!(v.ff_msg.as_deref(), Some("切れました"));
        assert!(v.fflogs_auth().is_none());
    });
    // ログインに関係のない失敗では、案内を開かない
    let (window, view) = open_import(cx, small_plan());
    import_done(cx, window, &view, super::ImportMode::NewPlan, Err(raid_room_fflogs::Error::Limit));
    assert!(!has(cx, window, "ff-login"));
}

/// FF Logs とつながっていて、取り込みのパネルを開いた画面（通信はしない）
fn open_import(cx: &mut TestAppContext, plan: Plan) -> (WindowHandle<Root>, Entity<PlannerView>) {
    let (window, view) = open(cx, plan);
    view.update(cx, |v, cx| {
        v.ff_login = Some(fflogs_logged_in());
        v.selection = Selection::Import;
        cx.notify();
    });
    frame(cx, window);
    (window, view)
}

/// ログの1つの戦闘の見出し
fn fight(id: u64, number: usize) -> raid_room_fflogs::Fight {
    raid_room_fflogs::Fight { id, boss: "ボス".into(), number, secs: 65.0, kill: false, remaining: Some(41.0) }
}

/// 読んだログの結果を渡す（通信の代わり）
fn import_done(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    view: &Entity<PlannerView>,
    mode: super::ImportMode,
    result: Result<raid_room_fflogs::Fetched<Plan>, raid_room_fflogs::Error>,
) {
    use raid_room_fflogs::{Fetched, Report};
    let result = result.map(|f| match f {
        Fetched::Done(plan) => Fetched::Done((fight(3, 2), Report { plan, ..Default::default() })),
        Fetched::Choose(c) => Fetched::Choose(c),
    });
    view.update(cx, |v, cx| v.import_done(result, mode, cx));
    frame(cx, window);
}

/// URL に戦闘の番号がなければ、勝手に決めずに一覧から選んでもらう。選んだ戦闘は URL に入る
#[gpui_kit::test]
fn a_url_without_a_fight_asks_which_one(cx: &mut TestAppContext) {
    use raid_room_fflogs::{BossFights, Choices, Fetched, ReportRef};
    let (window, view) = open_import(cx, small_plan());
    let before = view.read_with(cx, |v, _| v.plan.to_json());
    let report = ReportRef { host: "ja.fflogs.com".into(), code: "abc".into(), fight: Some(99) };
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.url_input.update(cx, |s, cx| s.set_value(report.url(), window, cx)))
    })
    .unwrap();
    let choices = Choices { report, bosses: vec![BossFights { name: "ボス".into(), pulls: 2, fights: vec![fight(7, 2), fight(3, 1)] }] };
    import_done(cx, window, &view, super::ImportMode::Replace, Ok(Fetched::Choose(choices)));
    assert!(has(cx, window, "fight-7") && has(cx, window, "fight-3"));
    assert_eq!(view.read_with(cx, |v, _| v.plan.to_json()), before, "選ぶまで何も変えない");
    click(cx, window, "fight-7");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.url_input.read(cx).value().to_string(), "https://ja.fflogs.com/reports/abc?fight=7");
        assert!(v.import_ask.is_none());
    });
}

/// 照合に失敗したら、前の結果を残さない。違うボスのログは、全部「未使用」と出さずに知らせる
#[gpui_kit::test]
fn a_failed_or_unrelated_log_does_not_look_like_a_result(cx: &mut TestAppContext) {
    use super::ImportMode::Compare;
    use raid_room_fflogs::{Error, Fetched};
    let (window, view) = open_import(cx, small_plan());
    let mut log = small_plan();
    log.placements[0].time += 5.0;
    import_done(cx, window, &view, Compare, Ok(Fetched::Done(log.clone())));
    assert!(has(cx, window, "review-label") && has(cx, window, "rev-0"));
    import_done(cx, window, &view, Compare, Err(Error::Api("読めません".into())));
    assert!(!has(cx, window, "review-label") && !has(cx, window, "rev-0"));
    // 違うボスのログ
    for e in &mut log.events {
        e.name = format!("別の{}", e.name);
    }
    log.placements.clear();
    import_done(cx, window, &view, Compare, Ok(Fetched::Done(log)));
    assert!(has(cx, window, "review-other-boss") && !has(cx, window, "rev-0"));
    click(cx, window, "review-anyway");
    frame(cx, window);
    assert!(has(cx, window, "rev-0"), "攻撃の名前を自分で付けたプランのために、見ることはできる");
}

/// 違うボスのログでは、確かめるまで攻撃を差し替えない。差し替えたら消えたコメントを言い、戻したらその知らせも消える
#[gpui_kit::test]
fn swapping_attacks_from_another_boss_asks_first(cx: &mut TestAppContext) {
    use raid_room_fflogs::Fetched;
    let mut plan = small_plan();
    plan.events.iter_mut().for_each(|e| e.raidwide = true);
    let attack = plan.events[0].id.clone();
    plan.add_comment(raid_room_core::CommentTarget::Event(attack), "MT", "ここで集合");
    let (window, view) = open_import(cx, plan.clone());
    let mut log = plan.clone();
    log.comments.clear();
    log.events.iter_mut().for_each(|e| e.name = format!("別の{}", e.name));
    import_done(cx, window, &view, super::ImportMode::EventsOnly, Ok(Fetched::Done(log)));
    assert!(has(cx, window, "swap-other-boss"));
    assert_eq!(view.read_with(cx, |v, _| v.plan.to_json()), plan.to_json(), "確かめるまで変えない");
    // 確かめているあいだに別の欄を触っても、差し替えのあとの Ctrl+Z はプランに効く
    cx.update_window(window.into(), |_, window, cx| {
        let input = gpui_kit::Focusable::focus_handle(view.read(cx).url_input.read(cx), cx);
        input.focus(window, cx);
    })
    .unwrap();
    // そのあいだに書いた名前は、差し替える前のプランのもの
    let first = plan.events[0].id.clone();
    view.update(cx, |v, _| v.selection = Selection::Event(first.clone()));
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.event_name.input.update(cx, |s, cx| s.set_value("書きかけ", window, cx)));
        view.update(cx, |v, _| v.selection = Selection::Import);
    })
    .unwrap();
    frame(cx, window);
    click(cx, window, "swap-anyway");
    view.read_with(cx, |v, _| {
        assert!(v.plan.comments.is_empty());
        assert!(v.import_msg.as_ref().unwrap().lost.as_ref().unwrap().contains("消えたコメント 1件"));
    });
    cx.dispatch_keystroke(window.into(), gpui_kit::Keystroke::parse("ctrl-z").unwrap());
    view.read_with(cx, |v, _| {
        assert_eq!((v.plan.comments.len(), v.import_msg.is_none()), (1, true));
    });
    view.read_with(cx, |v, _| assert_eq!(v.plan.event(&first).unwrap().name, "書きかけ"));
}

/// 攻撃だけ差し替えても、直した攻撃と足した攻撃は、ログになくても残り、残したことを知らせる
#[gpui_kit::test]
fn swapping_attacks_keeps_edits_and_tells_what_was_kept(cx: &mut TestAppContext) {
    let mut log = small_plan();
    log.events.iter_mut().for_each(|e| e.mark_logged());
    let (e1, e2) = (log.events[0].id.clone(), log.events[1].id.clone());
    let mut plan = log.clone();
    plan.event_mut(&e1).unwrap().name = "集合".into();
    plan.event_mut(&e2).unwrap().name = "交代".into();
    let own = plan.add_event("散開", 5.0, DamageType::Unknown);
    let (window, view) = open_import(cx, plan);
    log.events.retain(|e| e.id == e1);
    import_done(cx, window, &view, super::ImportMode::EventsOnly, Ok(raid_room_fflogs::Fetched::Done(log)));
    view.read_with(cx, |v, _| {
        assert_eq!(v.plan.event(&e1).unwrap().name, "集合");
        assert!(v.plan.event(&own).is_some() && v.plan.event(&e2).is_some());
        let msg = v.import_msg.as_ref().unwrap();
        assert!(msg.text.contains("ログにない攻撃とフェーズ 2件は残しました") && msg.lost.is_none(), "{}", msg.text);
    });
}

/// 取り込みを押したら、Ctrl+Z は URL の欄ではなくプランに効く
#[gpui_kit::test]
fn undo_after_an_import_restores_the_plan(cx: &mut TestAppContext) {
    use gpui_kit::Focusable;
    let (window, view) = open_import(cx, small_plan());
    cx.update_window(window.into(), |_, window, cx| {
        let input = view.read(cx).url_input.focus_handle(cx);
        input.focus(window, cx);
    })
    .unwrap();
    click(cx, window, "do-import");
    let mut log = small_plan();
    log.title = "取り込んだもの".into();
    import_done(cx, window, &view, super::ImportMode::Replace, Ok(raid_room_fflogs::Fetched::Done(log)));
    assert_eq!(view.read_with(cx, |v, _| v.plan.title.clone()), "取り込んだもの");
    cx.dispatch_keystroke(window.into(), gpui_kit::Keystroke::parse("ctrl-z").unwrap());
    assert_eq!(view.read_with(cx, |v, _| v.plan.title.clone()), "テスト");
}

/// 照合の行を押すと、その人の列まで横に動き、その軽減に印が付く
#[gpui_kit::test]
fn pressing_a_deviation_shows_whose_and_which(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.members.extend((3..=8).map(|i| Member::with_job(format!("m{i}"), format!("D{i}"), "SAM")));
    let far = plan.add_placement("m8", "feint", 19.0);
    let (window, view) = open(cx, plan.clone());
    view.update(cx, |v, _| v.selection = Selection::Import);
    plan.placement_mut(&far).unwrap().time += 5.0;
    import_done(cx, window, &view, super::ImportMode::Compare, Ok(raid_room_fflogs::Fetched::Done(plan)));
    assert_eq!(view.read_with(cx, |v, _| v.board.h_off), 0.0);
    click(cx, window, "rev-0");
    view.read_with(cx, |v, _| {
        assert!(v.board.h_off > 0.0, "右の端の人の列まで動く");
        assert_eq!(v.review_log.as_ref().unwrap().pointed.as_ref().unwrap().1.as_ref(), Some(&far));
        assert_eq!(v.selection, Selection::Import, "一覧は残る");
    });
}

/// 「ギミックの詠唱も取り込む」は、アプリを開き直しても残る
#[gpui_kit::test]
fn import_options_are_remembered(cx: &mut TestAppContext) {
    let (window, view) = open_import(cx, small_plan());
    click(cx, window, "imp-casts");
    click(cx, window, "heal-spells");
    let ui = view.read_with(cx, |v, _| v.storage.load_ui_settings());
    assert!(!ui.import_casts && ui.import_heal_spells, "回復魔法は、初めは取り込まない");
}

/// 「回復魔法なし」では回復魔法の列と候補だけが消え、「軽減のみ」では回復のアビリティも消える
#[gpui_kit::test]
fn heal_spells_can_be_hidden(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.members[0] = Member::with_job("m1", "H1", "WHM");
    plan.placements.clear();
    for (id, t) in [("whm_medica3", 20.0), ("whm_tetragrammaton", 18.0), ("whm_asylum", 15.0), ("whm_temperance", 10.0)] {
        plan.add_placement("m1", id, t);
    }
    let (_, view) = open(cx, plan);
    let shown = |cx: &mut TestAppContext, no_heal_spells: bool, mit_only: bool| {
        view.update(cx, |v, cx| {
            (v.ui.no_heal_spells, v.ui.mit_only) = (no_heal_spells, mit_only);
            v.save_ui(cx);
            v.board.lanes["m1"].clone()
        })
    };
    assert_eq!(shown(cx, false, false), ["whm_temperance", "whm_asylum", "whm_tetragrammaton", "whm_medica3"]);
    assert_eq!(shown(cx, true, false), ["whm_temperance", "whm_asylum", "whm_tetragrammaton"]);
    assert_eq!(shown(cx, true, true), ["whm_temperance"]);
}

/// 1晩ぶんの照合は、2回以上ずれた軽減だけを並べ、プランを直すと更新される
#[gpui_kit::test]
fn reviewing_a_night_lists_repeated_deviations(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let pull = |late: f32| {
        let mut plan = small_plan();
        plan.placements[0].time += late;
        raid_room_core::Pull { plan, ..Default::default() }
    };
    let before = view.read_with(cx, |v, _| v.plan.to_json());
    view.update(cx, |v, cx| {
        v.selection = Selection::Import;
        v.set_review("ボス".into(), vec![pull(5.0), pull(5.0), pull(0.0)], true, cx);
    });
    frame(cx, window);
    assert!(has(cx, window, "habit-0"));
    assert!(!has(cx, window, "habit-1"));
    assert_eq!(view.read_with(cx, |v, _| v.plan.to_json()), before, "照合ではプランを変えない");
    // 予定のほうを5秒遅らせると、ずれるのは1回だけになるので消える
    view.update(cx, |v, cx| {
        v.plan.placements[0].time += 5.0;
        v.changed(cx);
    });
    frame(cx, window);
    assert!(!has(cx, window, "habit-0"));
}

/// 練習日ごとに控えが残り、次の練習日には、直った軽減と前回の回数が出る
#[gpui_kit::test]
fn reviewing_the_next_night_shows_what_was_fixed(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let member = plan.placements[0].member_id.clone();
    let skill = plan.placements[0].skill_id.clone();
    plan.placements[0].time = 10.0;
    plan.add_placement(&member, &skill, 100.0);
    let (window, view) = open(cx, plan.clone());
    // どの回も、1つ目と2つ目の使用が決めた秒数だけ遅れる
    let night = |report: &str, day: f64, late: [f32; 2]| {
        let mut log = plan.clone();
        for (p, s) in log.placements.iter_mut().zip(late) {
            p.time += s;
        }
        let pull = raid_room_core::Pull { plan: log, ..Default::default() };
        raid_room_fflogs::Night { report: report.into(), start_ms: day * 86_400_000.0, boss: "ボス".into(), pulls: vec![pull; 3] }
    };
    view.update(cx, |v, cx| {
        v.selection = Selection::Import;
        v.set_night_review(night("a", 1.0, [5.0, 5.0]), cx);
    });
    frame(cx, window);
    assert!(has(cx, window, "habit-1") && !has(cx, window, "fixed-0"), "はじめての日は、比べる相手がない");
    view.update(cx, |v, cx| v.set_night_review(night("b", 3.0, [0.0, 5.0]), cx));
    frame(cx, window);
    assert!(!has(cx, window, "fixed-0"), "直ったものはたたんである");
    click(cx, window, "toggle-fixed");
    frame(cx, window);
    assert!(has(cx, window, "fixed-0") && !has(cx, window, "fixed-1"));
    assert!(has(cx, window, "habit-0") && !has(cx, window, "habit-1"));
    view.read_with(cx, |v, _| assert_eq!(v.storage.load_practice(&v.plan_id).len(), 2));
}

/// いつも同じだけ遅れる軽減は、押すと予定のほうが動いて一覧から消える。元に戻せる
#[gpui_kit::test]
fn a_steady_delay_can_be_moved_into_the_plan(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.events.clear();
    let (window, view) = open(cx, plan.clone());
    let mut log = plan.clone();
    log.placements[0].time += 5.0;
    let pull = raid_room_core::Pull { plan: log, ..Default::default() };
    view.update(cx, |v, cx| {
        v.selection = Selection::Import;
        v.set_review("ボス".into(), vec![pull; 3], true, cx);
    });
    frame(cx, window);
    let p = plan.placements[0].clone();
    click(cx, window, ElementId::Name(format!("retime-{}", p.id).into()));
    frame(cx, window);
    assert_eq!(view.read_with(cx, |v, _| v.plan.placement(&p.id).unwrap().time), p.time + 5.0);
    assert!(!has(cx, window, "habit-0"));
    view.update(cx, |v, cx| v.undo(cx));
    assert_eq!(view.read_with(cx, |v, _| v.plan.placement(&p.id).unwrap().time), p.time);
}

/// コメントに返信・書き直し・削除ができ、表の中のコメントは表示を切り替えられる
#[gpui_kit::test]
fn comments_reply_edit_delete(cx: &mut TestAppContext) {
    use raid_room_core::CommentTarget;
    let mut plan = small_plan();
    let c = plan.add_comment(CommentTarget::Plan, "MT", "散開は南");
    let (window, view) = open(cx, plan);
    click(cx, window, "open-notes");
    frame(cx, window);
    // 返信
    click(cx, window, ElementId::Name(format!("reply-{c}").into()));
    cx.update_window(window.into(), |_, w, cx| {
        view.update(cx, |v, cx| {
            v.comments.input.update(cx, |s, cx| s.set_value("了解", w, cx));
            v.submit_comment(w, cx);
        })
    })
    .unwrap();
    view.read_with(cx, |v, _| {
        let r = v.plan.comments.iter().find(|x| x.body == "了解").expect("返信");
        assert_eq!(r.reply_to.as_deref(), Some(c.as_str()));
    });
    // 書き直し
    frame(cx, window);
    click(cx, window, ElementId::Name(format!("edit-{c}").into()));
    view.read_with(cx, |v, cx| assert_eq!(v.comments.input.read(cx).value(), "散開は南"));
    type_comment(cx, window, &view, "散開は北");
    cx.simulate_keystrokes(window.into(), "enter");
    view.read_with(cx, |v, _| {
        assert_eq!(v.plan.comments.len(), 2);
        assert!(v.plan.comments.iter().any(|x| x.body == "散開は北"));
    });
    // 書き直しているあいだに消しても、返信は残る。消したものには返信だけができる
    frame(cx, window);
    click(cx, window, ElementId::Name(format!("edit-{c}").into()));
    click(cx, window, ElementId::Name(format!("del-{c}").into()));
    frame(cx, window);
    let reply = view.read_with(cx, |v, _| {
        assert!(v.plan.comments.len() == 2 && v.plan.comments[0].is_removed());
        assert_eq!(v.plan.comments[1].body, "了解");
        v.plan.comments[1].id.clone()
    });
    assert!(has(cx, window, ElementId::Name(format!("reply-{c}").into())));
    assert!(!has(cx, window, ElementId::Name(format!("edit-{c}").into())));
    assert!(!has(cx, window, ElementId::Name(format!("del-{c}").into())));
    // 返信がなくなれば、元のコメントも消える
    click(cx, window, ElementId::Name(format!("del-{reply}").into()));
    view.read_with(cx, |v, _| assert!(v.plan.comments.is_empty()));
    // 表示の切り替え
    let before = view.read_with(cx, |v, _| v.ui.show_notes);
    click(cx, window, "show-notes");
    assert_eq!(view.read_with(cx, |v, _| v.ui.show_notes), !before);
}

/// FF Logs にログインしていないときは、取り込みの代わりにログインの案内を出す
#[gpui_kit::test]
fn import_panel_guides_fflogs_setup(cx: &mut TestAppContext) {
    let (window, _view) = open(cx, small_plan());
    click(cx, window, "open-import");
    frame(cx, window);
    assert!(has(cx, window, "ff-open-clients"));
    assert!(has(cx, window, "ff-login"));
    assert!(!has(cx, window, "do-import"));
}

/// 新しい版があるときだけ、ツールバーに知らせのボタンを出す
#[gpui_kit::test]
fn update_notice_only_when_newer(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    assert!(!has(cx, window, "update-available"), "テスト用の起動では確かめない（出さない）");
    view.update(cx, |v, cx| {
        v.update_available = Some(crate::platform::update::Release { version: "v9.0.0".into(), url: "https://example.com".into() });
        cx.notify();
    });
    frame(cx, window);
    assert!(has(cx, window, "update-available"));
}

/// 人数を変えられる: 4人の新しいプラン、ジョブ未定の枠、枠を足す・消す
#[gpui_kit::test]
fn party_size_and_undecided_slots(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.new_plan(4, cx);
    });
    let (n, first) = view.read_with(cx, |v, _| (v.plan.members.len(), v.plan.members[0].clone()));
    assert_eq!(n, 4);
    assert_eq!(first.job_label(), "タンク（未定）");
    // 見出しから枠を選び、ジョブ未定のまま「キャスター」にする
    let mid = first.id.clone();
    view.update(cx, |v, cx| {
        v.selection = Selection::Member(mid.clone());
        cx.notify();
    });
    click(cx, window, "slot-キャスター");
    assert_eq!(view.read_with(cx, |v, _| v.plan.member(&mid).unwrap().job_label()), "キャスター（未定）");
    // ジョブを決める
    click(cx, window, "job-RDM");
    assert!(view.read_with(cx, |v, _| v.plan.member(&mid).unwrap().has_job()));
    // 枠を足すと5人、足した枠が選ばれる。消すと4人に戻る
    click(cx, window, "mem-add");
    let (n, sel) = view.read_with(cx, |v, _| (v.plan.members.len(), v.selection.clone()));
    assert_eq!(n, 5);
    assert!(matches!(sel, Selection::Member(_)));
    click(cx, window, "mem-remove");
    assert_eq!(view.read_with(cx, |v, _| v.plan.members.len()), 4);
}

/// HP の判定は、何も押さなくても出る。倒れる見込みの攻撃と、攻撃のパネルの HP バー
#[gpui_kit::test]
fn hp_check_is_always_shown(cx: &mut TestAppContext) {
    let mut p = small_plan();
    p.members[0].max_hp = Some(200_000);
    p.members[1].max_hp = Some(100_000);
    p.events[0].max_damage = Some(150_000); // 全体攻撃: H1 は軽減なしでは倒れる
    let (window, view) = open(cx, p);
    frame(cx, window);
    view.read_with(cx, |v, _| {
        assert_eq!(v.board.lethal, vec!["e1".to_string()]);
        assert!(!v.board.shortfalls.contains(&"e1".to_string()), "ドクロで出すので、軽減が足りない攻撃には数えない");
    });
    click(cx, window, "lethal");
    view.read_with(cx, |v, _| assert!(matches!(&v.selection, Selection::Event(id) if id == "e1")));
    frame(cx, window);
    assert!(has(cx, window, ElementId::Name("hp-m2".into())), "攻撃のパネルに HP バー");
}

/// 1行にまとまった攻撃は、代表でないほうが倒れる見込みでも、行の印になる
#[gpui_kit::test]
fn a_merged_row_marks_its_most_dangerous_attack(cx: &mut TestAppContext) {
    let mut p = small_plan();
    p.members[0].max_hp = Some(200_000);
    p.members[1].max_hp = Some(100_000);
    p.events[0].max_damage = Some(10_000);
    let mut second = p.events[0].clone();
    second.id = "e-second".into();
    second.time += 0.5;
    second.max_damage = Some(150_000);
    p.events.push(second);
    let (_window, view) = open(cx, p);
    view.read_with(cx, |v, _| {
        let group: Vec<_> = v.plan.events.iter().filter(|e| e.id == "e1" || e.id == "e-second").collect();
        let (e, s) = v.board.most_at_risk(&group).expect("危ない攻撃");
        assert!(e.id == "e-second" && s.lethal());
        assert!(v.board.most_at_risk(&group[..1]).is_none(), "余裕のある攻撃だけなら印はない");
    });
}

/// HP の分からないプラン（手で作ったもの）では、HP の判定を出さず、「軽減が足りない攻撃」に数える
#[gpui_kit::test]
fn hp_check_is_absent_without_log_data(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    assert!(!has(cx, window, "lethal"));
    assert!(!has(cx, window, ElementId::Name("hp-m2".into())));
    view.read_with(cx, |v, _| assert!(v.board.shortfalls.contains(&"e1".to_string())));
}

/// 「?」から、このアプリについて（版・著作権表示）が見られる
#[gpui_kit::test]
fn help_shows_about_and_copyright(cx: &mut TestAppContext) {
    let (window, _view) = open(cx, small_plan());
    frame(cx, window);
    assert!(!has(cx, window, "about"));
    click(cx, window, "help-btn");
    frame(cx, window);
    assert!(has(cx, window, "about"));
    assert!(has(cx, window, "about-licenses"), "部品のライセンスは、配るものから見られるようにする決まり");
}

/// `token` に保存したログインを使う Google の認証（ファイルがなければ、まだログインしていない）
fn google_user(token: &std::path::Path) -> crate::platform::google::GoogleAuth {
    let client = raid_room_sheets::ClientSecret { client_id: "id".into(), client_secret: "s".into() };
    let app = raid_room_sheets::InstalledApp::new(client, token, crate::platform::http());
    crate::platform::google::GoogleAuth::User(std::sync::Arc::new(app))
}

/// ほかの人が作ったシートを開けなかったら、ブラウザで選ぶ案内を出す。選んでも開けなければ、共有のしかたを伝える
#[gpui_kit::test]
fn sheets_are_picked_in_the_browser_first(cx: &mut TestAppContext) {
    const ID: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdEf";
    let (window, view) = open(cx, small_plan());
    let dir = std::env::temp_dir().join(format!("raid-room-pick-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let token = dir.join("google_token.json");
    let login = |token: &std::path::Path| Some(Ok(google_user(token)));
    view.update(cx, |v, cx| {
        in_room(v);
        v.sheets.google = login(&token);
        v.selection = Selection::Sheets;
        cx.notify();
    });
    frame(cx, window);
    assert!(has(cx, window, "g-login"));

    let scope = raid_room_sheets::auth::USER_SCOPE;
    std::fs::write(&token, format!(r#"{{"refresh_token":"r","scope":"{scope}"}}"#)).unwrap();
    let denied = raid_room_sheets::Error::Api("スプレッドシートが見つかりません: not found".into());
    window
        .update(cx, |_, _, cx| {
            view.update(cx, |v, cx| {
                v.sheets.google = login(&token);
                cx.notify();
            })
        })
        .unwrap();
    view.update(cx, |v, cx| {
        v.sheet_failed(ID, &denied);
        cx.notify();
    });
    frame(cx, window);
    assert!(has(cx, window, "sheet-allow") && has(cx, window, "sheet-pick"));
    // 選ばずに戻ったら、案内を残す
    view.update(cx, |v, cx| v.google_opened(Some(ID.into()), &[], Some(super::google_login::After::Join(ID.into())), cx));
    view.read_with(cx, |v, _| {
        assert!(matches!(v.sheets.confirm, Some(super::sheets::SheetConfirm::Allow(_))));
        assert!(v.sheets.msg.as_ref().is_some_and(|m| m.contains("選ばれなかった")));
    });
    view.update(cx, |v, cx| {
        v.google_opened(Some(ID.into()), &[ID.to_string()], None, cx);
        assert!(v.sheets.confirm.is_none());
        v.sheet_failed(ID, &denied);
        assert!(v.sheets.confirm.is_none() && v.sheets.msg.as_ref().is_some_and(|m| m.contains("編集者")));
        // 別のシートは、また選んでもらう
        v.sheet_failed("other", &denied);
        assert!(v.sheets.confirm.is_some());
        // ログインし直したら（別のアカウントかもしれない）、同じシートでもまた選んでもらう
        v.sheets.confirm = None;
        v.google_opened(None, &[], None, cx);
        v.sheet_failed(ID, &denied);
        assert!(matches!(v.sheets.confirm, Some(super::sheets::SheetConfirm::Allow(_))));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// 同期でぶつかったら、1つずつアプリ / シートを選べる。やめると選んだ内容も消える
#[gpui_kit::test]
fn sync_conflicts_are_chosen_one_by_one(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let conflict = |key: &str, label: &str| raid_room_sheets::Conflict {
        key: key.into(),
        label: label.into(),
        local: "北".into(),
        remote: "南".into(),
    };
    view.update(cx, |v, cx| {
        in_room(v);
        v.sheets.google = Some(Ok(crate::platform::google::GoogleAuth::Service(
            std::sync::Arc::new(raid_room_sheets::StaticToken("t".into())),
            String::new(),
        )));
        v.selection = Selection::Sheets;
        v.sheets.confirm = Some(super::sheets::SheetConfirm::Conflicts {
            key: v.plan_id.clone(),
            title: "テスト".into(),
            conflicts: vec![conflict("comments:c1:body", "コメント「散開」の内容"), conflict("events:e1:name", "攻撃「全体攻撃」の名前")],
        });
        cx.notify();
    });
    frame(cx, window);
    assert!(has(cx, window, "sheet-conflicts"));
    click(cx, window, "pick-remote-0");
    click(cx, window, "pick-local-1");
    view.read_with(cx, |v, _| {
        assert_eq!(v.sheets.choices.get("comments:c1:body"), Some(&raid_room_sheets::Choice::Remote));
        assert_eq!(v.sheets.choices.get("events:e1:name"), Some(&raid_room_sheets::Choice::Local));
    });
    click(cx, window, "conflicts-cancel");
    view.read_with(cx, |v, _| assert!(v.sheets.confirm.is_none() && v.sheets.choices.is_empty()));
}

/// 同梱の定義に、ランパートの名前が変わり、リプライザルがなくなった次のパッチ（テスト用の 99.0）を足したもの
fn two_patches() -> raid_room_core::SkillLibrary {
    use raid_room_core::{SkillBook, SkillLibrary, skill::BUNDLED_SKILLS};
    let src = BUNDLED_SKILLS[0]
        .replacen("game_version = \"7.5\"", "game_version = \"99.0\"", 1)
        .replacen("id = \"rampart\"", "id = \"rampart2\"\nreplaces = [\"rampart\"]", 1)
        .replacen("id = \"reprisal\"", "id = \"reprisal_old\"", 1);
    SkillLibrary::from_books(vec![SkillBook::from_toml(BUNDLED_SKILLS[0]).unwrap(), SkillBook::from_toml(&src).unwrap()]).unwrap()
}

/// 概要のボタンからパッチを変える。変える前に一覧が出て、変えたあとは元に戻せる
#[gpui_kit::test]
fn patch_is_changed_from_the_overview(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.game_version = "7.5".into();
    plan.add_placement("m1", "rampart", 18.0);
    plan.add_placement("m1", "reprisal", 19.0);
    let before = plan.placements.len();
    let mut start = Startup::offline(plan);
    start.skills = two_patches();
    let (window, view) = open_with(cx, start);
    frame(cx, window);
    assert!(has(cx, window, "patch-version"));
    click(cx, window, "patch-open");
    assert!(view.read_with(cx, |v, _| v.selection == Selection::Patch));
    click(cx, window, "patch-99.0");
    assert!(has(cx, window, "patch-apply"), "選ぶと、変えたときの一覧と変えるボタンが出る");
    click(cx, window, "patch-apply");
    view.read_with(cx, |v, _| {
        assert_eq!(v.plan.game_version, "99.0");
        assert_eq!(v.book.game_version, "99.0", "画面もそのパッチの定義で描く");
        assert!(v.plan.placements.iter().any(|p| p.skill_id == "rampart2"), "名前の変わったものは移る");
        assert!(v.plan.placements.iter().all(|p| p.skill_id != "rampart" && p.skill_id != "reprisal"), "なくなったものは外す");
    });
    view.update(cx, |v, cx| v.undo(cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.plan.game_version, "7.5");
        assert_eq!(v.book.game_version, "7.5");
        assert_eq!(v.plan.placements.len(), before);
    });
}

/// このアプリにないパッチのプランは、警告を出す（変えるボタンは出さない）
#[gpui_kit::test]
fn unknown_patch_is_warned(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.game_version = "100.0".into();
    let (window, view) = open(cx, plan);
    frame(cx, window);
    assert!(has(cx, window, "patch-version"));
    assert!(!has(cx, window, "patch-open"));
    view.read_with(cx, |v, _| assert_eq!(v.plan_patch(), "100.0"));
}

/// ほかのウィンドウで同じプランが直されたら、何を選んでいても、どの画面でも知らせを出す
#[gpui_kit::test]
fn a_plan_changed_in_another_window_is_shown(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    assert!(!has(cx, window, "disk-changed"));
    view.update(cx, |v, cx| {
        v.disk_changed = true;
        cx.notify();
    });
    frame(cx, window);
    assert!(has(cx, window, "disk-changed") && !has(cx, window, "side"));
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    assert!(has(cx, window, "disk-changed"));
    for mode in ["tab-review", "mode-schedule"] {
        click(cx, window, mode);
        frame(cx, window);
        assert!(has(cx, window, "disk-changed"), "{mode}");
    }
    click(cx, window, "merge-disk");
    frame(cx, window);
    assert!(!has(cx, window, "disk-changed"));
}

/// 最後の練習日（なければ今日）の1週間後に、練習日を1つ足す
fn add_day(v: &mut PlannerView, cx: &mut gpui_kit::Context<PlannerView>) {
    let last = v.room.schedule.sessions.last().map(|s| s.date.clone()).unwrap_or_else(crate::platform::today);
    v.add_sessions(&[raid_room_core::schedule::add_days(&last, 7).unwrap()].into(), "21:00", "", cx);
}

/// カレンダーで「毎日」を選んで休みの日を外すと、まとめて足せる。元に戻すのは1回
#[gpui_kit::test]
fn a_month_of_practice_is_added_from_the_calendar(cx: &mut TestAppContext) {
    use raid_room_core::schedule::{add_days, month_days, parse_date, shift_month};
    let (window, view) = open(cx, small_plan());
    click(cx, window, "mode-schedule");
    click(cx, window, "schedule-add");
    assert!(has(cx, window, "new-sessions"));
    // 来月のカレンダー
    click(cx, window, "month-next");
    let (y, m, _) = parse_date(&crate::platform::today()).unwrap();
    let (y, m) = shift_month((y, m), 1);
    let (lead, days) = month_days(y, m);
    let picked = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.days.calendar.picked.iter().cloned().collect::<Vec<_>>());
    click(cx, window, "pick-every-day");
    assert_eq!(picked(cx), days);
    // 火曜は休み、最初の日も休み（火曜なら次の日）
    click(cx, window, "weekday-2");
    let off = if lead == 2 { 1 } else { 0 };
    click(cx, window, format!("day-{}", days[off]));
    let want: Vec<String> = days.iter().enumerate().filter(|(i, _)| (lead + i) % 7 != 2 && *i != off).map(|(_, d)| d.clone()).collect();
    assert_eq!(picked(cx), want);
    // 読めない時刻のままでは足せない
    let clock = |cx: &mut TestAppContext, i: usize, text: &'static str| {
        cx.update_window(window.into(), |_, window, cx| {
            view.update(cx, |v, cx| v.days.calendar.clock[i].update(cx, |s, cx| s.set_value(text, window, cx)))
        })
        .unwrap();
    };
    clock(cx, 1, "夜中");
    click(cx, window, "new-sessions-add");
    view.read_with(cx, |v, _| assert!(v.room.schedule.sessions.is_empty()));
    clock(cx, 1, "24時");
    click(cx, window, "new-sessions-add");
    frame(cx, window);
    view.read_with(cx, |v, _| {
        let s = &v.room.schedule.sessions;
        assert_eq!(s.iter().map(|s| s.date.clone()).collect::<Vec<_>>(), want);
        assert!(s.iter().all(|s| (s.start.as_str(), s.end.as_str()) == ("21:00", "24:00")));
        assert_eq!(v.selection, Selection::None);
        assert!(v.days.calendar.picked.is_empty());
    });
    // もう一度開くと、時刻は前と同じ。「毎日」は練習日のない日だけを選ぶ
    click(cx, window, "schedule-add");
    view.update(cx, |v, cx| {
        v.days.calendar.picked.clear();
        cx.notify();
    });
    view.read_with(cx, |v, cx| assert_eq!(v.days.calendar.clock[1].read(cx).value().to_string(), "24:00"));
    press(cx, window, "escape");
    assert!(!has(cx, window, "new-sessions"));
    // まとめて足した分は、1回で元に戻る
    click(cx, window, "undo");
    view.read_with(cx, |v, _| assert!(v.room.schedule.sessions.is_empty()));
    // 過ぎた日は選べない
    let yesterday = add_days(&crate::platform::today(), -1).unwrap();
    click(cx, window, "schedule-add");
    view.update(cx, |v, cx| {
        v.days.calendar.show(&yesterday);
        cx.notify();
    });
    click(cx, window, format!("day-{yesterday}"));
    assert!(picked(cx).is_empty());
    // 選んだ日は、閉じて開いても残るが、別の部屋には持ち越さない
    click(cx, window, "month-next");
    click(cx, window, "month-next");
    click(cx, window, "pick-every-day");
    let chosen = picked(cx);
    assert!(!chosen.is_empty());
    press(cx, window, "escape");
    click(cx, window, "schedule-add");
    assert_eq!(picked(cx), chosen);
    view.update(cx, |v, _| {
        v.selection = Selection::None;
        v.open_room("ほかの部屋".into());
    });
    click(cx, window, "schedule-add");
    assert!(picked(cx).is_empty());
}

/// 練習日の日付を、カレンダーで選び直す。書きかけのメモも一緒に入る
#[gpui_kit::test]
fn a_practice_moves_to_a_day_picked_on_the_calendar(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "mode-schedule");
    view.update(cx, |v, cx| v.add_sessions(&["2090-01-10".to_string()].into(), "21:00", "", cx));
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| {
            v.days.inputs[3].input.update(cx, |s, cx| s.set_value("零式4層", window, cx));
            v.days.inputs[0].input.update(cx, |s, cx| s.set_value("来月", window, cx));
            v.commit_session_inputs(cx);
        })
    })
    .unwrap();
    let id = view.read_with(cx, |v, _| v.room.schedule.sessions[0].id.clone());
    // 読めない日付は、欄を開いても、カレンダーで選べば捨てる
    click(cx, window, format!("date-{id}"));
    click(cx, window, "month-next");
    click(cx, window, "day-2090-02-03");
    frame(cx, window);
    view.read_with(cx, |v, cx| {
        let s = &v.room.schedule.sessions[0];
        assert_eq!((s.date.as_str(), s.memo.as_str()), ("2090-02-03", "零式4層"));
        assert_eq!(v.days.inputs[0].input.read(cx).value().to_string(), "2090/2/3");
        assert!(v.days.inputs[0].refusal(cx).is_none() && v.status.is_empty(), "書きかけの読めない日付は捨てる: {}", v.status);
    });
    assert!(!has(cx, window, "day-2090-02-03"), "選んだらカレンダーを閉じる");
}

/// 左端の列で日程に切り替え、練習日を足し、出欠をクリックで変え、日付をパネルで直す
#[gpui_kit::test]
fn schedule_sessions_and_replies(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| v.room.set_members(vec![super::people_tests::person("a", "MT", &[])]));
    frame(cx, window);
    assert!(has(cx, window, "mode-schedule"));
    click(cx, window, "mode-schedule");
    view.read_with(cx, |v, _| assert_eq!(v.mode, super::Mode::Schedule));
    assert!(!has(cx, window, "conflicts"), "日程の画面では軽減表の道具を出さない");
    view.update(cx, add_day);
    let sid = view.read_with(cx, |v, _| {
        assert_eq!(v.room.schedule.sessions.len(), 1);
        let s = &v.room.schedule.sessions[0];
        assert_eq!(v.selection, Selection::Session(s.id.clone()), "足した練習日を選ぶ");
        s.id.clone()
    });
    assert!(!has(cx, window, "side"), "日程は表の上で直す。右のパネルは出さない");
    // MT（1列目）の出欠: ○ → △
    click(cx, window, format!("reply-{sid}-0"));
    click(cx, window, format!("reply-{sid}-0"));
    view.read_with(cx, |v, _| {
        let r = &v.room.schedule.get(&sid).unwrap().replies;
        assert_eq!(r.get("MT").map(|r| r.status), Some(raid_room_core::Attend::Maybe));
    });
    // 日付とメモを打って確定
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| {
            v.days.inputs[0].input.update(cx, |s, cx| s.set_value("2030/1/15", window, cx));
            v.days.inputs[3].input.update(cx, |s, cx| s.set_value("零式4層", window, cx));
            v.commit_session_inputs(cx);
        })
    })
    .unwrap();
    view.read_with(cx, |v, _| {
        let s = v.room.schedule.get(&sid).unwrap();
        assert_eq!((s.date.as_str(), s.memo.as_str()), ("2030-01-15", "零式4層"));
    });
    // 次の週にも足す（S6）
    click(cx, window, "schedule-repeat");
    view.read_with(cx, |v, _| {
        let dates: Vec<_> = v.room.schedule.sessions.iter().map(|s| s.date.as_str()).collect();
        assert_eq!(dates, ["2030-01-15", "2030-01-22"]);
    });
    // 消す
    click(cx, window, format!("session-delete-{sid}"));
    view.read_with(cx, |v, _| {
        assert!(v.room.schedule.sessions.len() == 1 && v.room.schedule.get(&sid).is_none() && v.selection == Selection::None)
    });
    // 消した練習日は、出欠ごと戻せる
    click(cx, window, "undo");
    frame(cx, window);
    view.read_with(cx, |v, _| {
        let s = v.room.schedule.get(&sid).expect("戻る");
        assert_eq!((s.date.as_str(), s.memo.as_str()), ("2030-01-15", "零式4層"));
        assert_eq!(v.room.schedule.sessions[0].id, sid, "日付の順に入る");
    });
    // 軽減表に戻る
    click(cx, window, "plan-test");
    view.read_with(cx, |v, _| assert_eq!(v.mode, super::Mode::Plan));
}

/// ゴミ箱は続けて押せて、次々に消える。Ctrl+Z で1つずつ戻る
#[gpui_kit::test]
fn days_can_be_deleted_one_after_another(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "mode-schedule");
    view.update(cx, |v, cx| (0..3).for_each(|_| add_day(v, cx)));
    frame(cx, window);
    let days = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.room.schedule.sessions.clone());
    let all = days(cx);
    view.update(cx, |v, _| v.selection = Selection::Sheets);
    frame(cx, window);
    for s in &all {
        click(cx, window, format!("session-delete-{}", s.id));
        frame(cx, window);
    }
    assert!(days(cx).is_empty());
    view.read_with(cx, |v, _| assert_eq!(v.selection, Selection::Sheets, "欄が閉じると、ゴミ箱の場所がずれる"));
    for left in (0..3).rev() {
        press(cx, window, "ctrl-z");
        assert_eq!(days(cx), all[left..]);
    }
}

/// Ctrl+Z は、見えている画面のものだけを戻す。日程は、消した練習日も答えも1つずつ戻り、見えない軽減表は変わらない
#[gpui_kit::test]
fn undo_only_touches_the_screen_in_view(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let press = |cx: &mut TestAppContext, key: &'static str| press(cx, window, key);
    view.update(cx, |v, cx| {
        v.plan.placements.clear();
        v.changed(cx);
    });
    click(cx, window, "mode-schedule");
    frame(cx, window);
    press(cx, "ctrl-z"); // 日程では、まだ何もしていない
    view.update(cx, |v, cx| {
        add_day(v, cx);
        add_day(v, cx);
        let ids: Vec<_> = v.room.schedule.sessions.iter().map(|s| s.id.clone()).collect();
        v.cycle_reply(&ids[0], "MT", cx);
        v.delete_session(&ids[0], cx);
        v.delete_session(&ids[1], cx);
    });
    frame(cx, window);
    press(cx, "ctrl-z");
    view.read_with(cx, |v, _| {
        assert_eq!(v.room.schedule.sessions.len(), 1);
        assert_eq!(v.selection, Selection::Session(v.room.schedule.sessions[0].id.clone()), "戻った日を選ぶ");
    });
    press(cx, "ctrl-z");
    let answered = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| (v.room.schedule.sessions.len(), v.room.schedule.sessions[0].replies.contains_key("MT")))
    };
    assert_eq!(answered(cx), (2, true));
    press(cx, "ctrl-z");
    assert_eq!(answered(cx), (2, false));
    press(cx, "ctrl-y");
    assert_eq!(answered(cx), (2, true));
    // 欄で直して Enter を押したら、続けて押した Ctrl+Z は日程に効く
    view.update(cx, |v, _| v.days.shifted = None);
    click(cx, window, format!("memo-{}", view.read_with(cx, |v, _| v.room.schedule.sessions[0].id.clone())));
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| {
            v.days.inputs[3].input.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_value("零式4層", window, cx)
            })
        })
    })
    .unwrap();
    let memo = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.room.schedule.sessions[0].memo.clone());
    press(cx, "enter");
    assert_eq!(memo(cx), "零式4層");
    press(cx, "ctrl-z");
    assert_eq!((memo(cx).as_str(), answered(cx)), ("", (2, true)));
    // 直前の回の画面には、戻すものがない
    click(cx, window, "plan-test");
    click(cx, window, "tab-review");
    frame(cx, window);
    press(cx, "ctrl-z");
    view.read_with(cx, |v, _| {
        assert_eq!(v.storage.load_room(&v.room_id).schedule, v.room.schedule, "保存もされる");
        assert!(v.plan.placements.is_empty(), "見えない軽減表は変わらない");
    });
    // コメントを書きかけて日程を見てきても、軽減表の Ctrl+Z が効く
    click(cx, window, "plan-test");
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| view.update(cx, |v, cx| v.comments.input.update(cx, |s, cx| s.focus(window, cx))))
        .unwrap();
    click(cx, window, "mode-schedule");
    click(cx, window, "plan-test");
    frame(cx, window);
    press(cx, "ctrl-z");
    view.read_with(cx, |v, _| assert!(!v.plan.placements.is_empty()));
}

/// 消した練習日を足し直して、そこにほかの人が答えても、消した日の答えとは混ざらず、両方残せる
#[gpui_kit::test]
fn a_deleted_day_and_its_replacement_stay_apart(cx: &mut TestAppContext) {
    let (_window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        add_day(v, cx);
        let old = v.room.schedule.sessions[0].id.clone();
        v.cycle_reply(&old, "MT", cx);
        v.delete_session(&old, cx);
        add_day(v, cx);
        let new = v.room.schedule.sessions[0].id.clone();
        assert_ne!(old, new);
        // 同期で、足し直した日に ST が答えた
        v.room.schedule.set_reply(&new, "ST", Some(raid_room_core::Attend::Yes));
        v.save_room();
        v.undo_schedule(cx); // 足した日は、答えがあるので残る
        assert!(v.room.schedule.get(&new).is_some() && v.status.contains("ほかの人"), "{}", v.status);
        v.undo_schedule(cx);
        let names = |id: &str| v.room.schedule.get(id).unwrap().replies.keys().cloned().collect::<Vec<_>>();
        assert_eq!((names(&old), names(&new)), (vec!["MT".to_string()], vec!["ST".to_string()]));
    });
}

/// 年のない日付は、今日以降で最も近い日になり、どの年にしたかが欄に出る。Enter を押していないメモも、同期の前に入る
#[gpui_kit::test]
fn session_inputs_are_read_before_the_sync(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    // 部屋にいて、ログインはまだ（通信はしない）
    view.update(cx, |v, _| {
        in_room(v);
        v.sheets.google = Some(Ok(google_user(std::path::Path::new("/nonexistent/google_token.json"))));
    });
    click(cx, window, "mode-schedule");
    view.update(cx, add_day);
    frame(cx, window);
    // 60日前の日を、年なしで書く
    let today = crate::platform::today();
    let past = raid_room_core::schedule::add_days(&today, -60).unwrap();
    let (y, m, d) = raid_room_core::schedule::parse_date(&past).unwrap();
    let write = |cx: &mut TestAppContext, i: usize, text: String| {
        cx.update_window(window.into(), |_, window, cx| {
            view.update(cx, |v, cx| v.days.inputs[i].input.update(cx, |s, cx| s.set_value(text, window, cx)))
        })
        .unwrap();
    };
    write(cx, 0, format!("{m}/{d}"));
    write(cx, 3, "零式4層".into());
    view.update(cx, |v, cx| v.room_sync(cx));
    view.read_with(cx, |v, _| {
        let s = &v.room.schedule.sessions[0];
        assert_eq!((s.date.as_str(), s.memo.as_str()), (format!("{}-{m:02}-{d:02}", y + 1).as_str(), "零式4層"));
    });
    // 欄に年が出る。書きかけのほかの欄はそのまま
    write(cx, 3, "零式4層 後半".into());
    frame(cx, window);
    view.read_with(cx, |v, cx| {
        let shown = |i: usize| v.days.inputs[i].input.read(cx).value().to_string();
        assert_eq!((shown(0), shown(3)), (format!("{}/{m}/{d}", y + 1), "零式4層 後半".to_string()));
    });
    // 読めない日付は変えず、書き直すまで理由を欄の下に出す
    let refusal = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.days.inputs[0].refusal(cx));
    let id = view.read_with(cx, |v, _| v.room.schedule.sessions[0].id.clone());
    click(cx, window, format!("date-{id}"));
    write(cx, 0, "来週の金".into());
    view.update(cx, |v, cx| v.commit_session_inputs(cx));
    frame(cx, window);
    assert!(refusal(cx).is_some());
    assert!(has(cx, window, "session-refused"));
    view.read_with(cx, |v, _| assert_eq!(v.room.schedule.sessions[0].date, format!("{}-{m:02}-{d:02}", y + 1)));
    write(cx, 0, "2030/1/15".into());
    view.update(cx, |v, cx| v.commit_session_inputs(cx));
    frame(cx, window);
    assert!(refusal(cx).is_none() && !has(cx, window, "session-refused"));
    view.read_with(cx, |v, _| assert_eq!(v.room.schedule.sessions[0].date, "2030-01-15"));
}

/// 部屋に入る前に出した練習日が、入った部屋にないとき、足すか聞く。足せば出欠も付いてくる
#[gpui_kit::test]
fn sessions_made_before_connecting_can_be_brought_along(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let mut in_sheet = raid_room_core::Schedule::default();
    let there = in_sheet.add("2090-01-08", "21:00", "", "s");
    in_sheet.set_reply(&there, "MT", Some(raid_room_core::Attend::Yes));
    view.update(cx, |v, cx| {
        let id = v.room.schedule.add("2090-01-15", "22:00", "24:00", "t");
        v.room.schedule.set_reply(&id, "MT", Some(raid_room_core::Attend::Yes));
        // シートにもある日。メモと、シートにない人の答えだけを足す
        let same = v.room.schedule.add("2090-01-08", "21:00", "", "t");
        v.room.schedule.set_reply(&same, "ST", Some(raid_room_core::Attend::No));
        v.room.schedule.set_reply(&same, "MT", Some(raid_room_core::Attend::No));
        v.room.schedule.get_mut(&same).unwrap().memo = "新年会".into();
        v.room.schedule.add("2020-01-08", "21:00", "", "t"); // 過ぎた
        v.save_room();
        v.storage.save_room("sheet", &raid_room_store::Room { schedule: in_sheet.clone(), ..Default::default() }).unwrap();
        assert!(v.enter_room("sheet", cx));
        assert_eq!(v.room.schedule, in_sheet, "聞くまでは足さない");
        assert!(v.status.contains("練習日 2件"), "{}", v.status);
    });
    click(cx, window, "mode-schedule");
    frame(cx, window);
    assert!(has(cx, window, "left-behind"));
    click(cx, window, "left-behind-add");
    frame(cx, window);
    assert!(!has(cx, window, "left-behind"));
    view.read_with(cx, |v, _| {
        let s = &v.room.schedule.sessions;
        assert_eq!((s.len(), s[1].date.as_str(), s[1].end.as_str()), (2, "2090-01-15", "24:00"));
        assert!(s[1].replies.contains_key("MT"));
        assert!(s[0].memo == "新年会" && s[0].replies.contains_key("ST"), "{:?}", s[0]);
        assert_eq!(s[0].replies["MT"].status, raid_room_core::Attend::Yes);
        assert!(v.status.contains("MT") && !v.status.contains("ST"), "{}", v.status);
        assert_eq!(v.storage.load_room(raid_room_store::LOCAL_ROOM).schedule.sessions.len(), 3, "元の部屋には残す");
        assert_eq!(v.storage.load_room("sheet").schedule, v.room.schedule);
    });
}

/// 前の部屋の同期の知らせや確認を、別の部屋に持ち越さない
#[gpui_kit::test]
fn entering_another_room_forgets_the_last_sync(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    cx.update_window(window.into(), |_, _, cx| {
        view.update(cx, |v, cx| {
            v.sheets.msg = Some("同期しました".into());
            v.sheets.warnings = vec!["取り込んでいません".into()];
            v.sheets.unread = true;
            v.sheets.confirm = Some(super::sheets::SheetConfirm::Allow("x".into()));
            v.sheets.choices.insert("events:e1:name".into(), raid_room_sheets::Choice::Local);
            assert!(v.enter_room("other", cx));
            let s = &v.sheets;
            assert!(s.msg.is_none() && s.warnings.is_empty() && !s.unread && s.confirm.is_none() && s.choices.is_empty());
        })
    })
    .unwrap();
}

/// 枠がほかの人に消されて同期で外れたものは、同期のパネルを開いていなくても分かり、書きかけのコメントも残る
#[gpui_kit::test]
fn what_the_sync_took_away_is_told_outside_the_sheet_panel(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let member = plan.members[0].clone();
    let slot = |time: f32| raid_room_core::CommentTarget::Member { member: member.id.clone(), time };
    plan.add_comment(slot(5.0), "MT", "南で受ける");
    let (window, view) = open(cx, plan.clone());
    view.update(cx, |v, _| v.selection = Selection::Slot { member_id: member.id.clone(), time: 5.0 });
    frame(cx, window);
    cx.update_window(window.into(), |_, w, cx| {
        view.update(cx, |v, cx| v.comments.input.update(cx, |s, cx| s.set_value("書きかけ", w, cx)))
    })
    .unwrap();
    view.update(cx, |v, cx| {
        let mut synced = plan.clone();
        synced.remove_member(&member.id);
        finish_sync(v, &plan, Some(&plan), &synced, &Default::default(), cx);
        assert!(v.sheets.unread && v.status.as_ref() == "同期の知らせが 1件あります", "{}", v.status);
        assert_eq!(v.sheets.warnings.len(), 1, "{:?}", v.sheets.warnings);
    });
    frame(cx, window);
    click(cx, window, "room-bell");
    frame(cx, window);
    view.read_with(cx, |v, _| assert!(!v.sheets.unread && v.status.is_empty()));
    click(cx, window, "open-notes");
    frame(cx, window);
    view.read_with(cx, |v, cx| assert_eq!(v.comments.input.read(cx).value(), "書きかけ"));
}

/// シートのパネルから同期したときも、行き先のなくなった書きかけは、プラン全体のコメントの欄に見えている
#[gpui_kit::test]
fn a_moved_draft_is_visible_after_syncing_from_the_panel(cx: &mut TestAppContext) {
    let plan = small_plan();
    let event = plan.events[0].id.clone();
    let (window, view) = open(cx, plan.clone());
    view.update(cx, |v, _| v.selection = Selection::Event(event.clone()));
    frame(cx, window);
    cx.update_window(window.into(), |_, w, cx| {
        view.update(cx, |v, cx| v.comments.input.update(cx, |s, cx| s.set_value("書きかけ", w, cx)))
    })
    .unwrap();
    view.update(cx, |v, _| v.selection = Selection::Sheets);
    frame(cx, window);
    view.update(cx, |v, cx| {
        let mut synced = plan.clone();
        synced.remove_event(&event);
        finish_sync(v, &plan, Some(&plan), &synced, &Default::default(), cx);
    });
    frame(cx, window);
    click(cx, window, "open-notes");
    frame(cx, window);
    view.read_with(cx, |v, cx| assert_eq!(v.comments.input.read(cx).value(), "書きかけ"));
}

/// 別のプランを見て戻ってきても、元に戻せる。ほかで直されていたら、古い履歴で上書きしない
#[gpui_kit::test]
fn undo_survives_opening_another_plan(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let reopen = |cx: &mut TestAppContext, id: &str| {
        cx.update_window(window.into(), |_, _, cx| {
            view.update(cx, |v, cx| {
                let plan = v.storage.load_plan(id).unwrap();
                v.open_plan(id.to_string(), plan, cx);
            })
        })
        .unwrap()
    };
    let first = view.read_with(cx, |v, _| v.plan_id.clone());
    let before = view.read_with(cx, |v, _| v.plan.placements.len());
    view.update(cx, |v, cx| {
        v.plan.placements.clear();
        v.changed(cx);
    });
    // サンプルは新しいプランとして開く
    view.update(cx, |v, cx| v.open_sample(cx));
    let sample = view.read_with(cx, |v, _| {
        assert!(v.plan_id != first && !v.history.can_undo());
        v.plan_id.clone()
    });
    reopen(cx, &first);
    view.update(cx, |v, cx| {
        assert!(v.plan.placements.is_empty());
        v.undo(cx);
        assert_eq!(v.plan.placements.len(), before);
    });
    reopen(cx, &sample);
    view.update(cx, |v, _| {
        let mut p = v.storage.load_plan(&first).unwrap();
        p.title = "ほかで直した".into();
        v.storage.save_plan_file(&first, &p).unwrap();
    });
    reopen(cx, &first);
    view.read_with(cx, |v, _| assert!(!v.history.can_redo() && v.plan.title == "ほかで直した"));
}

/// コメント欄の書きかけは、返信や別の書き直しへ移っても消えず、終わると新しい順に戻る
#[gpui_kit::test]
fn comment_drafts_survive_replying_and_editing(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let a = plan.add_comment(raid_room_core::CommentTarget::Plan, "MT", "散開は南");
    let b = plan.add_comment(raid_room_core::CommentTarget::Plan, "ST", "頭割りは北");
    let (window, view) = open(cx, plan);
    click(cx, window, "open-notes");
    frame(cx, window);
    let press = |cx: &mut TestAppContext, kind: &str, id: &str| {
        click(cx, window, ElementId::Name(format!("{kind}-{id}").into()));
        frame(cx, window);
    };
    let set = |cx: &mut TestAppContext, text: &str| type_comment(cx, window, &view, text);
    let submit = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| v.submit_comment(w, cx))).unwrap();
        frame(cx, window);
    };
    let text = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.comments.input.read(cx).value().to_string());
    let body =
        |cx: &mut TestAppContext, id: &str| view.read_with(cx, |v, _| v.plan.comments.iter().find(|c| c.id == id).map(|c| c.body.clone()));

    set(cx, "書きかけ");
    press(cx, "edit", &a);
    assert_eq!(text(cx), "散開は南");
    set(cx, "散開は東");
    press(cx, "edit", &a);
    assert_eq!(text(cx), "散開は東", "同じ鉛筆をもう一度押しても、直しかけのまま");
    press(cx, "edit", &b);
    press(cx, "reply", &b);
    assert_eq!(text(cx), "", "返信は空から始まる");
    set(cx, "了解");
    press(cx, "edit", &a);
    assert_eq!(text(cx), "散開は東", "直しかけの続きから");
    // Enter を2度押しても、送るのは1つだけ
    cx.simulate_keystrokes(window.into(), "enter");
    cx.simulate_keystrokes(window.into(), "enter");
    frame(cx, window);
    assert_eq!(body(cx, &a).as_deref(), Some("散開は東"));
    assert_eq!(text(cx), "了解");
    submit(cx);
    assert_eq!(text(cx), "書きかけ");
    view.read_with(cx, |v, _| assert_eq!(v.plan.comments.last().unwrap().reply_to.as_deref(), Some(b.as_str())));

    // やめても、前の書きかけに戻る
    press(cx, "edit", &a);
    click(cx, window, "comment-mode-cancel");
    assert_eq!(text(cx), "書きかけ");

    // 書き直していたコメントが消えたら、残った文は新しいコメントになり、書きかけも戻る
    press(cx, "edit", &a);
    set(cx, "残った文");
    view.update(cx, |v, cx| v.delete_comment(&a, cx));
    submit(cx);
    view.read_with(cx, |v, _| assert_eq!(v.plan.comments.last().unwrap().body, "残った文"));
    assert_eq!(text(cx), "書きかけ");
    submit(cx);
    assert_eq!(text(cx), "");
}

/// 送ったあと前の書きかけが戻ったところで Backspace を押しても、選んでいるスキルは消えない
#[gpui_kit::test]
fn keys_after_sending_a_comment_leave_the_placement_alone(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let p = plan.placements[0].id.clone();
    let c = plan.add_comment(raid_room_core::CommentTarget::Placement(p.clone()), "MT", "早めに");
    let (window, view) = open(cx, plan);
    view.update(cx, |v, cx| {
        v.selection = Selection::Placement(p.clone());
        cx.notify();
    });
    frame(cx, window);
    cx.update_window(window.into(), |_, w, cx| {
        view.update(cx, |v, cx| v.comments.input.update(cx, |s, cx| s.set_value("書きかけ", w, cx)))
    })
    .unwrap();
    click(cx, window, ElementId::Name(format!("edit-{c}").into()));
    frame(cx, window);
    let at = view.read_with(cx, |v, _| v.plan.placements[0].time);
    for key in ["enter", "backspace", "delete", "down"] {
        cx.simulate_keystrokes(window.into(), key);
        frame(cx, window);
    }
    view.read_with(cx, |v, cx| {
        assert_eq!(v.comments.input.read(cx).value(), "書きかけ");
        assert_eq!(v.plan.placements.iter().find(|x| x.id == p).map(|x| x.time), Some(at));
    });
}

/// 送ったばかりのコメントを書き直している間に「元に戻す」で消えても、前の書きかけは残る（ID が使い回される場合）
#[gpui_kit::test]
fn undoing_the_edited_comment_keeps_the_draft(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "open-notes");
    frame(cx, window);
    let with = |cx: &mut TestAppContext, f: &mut dyn FnMut(&mut PlannerView, &mut gpui::Window, &mut gpui::Context<PlannerView>)| {
        cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| f(v, w, cx))).unwrap();
        frame(cx, window);
    };
    let set = |cx: &mut TestAppContext, text: &str| type_comment(cx, window, &view, text);
    set(cx, "一つ目");
    with(cx, &mut |v, w, cx| v.submit_comment(w, cx));
    let id = view.read_with(cx, |v, _| v.plan.comments[0].id.clone());
    set(cx, "書きかけ");
    click(cx, window, ElementId::Name(format!("edit-{id}").into()));
    set(cx, "残った文");
    with(cx, &mut |v, _, cx| v.undo(cx));
    with(cx, &mut |v, w, cx| v.submit_comment(w, cx));
    view.read_with(cx, |v, cx| {
        assert_eq!(v.plan.comments.iter().map(|c| c.body.as_str()).collect::<Vec<_>>(), ["残った文"]);
        assert_eq!(v.comments.input.read(cx).value(), "書きかけ");
    });
}

/// 書きかけのコメントは、書いていた攻撃のもの。別の攻撃を選ぶと空になり、戻ると続きから書ける
#[gpui_kit::test]
fn a_comment_draft_stays_with_its_target(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let a = plan.add_event("攻撃A", 40.0, raid_room_core::DamageType::Magic);
    let b = plan.add_event("攻撃B", 50.0, raid_room_core::DamageType::Magic);
    let (window, view) = open(cx, plan);
    let select = |cx: &mut TestAppContext, id: &str| {
        view.update(cx, |v, cx| {
            v.selection = Selection::Event(id.to_string());
            cx.notify();
        });
        frame(cx, window);
    };
    let text = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.comments.input.read(cx).value().to_string());
    select(cx, &a);
    cx.update_window(window.into(), |_, w, cx| {
        view.update(cx, |v, cx| v.comments.input.update(cx, |s, cx| s.set_value("書きかけ", w, cx)))
    })
    .unwrap();
    select(cx, &b);
    assert_eq!(text(cx), "");
    cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| v.submit_comment(w, cx))).unwrap();
    view.read_with(cx, |v, _| assert!(v.plan.comments.is_empty()));
    select(cx, &a);
    assert_eq!(text(cx), "書きかけ");
    cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| v.submit_comment(w, cx))).unwrap();
    view.read_with(cx, |v, _| assert_eq!(v.plan.comments[0].target, raid_room_core::CommentTarget::Event(a.clone())));
}

/// 部屋に入っていなければ、部屋の名前はない。答えにだけある名前も、出欠の列になる
#[gpui_kit::test]
fn room_title_and_names_only_in_replies(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    view.update(cx, |v, cx| {
        assert_eq!(v.room_title(), "", "部屋に入っていない");
        let id = v.room.schedule.add("2030-01-08", "21:00", "", "t");
        v.room.schedule.set_reply(&id, "MT", Some(raid_room_core::Attend::Yes));
        v.room.set_members(vec![super::people_tests::person("a", "H1", &[])]);
        assert_eq!(v.schedule_members(), ["H1", "MT"]);
        cx.notify();
    });
}

/// 時刻だけに付いたコメント（シートで足したもの）: 印は必ず出す。本文は攻撃の行と重ならないときだけ（F5）
#[gpui_kit::test]
fn time_comments_show_a_mark(cx: &mut TestAppContext) {
    let mut p = small_plan();
    let free = p.add_comment(raid_room_core::CommentTarget::Time(40.0), "H1", "ここで散開");
    let near = p.add_comment(raid_room_core::CommentTarget::Time(20.5), "", "攻撃と重なる");
    let (window, _view) = open(cx, p);
    frame(cx, window);
    assert!(has(cx, window, format!("time-comment-{free}")));
    assert!(has(cx, window, format!("time-comment-{near}")));
}

/// コメントの欄に打ち込む（`set_value` と違い、人が打ったことになる）
pub(super) fn type_comment(cx: &mut TestAppContext, window: WindowHandle<Root>, view: &Entity<PlannerView>, text: &str) {
    cx.update_window(window.into(), |_, w, cx| {
        view.update(cx, |v, cx| {
            v.comments.input.update(cx, |s, cx| {
                s.set_value("", w, cx);
                s.focus(w, cx);
            })
        })
    })
    .unwrap();
    cx.simulate_input(window.into(), text);
    frame(cx, window);
}

/// 同期の結果（シートで直されたものが入ったもの）を、アプリに渡す
pub(super) fn finish_sync(
    v: &mut PlannerView,
    sent: &Plan,
    base: Option<&Plan>,
    synced: &Plan,
    schedule: &raid_room_core::Schedule,
    cx: &mut gpui_kit::Context<PlannerView>,
) {
    in_room(v);
    let plan = super::sheets::SentPlan { id: v.plan_id.clone(), plan: sent.clone(), had_base: base.is_some() };
    let sent = super::sheets::Sent { sheet: "sheet".into(), schedule: v.room.schedule.clone(), plans: vec![plan], ..Default::default() };
    let done = v.room_synced(synced_room(v, synced, schedule), sent, cx);
    v.tell_sheet_result(done);
}

/// 開いているプランを、部屋「固定A」（シートの ID は sheet）のものにする
pub(super) fn in_room(v: &mut PlannerView) {
    if v.room_id == "sheet" {
        return;
    }
    v.meta.room = Some("sheet".into());
    v.storage.save_meta(&v.plan_id, &v.meta);
    v.storage.save_room("sheet", &raid_room_store::Room { title: "固定A".into(), ..v.room.clone() }).unwrap();
    v.open_room("sheet".into());
    v.ui.entered("sheet");
    v.refresh_plan_list();
}

/// 部屋の同期の結果。開いているプランが `synced` になった
fn synced_room(v: &PlannerView, synced: &Plan, schedule: &raid_room_core::Schedule) -> raid_room_sheets::RoomReport {
    let report = plan_report("pa", synced);
    raid_room_sheets::RoomReport {
        title: "固定A".into(),
        plans: vec![raid_room_sheets::TakenPlan { key: Some(v.plan_id.clone()), report }],
        schedule: Some(schedule.clone()),
        ..Default::default()
    }
}

pub(super) fn plan_report(id: &str, plan: &Plan) -> raid_room_sheets::SyncReport {
    raid_room_sheets::SyncReport {
        plan_id: id.into(),
        plan: plan.clone(),
        sheet_edits: Default::default(),
        notes: Vec::new(),
        schedule: Default::default(),
        sheet_title: String::new(),
        people: Vec::new(),
    }
}

/// 同期を待つあいだにアプリで直したものは消えず、次の同期で書くものとして残る
#[gpui_kit::test]
fn edits_made_while_waiting_for_the_sync_survive(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        let sent = v.plan.clone();
        let mut synced = sent.clone().with_id_salt("s");
        let from_sheet = synced.add_placement("m2", "whm_temperance", 50.0);
        // 待つあいだに、アプリでも置いた
        let mine = v.plan.add_placement("m1", "rampart", 18.0);
        v.changed(cx);
        finish_sync(v, &sent, Some(&sent), &synced, &Default::default(), cx);
        assert!(v.plan.placement(&from_sheet).is_some() && v.plan.placement(&mine).is_some());
        assert!(v.sheet_dirty(), "控えは、シートに書いた内容");
        assert_eq!(v.meta.synced.as_ref().unwrap().plan_json, synced.to_json());
        assert_eq!(v.storage.load_plan(&v.plan_id).unwrap().placements.len(), v.plan.placements.len(), "保存もしてある");
    });
}

/// 同期や「元に戻す」で、選んでいたものがなくなっても落ちず、選択が外れる
#[gpui_kit::test]
fn selections_of_removed_things_are_dropped(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let event = small_plan().events[0].id.clone();
    let slot = Selection::Slot { member_id: "m2".into(), time: 30.0 };
    for (i, selection) in [slot, Selection::Member("m2".into()), Selection::Event(event.clone())].into_iter().enumerate() {
        view.update(cx, |v, cx| {
            let sent = v.plan.clone();
            v.selection = selection;
            let mut synced = sent.clone();
            if i == 2 {
                synced.remove_event(&event);
            } else {
                synced.remove_member("m2");
            }
            finish_sync(v, &sent, Some(&sent), &synced, &Default::default(), cx);
            cx.notify();
        });
        frame(cx, window);
        assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::None);
        view.update(cx, |v, cx| {
            v.plan = small_plan();
            v.changed(cx);
        });
        frame(cx, window);
    }
}

/// 同期のあとに「元に戻す」と、自分の変更だけが戻る。ほかの人がシートで書いたものは残る
#[gpui_kit::test]
fn undo_after_a_sync_keeps_what_others_wrote(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        let base = v.plan.clone();
        let mine = v.plan.add_placement("m1", "rampart", 18.0);
        v.changed(cx);
        let sent = v.plan.clone();
        let mut synced = sent.clone().with_id_salt("s");
        let theirs = synced.add_placement("m2", "whm_temperance", 50.0);
        finish_sync(v, &sent, Some(&base), &synced, &Default::default(), cx);
        v.undo(cx);
        assert!(v.plan.placement(&mine).is_none() && v.plan.placement(&theirs).is_some());
        v.redo(cx);
        assert!(v.plan.placement(&mine).is_some() && v.plan.placement(&theirs).is_some());
        // 初めての同期で置き換わったものは、前の内容にそのまま戻せる
        let other = Plan { title: "シートのプラン".into(), ..small_plan() };
        let sent = v.plan.clone();
        finish_sync(v, &sent, None, &other, &Default::default(), cx);
        assert_eq!(v.plan.title, "シートのプラン");
        v.undo(cx);
        assert_eq!(v.plan.to_json(), sent.to_json());
    });
}

/// 自分も前に直した攻撃を、ほかの人がシートで直していたら、「元に戻す」で前の値に戻さず、下の帯で知らせる。
/// やり直しも同じ。前の値に戻すと、次の同期で、ほかの人の直しが知らせなしに消える
#[gpui_kit::test]
fn undo_does_not_revert_what_others_fixed_after_me(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        let e = v.plan.events[0].id.clone();
        for name in ["自分1", "自分2"] {
            v.plan.event_mut(&e).unwrap().name = name.into();
            v.changed(cx);
        }
        v.undo(cx);
        assert!(v.plan.event(&e).unwrap().name == "自分1" && v.status.is_empty());
        let sent = v.plan.clone();
        let mut synced = sent.clone().with_id_salt("s");
        synced.event_mut(&e).unwrap().name = "メンバー".into();
        finish_sync(v, &sent, Some(&sent), &synced, &Default::default(), cx);
        for step in [PlannerView::redo, PlannerView::undo] {
            v.status = Default::default();
            step(v, cx);
            assert_eq!(v.plan.event(&e).unwrap().name, "メンバー");
            assert_eq!(v.status, super::history::KEPT);
            assert!(!v.sheet_dirty(), "次の同期で、シートの値を書き換えない");
        }
    });
}

/// 同期の最中にほかのウィンドウが保存した: 控えを進めない（進めると、次の同期でシートの分を「消した」と取り違える）。
/// 合わせると、両方の編集が残る
#[gpui_kit::test]
fn a_sync_that_cannot_be_saved_does_not_move_the_base(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    cx.update_window(window.into(), |_, _, cx| {
        view.update(cx, |v, cx| {
            v.persist(cx);
            let sent = v.plan.clone();
            let mut other = sent.clone().with_id_salt("w");
            let in_other_window = other.add_placement("m1", "reprisal", 19.0);
            v.storage.save_plan_file(&v.plan_id, &other).unwrap();
            let mut synced = sent.clone().with_id_salt("s");
            let from_sheet = synced.add_placement("m2", "whm_temperance", 50.0);
            finish_sync(v, &sent, Some(&sent), &synced, &Default::default(), cx);
            assert!(v.disk_changed && v.meta.synced.is_none());
            assert_eq!(v.merge_disk(cx), Ok(Vec::new()));
            assert!(!v.disk_changed);
            assert!(v.plan.placement(&in_other_window).is_some() && v.plan.placement(&from_sheet).is_some());
        })
    })
    .unwrap();
}

/// 練習日のパネルを開いたまま、ほかのウィンドウで直された: 次に保存したら欄も新しくなり、古い文で上書きしない
#[gpui_kit::test]
fn session_inputs_follow_the_other_window(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let day = view.update(cx, |v, cx| {
        add_day(v, cx);
        let day = v.room.schedule.sessions[0].id.clone();
        v.mode = super::Mode::Schedule;
        v.selection = Selection::Session(day.clone());
        cx.notify();
        day
    });
    frame(cx, window);
    view.update(cx, |v, cx| {
        let mut disk = v.storage.load_room(&v.room_id);
        disk.schedule.get_mut(&day).unwrap().memo = "集合は20時".into();
        v.storage.save_room(&v.room_id, &disk).unwrap();
        v.cycle_reply(&day, "MT", cx);
    });
    frame(cx, window);
    view.read_with(cx, |v, cx| assert_eq!(v.days.inputs[3].input.read(cx).value(), "集合は20時"));
}

/// 2つのウィンドウで同じ部屋の日程を直しても、あとから保存したほうが、先の分を消さない
#[gpui_kit::test]
fn schedule_edits_in_two_windows_are_merged(cx: &mut TestAppContext) {
    use raid_room_core::Attend;
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        add_day(v, cx);
        let day = v.room.schedule.sessions[0].id.clone();
        // もう1つのウィンドウ: 出欠と、新しい練習日
        let mut disk = v.storage.load_room(&v.room_id);
        disk.schedule.set_reply(&day, "H1", Some(Attend::No));
        disk.schedule.add("2030-01-01", "21:00", "", "w");
        v.storage.save_room(&v.room_id, &disk).unwrap();
        v.cycle_reply(&day, "MT", cx);
        let saved = v.storage.load_room(&v.room_id).schedule;
        assert_eq!(saved, v.room.schedule);
        assert_eq!(saved.sessions.len(), 2);
        let r = &saved.get(&day).unwrap().replies;
        assert_eq!((r["MT"].status, r["H1"].status), (Attend::Yes, Attend::No));
        // 同期の結果も、待つあいだに直したものに足す
        let sent = v.plan.clone();
        let mut synced = v.room.schedule.clone();
        synced.set_reply(&day, "ST", Some(Attend::Maybe));
        v.room_id = "sheet".into();
        v.save_room();
        let before = v.room.schedule.clone();
        v.cycle_reply(&day, "MT", cx);
        let plan = super::sheets::SentPlan { id: v.plan_id.clone(), plan: sent.clone(), had_base: true };
        let report_sent = super::sheets::Sent { sheet: "sheet".into(), schedule: before, plans: vec![plan], ..Default::default() };
        v.room_synced(synced_room(v, &sent, &synced), report_sent, cx);
        let r = &v.room.schedule.get(&day).unwrap().replies;
        assert_eq!((r["MT"].status, r["ST"].status), (Attend::Maybe, Attend::Maybe));
    });
}

#[gpui_kit::test]
fn shortfall_badge_continues_after_the_attack_just_fixed(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    for (id, t) in [("e3", 100.0), ("e4", 140.0)] {
        plan.events.push(BossEvent { id: id.into(), time: t, ..plan.events[0].clone() });
    }
    let (window, view) = open(cx, plan);
    frame(cx, window);
    // e1 は飛ばして、e3 を足りるようにする
    click(cx, window, "shortfalls");
    click(cx, window, "shortfalls");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Event("e3".into()));
    view.update(cx, |v, cx| {
        v.plan.add_placement("m1", "reprisal", 99.0);
        v.plan.add_placement("m2", "whm_temperance", 99.0);
        v.changed(cx);
    });
    frame(cx, window);
    click(cx, window, "shortfalls");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Event("e4".into()), "飛ばした e1 に戻らず、続きへ");
}

#[gpui_kit::test]
fn choosing_myself_highlights_my_column_and_lists_my_duties(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.members.extend((3..=8).map(|i| Member::with_job(format!("m{i}"), format!("D{i}"), "SAM")));
    let mine = plan.add_placement("m8", "feint", 19.0);
    let (window, view) = open(cx, plan);
    frame(cx, window);
    click(cx, window, "open-mine");
    frame(cx, window);
    click(cx, window, "me-m8");
    frame(cx, window);
    assert_eq!(view.read_with(cx, |v, _| v.my_member().map(|m| m.id.clone())), Some("m8".to_string()));
    assert!(has(cx, window, format!("duty-{mine}")), "担当が並ぶ");
    assert!(!has(cx, window, "duty-p1"), "ほかの人の担当は出ない");
    assert!(view.read_with(cx, |v, _| v.board.h_off > 0.0), "右の端にある自分の列まで動く");
    click(cx, window, format!("duty-{mine}"));
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Mine, "押しても一覧は残る");
    // ジョブを変えても自分のまま。選んだことは設定に残る
    view.update(cx, |v, cx| {
        v.set_member_job("m8", "NIN", cx);
        assert_eq!(v.my_member().map(|m| m.id.as_str()), Some("m8"));
        assert_eq!(v.storage.load_ui_settings().my_seat.values().next().map(String::as_str), Some("m8"));
        v.room.set_members(vec![super::people_tests::person("a", "MT", &[])]);
    });
    // 日程の画面では、だれが自分かを選ぶ
    click(cx, window, "mode-schedule");
    click(cx, window, "open-mine");
    frame(cx, window);
    click(cx, window, "me-person-0");
    assert_eq!(view.read_with(cx, |v, _| v.my_name().map(str::to_string)), Some("MT".to_string()));
}

/// 1回分のログ。`names`: ログの攻撃の名前（20秒と60秒）
fn log_pull(names: [&str; 2]) -> raid_room_core::Pull {
    let mut log = small_plan();
    log.placements.clear();
    for (e, n) in log.events.iter_mut().zip(names) {
        e.name = n.into();
    }
    raid_room_core::Pull { plan: log, ..Default::default() }
}

/// レポート「abc」の戦闘 `ids`（新しい順）のうち、いちばん新しいものを読んだ
fn show_log(cx: &mut TestAppContext, view: &Entity<PlannerView>, against_plan: bool, ids: &[u64], pull: Option<raid_room_core::Pull>) {
    let fights = ids.iter().map(|id| fight(*id, *id as usize)).collect();
    let listed = raid_room_fflogs::Listed { fights, picked: ids.first().copied(), log: pull };
    let report = raid_room_fflogs::ReportRef { host: "ja.fflogs.com".into(), code: "abc".into(), fight: None };
    view.update(cx, |v, cx| v.live_fetched(against_plan, report, Ok(listed), cx));
}

/// 「振り返り」は、読むだけの軽減表。予定とのずれを重ね、攻撃のパネルから軽減表へ移って直せる
#[gpui_kit::test]
fn a_review_is_a_read_only_plan_with_the_slips(cx: &mut TestAppContext) {
    use raid_room_core::DeviationKind;
    let (window, view) = open(cx, small_plan());
    let before = view.read_with(cx, |v, _| v.plan.to_json());
    // 取っているあいだに軽減表へ移っても、画面は変えない
    show_log(cx, &view, true, &[7], Some(log_pull(["全体攻撃", "強攻撃"])));
    assert!(view.read_with(cx, |v, _| v.mode == super::Mode::Plan));
    click(cx, window, "tab-review");
    frame(cx, window);
    assert!(has(cx, window, "live-summary") && has(cx, window, "mhead-m1"));
    assert!(!has(cx, window, "event-lane"), "攻撃は足せない");
    // 予定していたランパートを使っていない。軽減が足りない攻撃は、軽減表と同じボタンで回れる
    view.read_with(cx, |v, _| {
        assert!(v.review.view.compared);
        assert_eq!(v.review.view.slips.iter().map(|s| s.kind.clone()).collect::<Vec<_>>(), vec![DeviationKind::Missing]);
        assert_eq!(v.review.board.shortfalls, vec!["e1".to_string(), "e2".to_string()]);
    });
    click(cx, window, "shortfalls");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::LogEvent("e1".into()));
    click(cx, window, "shortfalls");
    frame(cx, window);
    assert!(has(cx, window, "log-slips"));
    // 選んだまま編集のキーを押しても、軽減表は変わらない（攻撃の ID は軽減表と同じ）
    for key in ["down", "delete", "ctrl-z"] {
        cx.simulate_keystrokes(window.into(), key);
    }
    assert_eq!(view.read_with(cx, |v, _| v.plan.to_json()), before);
    // 軽減表のその攻撃へ
    click(cx, window, "log-open-plan");
    assert!(view.read_with(cx, |v, _| v.mode == super::Mode::Plan && v.selection == Selection::Event("e2".into())));
    // 違うボスのログなら、比べずに使ったものだけを出す
    show_log(cx, &view, true, &[8, 7], Some(log_pull(["別の攻撃", "ほかの攻撃"])));
    click(cx, window, "tab-review");
    frame(cx, window);
    assert!(view.read_with(cx, |v, _| !v.review.view.compared && v.review.view.slips.is_empty()));
    assert!(has(cx, window, "live-other-boss"), "予定どおりだったと取り違えないように、比べていないと伝える");
}

/// 最新でない回も選べる。一度読んだ回は問い合わせずに出し、最新の回を取ると最新に戻る
#[gpui_kit::test]
fn older_pulls_can_be_picked(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "tab-review");
    show_log(cx, &view, true, &[7], Some(log_pull(["全体攻撃", "強攻撃"])));
    show_log(cx, &view, true, &[8, 7], Some(log_pull(["別の攻撃", "ほかの攻撃"])));
    let first = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.review.view.plan.events[0].name.clone());
    assert_eq!(first(cx), "別の攻撃");
    click(cx, window, "live-older");
    assert_eq!(first(cx), "全体攻撃");
    assert!(view.read_with(cx, |v, _| !v.ff_setup_open), "もう読んだ回なので、FF Logs にはつながない");
    // 一覧からも選べる
    click(cx, window, "live-fights-btn");
    click(cx, window, "live-fight-8");
    assert_eq!(first(cx), "別の攻撃");
    click(cx, window, "live-older");
    // 最新が読んだ回のままなら、中身は取らずに出す
    show_log(cx, &view, true, &[8, 7], None);
    assert_eq!(first(cx), "別の攻撃");
    // 選んでいた攻撃は、別の回では別のもの
    view.update(cx, |v, _| v.selection = Selection::LogEvent("e1".into()));
    click(cx, window, "live-older");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::None);
    // 同じ攻撃のある回を選ぶと、その攻撃を出したまま見比べられる。最新の回を取ったときは、選び直す
    let mut log = log_pull(["全体攻撃", "強攻撃"]);
    log.plan.events[0].id = "x1".into();
    show_log(cx, &view, true, &[9, 8, 7], Some(log.clone()));
    view.update(cx, |v, _| v.selection = Selection::LogEvent("x1".into()));
    click(cx, window, "live-older");
    click(cx, window, "live-newer");
    view.update(cx, |v, _| v.selection = Selection::LogEvent("x1".into()));
    click(cx, window, "live-fights-btn");
    click(cx, window, "live-fight-7");
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::LogEvent("e1".into()));
    show_log(cx, &view, true, &[9, 8, 7], None);
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::None);
}

/// URL が指す戦闘を出せないときは、最新の回を出して、そう伝える
#[gpui_kit::test]
fn a_missing_fight_in_the_url_is_told(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "mode-log");
    let listed = |log| raid_room_fflogs::Listed { fights: vec![fight(7, 1)], picked: Some(7), log };
    let report = |fight| raid_room_fflogs::ReportRef { host: "ja.fflogs.com".into(), code: "abc".into(), fight };
    let pull = log_pull(["全体攻撃", "強攻撃"]);
    view.update(cx, |v, cx| v.live_fetched(false, report(Some(999)), Ok(listed(Some(pull))), cx));
    frame(cx, window);
    assert!(has(cx, window, "live-msg") && has(cx, window, "live-summary"));
    view.update(cx, |v, cx| v.live_fetched(false, report(Some(7)), Ok(listed(None)), cx));
    frame(cx, window);
    assert!(!has(cx, window, "live-msg"));
}

/// 長い回でも、出した最初の1枚から終わりのあたりが描かれる
#[gpui_kit::test]
fn the_end_of_a_long_pull_is_drawn_at_once(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    click(cx, window, "tab-review");
    frame(cx, window);
    // 画面に収まる短い回は、始めから見える
    show_log(cx, &view, true, &[6], Some(log_pull(["全体攻撃", "強攻撃"])));
    assert_eq!(view.read_with(cx, |v, _| v.review.board.scroll.offset().y), px(0.0));
    let mut log = log_pull(["全体攻撃", "強攻撃"]);
    log.plan.events[1].time = 900.0;
    show_log(cx, &view, true, &[7, 6], Some(log));
    let (lo, hi) = cx.update_window(window.into(), |_, window, cx| view.read(cx).table().visible_range(window)).unwrap();
    assert!(lo < 900.0 && 900.0 < hi, "{lo}〜{hi}");
}

/// 部屋や軽減表と関係なく、ログに入っていた軽減を見られる。軽減表と同じボスでも比べない。振り返りのログとは混ざらない
#[gpui_kit::test]
fn a_log_can_be_read_without_a_plan(cx: &mut TestAppContext) {
    use super::Mode;
    let (window, view) = open(cx, small_plan());
    click(cx, window, "mode-log");
    show_log(cx, &view, false, &[7], Some(log_pull(["全体攻撃", "強攻撃"])));
    frame(cx, window);
    assert!(has(cx, window, "live-summary") && has(cx, window, "mhead-m1") && !has(cx, window, "live-other-boss"));
    view.read_with(cx, |v, _| assert!(!v.log.view.compared && v.log.view.plan.members.len() == 2 && v.review.view.plan.members.is_empty()));
    // 攻撃を選んでも、関係のない軽減表への入口は出ない
    click(cx, window, "shortfalls");
    frame(cx, window);
    assert!(view.read_with(cx, |v, _| v.mode == Mode::Log && v.selection == Selection::LogEvent("e1".into())));
    assert!(has(cx, window, "side") && !has(cx, window, "log-open-plan"));
    // FF Logs の接続が済んだら、軽減表に取り込むパネルを残さない
    view.update(cx, |v, _| {
        v.ff_setup_open = true;
        v.selection = Selection::Import;
    });
    view.update(cx, |v, cx| v.fflogs_connected(cx));
    assert!(view.read_with(cx, |v, _| !v.ff_setup_open && v.selection == Selection::None && v.import_msg.is_none()));
    // 軽減表の振り返りは、まだ何も取っていない
    click(cx, window, "plan-test");
    click(cx, window, "tab-review");
    frame(cx, window);
    assert!(!has(cx, window, "live-summary"));
}

#[gpui_kit::test]
fn fetching_the_latest_pull_asks_to_connect_first(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    // 接続していなければ、FF Logs の接続の案内を出す
    click(cx, window, "tab-review");
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| {
            v.review.url.update(cx, |s, cx| s.set_value("https://ja.fflogs.com/reports/abc", window, cx));
            v.fetch_live(true, cx);
        });
    })
    .unwrap();
    assert!(view.read_with(cx, |v, _| v.ff_setup_open && v.selection == Selection::Import));
}

/// FF Logs にログインする案内: ID の欄の Enter でも始まる。ID がなければ、ブラウザを開かずに知らせる
#[gpui_kit::test]
fn enter_in_the_client_id_starts_the_login(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.ff_setup_open = true;
        v.selection = Selection::Import;
        cx.notify();
    });
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.ff_id_input.update(cx, |s, cx| s.focus(window, cx)));
    })
    .unwrap();
    cx.simulate_keystrokes(window.into(), "enter");
    assert!(view.read_with(cx, |v, _| v.ff_wait.is_none() && v.ff_msg.as_deref().is_some_and(|m| m.contains("Client ID"))));
    // Redirect URLs の値を貼ってしまったときも、ブラウザを開く前に知らせる
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.ff_id_input.update(cx, |s, cx| s.set_value("http://127.0.0.1:53135/", window, cx)));
    })
    .unwrap();
    frame(cx, window);
    click(cx, window, "ff-login");
    assert!(view.read_with(cx, |v, _| v.ff_wait.is_none() && v.ff_msg.as_deref().is_some_and(|m| m.contains("ではない"))));
}

/// T強を受ける人を選ぶと、その人の軽減で「不足」を数え、使える軽減もその人のものになる
#[gpui_kit::test]
fn choosing_who_takes_a_buster_changes_the_shortfall(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.members.push(Member::with_job("m3", "ST", "WAR"));
    let (window, view) = open(cx, plan);
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e2".into());
        cx.notify();
    });
    frame(cx, window);
    let short = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.board.shortfalls.contains(&"e2".to_string()));
    assert!(!short(cx), "決めていなければ、ランパートを入れた MT が受ける前提");
    click(cx, window, "taker-m3");
    frame(cx, window);
    assert!(short(cx), "ST は 0%");
    assert!(has(cx, window, ElementId::Name("cand-m3-rampart".into())));
    click(cx, window, ElementId::Name("cand-m3-rampart".into()));
    assert!(!short(cx));
    click(cx, window, "undo");
    click(cx, window, "undo");
    assert!(view.read_with(cx, |v, _| v.plan.event("e2").unwrap().takers.is_empty()));
    // 受ける人の枠を消したら、受ける人が分からなくなったことを知らせる
    click(cx, window, "taker-m3");
    view.update(cx, |v, cx| v.remove_member("m3", cx));
    assert!(view.read_with(cx, |v, _| v.status.contains("T強 1 件の受ける人が変わりました")));
}

/// 「この攻撃に使える軽減」を素早く2回押しても、置くのは押した1つだけ（置くと一覧が詰まり、別の人のスキルが同じ場所に来る）
#[gpui_kit::test]
fn double_clicking_a_usable_skill_places_only_that_one(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    // 押したスキルが一覧から消えると、同じ場所に次のスキルが来る
    let (first, before) = view.read_with(cx, |v, _| {
        let c = raid_room_core::candidates(&v.plan, &v.book, v.plan.event("e2").unwrap());
        (c[0].clone(), v.plan.placements.len())
    });
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e2".into());
        cx.notify();
    });
    frame(cx, window);
    let id = ElementId::Name(format!("cand-{}-{}", first.member_id, first.skill_id).into());
    cx.update_window(window.into(), |_, window, cx| window.double_click(id, cx)).unwrap();
    let placed = view.read_with(cx, |v, _| v.plan.placements[before..].iter().map(|p| p.skill_id.clone()).collect::<Vec<_>>());
    assert_eq!(placed, vec![first.skill_id]);
}

fn type_time(cx: &mut TestAppContext, window: WindowHandle<Root>, view: &Entity<PlannerView>, text: &str) {
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.time_input.input().clone().update(cx, |s, cx| s.set_value(text.to_string(), window, cx)));
    })
    .unwrap();
}

fn shown_time(cx: &mut TestAppContext, view: &Entity<PlannerView>) -> String {
    view.read_with(cx, |v, cx| v.time_input.input().read(cx).value().to_string())
}

/// 攻撃の時刻を打ち込める。矢印と同じように、結び付けたスキルも一緒に動く
#[gpui_kit::test]
fn typing_a_time_moves_the_attack_and_its_skills(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let with_it = plan.add_placement("m1", "reprisal", 19.0);
    let (window, view) = open(cx, plan);
    let times = |cx: &mut TestAppContext, view: &Entity<PlannerView>| {
        view.read_with(cx, |v, _| (v.plan.event("e1").unwrap().time, v.plan.placement(&with_it).unwrap().time))
    };
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    type_time(cx, window, &view, "0:23.4");
    view.update(cx, |v, cx| v.commit_time(cx));
    assert_eq!(times(cx, &view), (23.4, 22.4));
    // 読めないもの・遠すぎる時刻では動かさず、元の時刻に戻して知らせる
    for text in ["あとで", "99:00:00", "9999:00", "inf"] {
        type_time(cx, window, &view, text);
        view.update(cx, |v, cx| v.commit_time(cx));
        frame(cx, window);
        assert_eq!(times(cx, &view), (23.4, 22.4), "{text}");
        assert_eq!(shown_time(cx, &view), "0:23.4");
        assert!(view.read_with(cx, |v, _| v.time_input.refusal(&v.selection).is_some_and(|t| t.contains(text))));
    }
    // 読めないまま矢印を押したら、動かさずに知らせる
    type_time(cx, window, &view, "あとで");
    click(cx, window, "mv+1");
    assert_eq!(times(cx, &view), (23.4, 22.4));
    assert!(view.read_with(cx, |v, _| v.time_input.refusal(&v.selection).is_some()));
    // 空にしただけなら、元の時刻に戻る（知らせも消える）
    type_time(cx, window, &view, "");
    view.update(cx, |v, cx| v.commit_time(cx));
    frame(cx, window);
    assert_eq!(shown_time(cx, &view), "0:23.4");
    assert!(view.read_with(cx, |v, _| v.time_input.refusal(&v.selection).is_none()));
    // 打ちかけで矢印を押したら、打った時刻から動かす
    type_time(cx, window, &view, "0:30");
    click(cx, window, "mv+1");
    assert_eq!(times(cx, &view), (31.0, 30.0));
    frame(cx, window);
    assert_eq!(shown_time(cx, &view), "0:31");
    // 打ちかけで別の攻撃を選んでも、打った時刻は前の攻撃のもの
    type_time(cx, window, &view, "0:40");
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e2".into());
        cx.notify();
    });
    frame(cx, window);
    assert_eq!(times(cx, &view), (40.0, 39.0));
    assert_eq!(shown_time(cx, &view), "1:00");
    assert_eq!(view.read_with(cx, |v, _| v.plan.event("e2").unwrap().time), 60.0);
    click(cx, window, "undo");
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    assert_eq!(times(cx, &view), (31.0, 30.0));
    assert_eq!(shown_time(cx, &view), "0:31");
    // スキルの時刻も同じ欄
    view.update(cx, |v, cx| {
        v.selection = Selection::Placement(with_it.clone());
        cx.notify();
    });
    type_time(cx, window, &view, "-0:05");
    view.update(cx, |v, cx| v.commit_time(cx));
    assert_eq!(times(cx, &view), (31.0, -5.0));
}

/// 名前を書いて Enter を押さずに、何もないところを押しても、書いた名前になる
#[gpui_kit::test]
fn clicking_an_empty_place_commits_what_was_typed(cx: &mut TestAppContext) {
    use gpui_kit::{Focusable, point};
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        let input = view.read(cx).event_name.input.clone();
        input.focus_handle(cx).focus(window, cx);
        window.render_frame(cx);
        window.input("改", cx);
        assert_eq!(view.read(cx).plan.event("e1").unwrap().name, "全体攻撃", "打っているあいだは決めない");
        // 右のパネルの下の、何もないところ
        let side = window.find("side").bounds().size;
        window.click_at("side", point(side.width / 2.0, side.height - px(20.0)), cx);
        window.render_frame(cx);
        assert!(!input.focus_handle(cx).is_focused(window));
    })
    .unwrap();
    let name = view.read_with(cx, |v, _| v.plan.event("e1").unwrap().name.clone());
    assert!(name.contains("改") && name.contains("全体攻撃"), "{name}");
}

/// 書きかけのまま閉じても、書いたものが保存される
#[gpui_kit::test]
fn closing_the_window_saves_what_was_typed(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    type_time(cx, window, &view, "0:22");
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.event_name.input.update(cx, |s, cx| s.set_value("新しい名前", window, cx)));
    })
    .unwrap();
    assert!(gpui_kit::VisualTestContext::from_window(window.into(), cx).simulate_close());
    view.read_with(cx, |v, _| {
        let saved = v.storage.load_plan(&v.plan_id).unwrap();
        let e = saved.event("e1").unwrap();
        assert_eq!((e.name.as_str(), e.time), ("新しい名前", 22.0));
    });
}

/// 名前を書きかけたままプランを複製しても、コピーにも元のプランにも書いた名前が付く
#[gpui_kit::test]
fn duplicating_a_plan_takes_what_was_typed(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let original = view.read_with(cx, |v, _| v.plan_id.clone());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.event_name.input.update(cx, |s, cx| s.set_value("新しい名前", window, cx)));
        view.update(cx, |v, cx| v.duplicate_plan(&v.plan_id.clone(), cx));
    })
    .unwrap();
    view.read_with(cx, |v, _| {
        assert_ne!(v.plan_id, original);
        assert_eq!(v.plan.event("e1").unwrap().name, "新しい名前");
        assert_eq!(v.storage.load_plan(&original).unwrap().event("e1").unwrap().name, "新しい名前");
    });
}

/// 取り込みを待つ間に書いたものは、取り込む前のプランのもの。同じ ID の別の攻撃には書かない
#[gpui_kit::test]
fn importing_does_not_write_typed_text_into_the_new_plan(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    type_time(cx, window, &view, "0:44");
    let mut imported = small_plan();
    imported.events[0].name = "別の攻撃".into();
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| v.event_name.input.update(cx, |s, cx| s.set_value("書きかけ", window, cx)));
        view.update(cx, |v, cx| v.apply_import(imported, super::ImportMode::Replace, cx));
    })
    .unwrap();
    frame(cx, window);
    let first = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let e = &v.plan.events[0];
            (e.name.clone(), e.time)
        })
    };
    assert_eq!(first(cx), ("別の攻撃".into(), 20.0));
    // 元に戻すと、書いたものは前のプランに入っている
    view.update(cx, |v, cx| v.undo(cx));
    let e1 = view.read_with(cx, |v, _| v.plan.event("e1").map(|e| (e.name.clone(), e.time)));
    assert_eq!(e1, Some(("書きかけ".into(), 44.0)));
}

/// 同期などでプランが入れ替わっても、同じ攻撃に打ちかけた時刻は残る
#[gpui_kit::test]
fn a_typed_time_survives_the_plan_being_replaced(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    type_time(cx, window, &view, "0:44");
    view.update(cx, |v, cx| {
        v.plan.event_mut("e2").unwrap().name = "シートで直した名前".into();
        v.names_stale();
        v.changed(cx);
    });
    frame(cx, window);
    assert_eq!(view.read_with(cx, |v, _| v.plan.event("e1").unwrap().time), 44.0);
    assert_eq!(shown_time(cx, &view), "0:44");
}

/// `view` が今のプランを開いているあいだに、ほかのウィンドウが `edit` をして保存した
fn edit_in_another_window(cx: &mut TestAppContext, view: &Entity<PlannerView>, edit: impl FnOnce(&mut Plan)) {
    view.update(cx, |v, cx| {
        if v.disk_text.is_none() {
            v.persist(cx);
        }
        let mut other = v.storage.load_plan(&v.plan_id).unwrap();
        edit(&mut other);
        v.storage.save_plan_file(&v.plan_id, &other).unwrap();
    });
}

/// 保存していない編集があるまま閉じても、両方の編集を合わせて保存する
#[gpui_kit::test]
fn closing_saves_the_edits_of_both_windows(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    type_time(cx, window, &view, "0:22");
    edit_in_another_window(cx, &view, |p| p.title = "ほかのウィンドウで直した".into());
    assert!(gpui_kit::VisualTestContext::from_window(window.into(), cx).simulate_close());
    view.read_with(cx, |v, _| {
        let saved = v.storage.load_plan(&v.plan_id).unwrap();
        assert_eq!((saved.title.as_str(), saved.event("e1").unwrap().time), ("ほかのウィンドウで直した", 22.0));
    });
}

/// 同じところを直していて片方しか残せなかった・合わせられなかったときは、1度は閉じずに知らせる
#[gpui_kit::test]
fn closing_shows_what_could_not_be_kept(cx: &mut TestAppContext) {
    use raid_room_store::Store;
    let store = std::sync::Arc::new(raid_room_store::MemoryStore::default());
    let (window, view) = open_with(cx, Startup { storage: raid_room_store::Storage::new(store.clone()), ..Startup::offline(small_plan()) });
    let mine = |cx: &mut TestAppContext, title: &str| {
        view.update(cx, |v, cx| {
            v.plan.title = title.into();
            v.changed(cx);
            assert!(v.disk_changed);
        })
    };
    let close = |cx: &mut TestAppContext| gpui_kit::VisualTestContext::from_window(window.into(), cx).simulate_close();
    edit_in_another_window(cx, &view, |p| p.title = "ほか".into());
    mine(cx, "ここ");
    assert!(!close(cx));
    view.read_with(cx, |v, _| {
        assert!(v.status.contains("ほか") && v.status.contains("もう一度閉じて") && v.plan.title == "ここ", "{}", v.status)
    });
    assert!(close(cx));
    // ファイルが読めない: 編集は手元に残したまま知らせる
    store.write(raid_room_store::Area::Data, "plans/test.json", b"{").unwrap();
    mine(cx, "読めない");
    assert!(!close(cx));
    view.read_with(cx, |v, _| assert!(v.disk_changed && v.plan.title == "読めない"));
    // 知らせたあとも編集を続けたら、もう一度知らせる
    mine(cx, "続き");
    assert!(!close(cx));
    assert!(close(cx));
    // ほかのプランへ移るなら、別のプランとして残す
    cx.update_window(window.into(), |_, _, cx| {
        view.update(cx, |v, cx| {
            v.new_plan(8, cx);
            assert!(v.plan.title == "新しい軽減表" && v.status.contains("続き（保存できなかった編集）"), "{}", v.status);
            assert!(v.storage.list_plans().iter().any(|p| p.title == "続き（保存できなかった編集）"));
        })
    })
    .unwrap();
}

/// 書き込めないとき: 移らず、閉じる前に知らせ、書けるようになったら保存する
#[gpui_kit::test]
fn edits_that_cannot_be_written_are_not_dropped(cx: &mut TestAppContext) {
    use raid_room_store::{Area, Store};
    #[derive(Default)]
    struct Full {
        inner: raid_room_store::MemoryStore,
        full: std::sync::atomic::AtomicBool,
    }
    impl Store for Full {
        fn read(&self, area: Area, key: &str) -> Option<Vec<u8>> {
            self.inner.read(area, key)
        }
        fn write(&self, area: Area, key: &str, data: &[u8]) -> Result<(), String> {
            if self.full.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("空きがありません".into());
            }
            self.inner.write(area, key, data)
        }
        fn delete(&self, area: Area, key: &str) {
            self.inner.delete(area, key)
        }
        fn list(&self, area: Area, dir: &str) -> Vec<raid_room_store::Entry> {
            self.inner.list(area, dir)
        }
    }
    let store = std::sync::Arc::new(Full::default());
    let (window, view) = open_with(cx, Startup { storage: raid_room_store::Storage::new(store.clone()), ..Startup::offline(small_plan()) });
    edit_in_another_window(cx, &view, |p| p.event_mut("e2").unwrap().name = "ほかで直した".into());
    let full = |on| store.full.store(on, std::sync::atomic::Ordering::Relaxed);
    full(true);
    let close = |cx: &mut TestAppContext| gpui_kit::VisualTestContext::from_window(window.into(), cx).simulate_close();
    let id = view.read_with(cx, |v, _| v.plan_id.clone());
    cx.update_window(window.into(), |_, _, cx| {
        view.update(cx, |v, cx| {
            v.plan.title = "ここ".into();
            v.changed(cx);
            assert!(v.merge_disk(cx).is_err());
            v.new_plan(8, cx);
            assert!(v.plan_id == id && v.plan.title == "ここ" && v.status.contains("移りませんでした"), "{}", v.status);
        })
    })
    .unwrap();
    assert!(!close(cx));
    full(false);
    assert!(close(cx));
    view.read_with(cx, |v, _| {
        let saved = v.storage.load_plan(&id).unwrap();
        assert_eq!((saved.title.as_str(), saved.event("e2").unwrap().name.as_str()), ("ここ", "ほかで直した"));
    });
}

/// 保存していない編集があるままほかのプランへ移っても、合わせて保存する。片方しか残せなかったら知らせる。消したプランは戻さない
#[gpui_kit::test]
fn leaving_a_plan_saves_the_edits_of_both_windows(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    let first = view.read_with(cx, |v, _| v.plan_id.clone());
    edit_in_another_window(cx, &view, |p| {
        p.title = "ほか".into();
        p.event_mut("e2").unwrap().name = "ほかで直した".into();
    });
    let run = |cx: &mut TestAppContext, f: &dyn Fn(&mut PlannerView, &mut gpui_kit::Window, &mut gpui_kit::Context<PlannerView>)| {
        cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| f(v, w, cx))).unwrap();
    };
    run(cx, &|v, _, cx| {
        v.plan.title = "ここ".into();
        v.changed(cx);
        v.new_plan(8, cx);
        assert!(v.plan_id != first && v.status.contains("ほか"), "{}", v.status);
        let saved = v.storage.load_plan(&first).unwrap();
        assert_eq!((saved.title.as_str(), saved.event("e2").unwrap().name.as_str()), ("ここ", "ほかで直した"));
    });
    edit_in_another_window(cx, &view, |p| p.title = "ほか".into());
    run(cx, &|v, _, cx| {
        let gone = v.plan_id.clone();
        v.plan.title = "ここ".into();
        v.changed(cx);
        v.delete_plan(&v.plan_id.clone(), cx);
        assert!(v.plan_id == first && v.storage.load_plan(&gone).is_err());
    });
}

/// 書き込めなくできる保存先
#[derive(Default)]
struct FailingStore {
    inner: raid_room_store::MemoryStore,
    broken: std::sync::atomic::AtomicBool,
}

impl raid_room_store::Store for FailingStore {
    fn read(&self, area: raid_room_store::Area, key: &str) -> Option<Vec<u8>> {
        self.inner.read(area, key)
    }
    fn write(&self, area: raid_room_store::Area, key: &str, data: &[u8]) -> Result<(), String> {
        if self.broken.load(std::sync::atomic::Ordering::Relaxed) {
            Err("空きがありません".into())
        } else {
            self.inner.write(area, key, data)
        }
    }
    fn delete(&self, area: raid_room_store::Area, key: &str) {
        self.inner.delete(area, key)
    }
    fn list(&self, area: raid_room_store::Area, dir: &str) -> Vec<raid_room_store::Entry> {
        self.inner.list(area, dir)
    }
}

/// 保存できなければ、日程でも、元に戻すでも知らせる。閉じる前にも1度止め、書けるようになれば保存する
#[gpui_kit::test]
fn a_failed_save_is_told(cx: &mut TestAppContext) {
    let store = std::sync::Arc::new(FailingStore::default());
    let mut start = Startup::offline(small_plan());
    start.storage = raid_room_store::Storage::new(store.clone());
    start.storage.save_plan_file("test", &small_plan()).unwrap();
    let (_window, view) = open_with(cx, start);
    let broken = |on: bool| store.broken.store(on, std::sync::atomic::Ordering::Relaxed);
    view.update(cx, |v, cx| {
        add_day(v, cx);
        broken(true);
        let id = v.room.schedule.sessions[0].id.clone();
        v.cycle_reply(&id, "MT", cx);
        assert!(v.status.contains("保存できませんでした"), "{}", v.status);
        v.undo_schedule(cx);
        assert!(v.status.contains("保存できませんでした"), "{}", v.status);
        v.redo_schedule(cx);
        assert!(!v.ready_to_close(cx) && v.status.contains("もう一度閉じて"), "{}", v.status);
        assert!(v.ready_to_close(cx));
        broken(false);
        assert!(v.ready_to_close(cx));
        assert_eq!(v.storage.load_room(&v.room_id).schedule, v.room.schedule);
        assert!(v.room.schedule.sessions[0].replies.contains_key("MT"), "前の中身に戻らない");
        // 軽減表の元に戻す
        v.plan.title = "直した".into();
        v.changed(cx);
        broken(true);
        v.undo(cx);
        assert!(v.status.contains("保存に失敗"), "{}", v.status);
        // 日程と軽減表が両方だめなら、両方を1度に知らせる
        v.cycle_reply(&v.room.schedule.sessions[0].id.clone(), "MT", cx);
        assert!(!v.ready_to_close(cx));
        assert!(v.status.contains("軽減表をまだ保存できていません") && v.status.contains("日程とメンバーを"), "{}", v.status);
        assert!(v.ready_to_close(cx));
        broken(false);
        assert!(v.ready_to_close(cx) && !v.unsaved && !v.room_unsaved);
    });
}

/// 書きかけのファイルに読めないものがあっても、ほかの書きかけは戻り、読めないものもそのまま残る。
/// 書きかけを保存できないときは、1度は閉じずに知らせる
#[gpui_kit::test]
fn unreadable_drafts_are_kept(cx: &mut TestAppContext) {
    use raid_room_store::{Area, Store as _};
    let store = std::sync::Arc::new(FailingStore::default());
    let mut start = Startup::offline(small_plan());
    start.storage = raid_room_store::Storage::new(store.clone());
    let again = || Startup { storage: raid_room_store::Storage::new(store.clone()), ..Startup::offline(small_plan()) };
    start.storage.save_plan_file("test", &small_plan()).unwrap();
    let known = serde_json::json!({"plan": "test", "target": {"type": "event", "id": "e1"}, "mode": "new", "body": "散開は"});
    let newer = serde_json::json!({"plan": "test", "target": {"type": "phase", "id": "p1"}, "mode": "new", "body": "先の版"});
    start.storage.save_comment_drafts(&[newer.clone(), known.clone()]).unwrap();
    let (window, view) = open_with(cx, start);
    view.update(cx, |v, _| v.selection = Selection::Event("e1".into()));
    frame(cx, window);
    let value = |v: &PlannerView, cx: &gpui::App| v.comments.input.read(cx).value().to_string();
    assert_eq!(view.read_with(cx, |v, cx| value(v, cx)), "散開は");
    cx.update_window(window.into(), |_, w, cx| {
        view.update(cx, |v, cx| v.comments.input.update(cx, |s, cx| s.set_value("散開は北", w, cx)));
    })
    .unwrap();
    view.update(cx, |v, cx| {
        store.broken.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(!v.ready_to_close(cx) && v.status.contains("書きかけのコメントを保存できませんでした"), "{}", v.status);
        store.broken.store(false, std::sync::atomic::Ordering::Relaxed);
        assert!(v.ready_to_close(cx));
        let mut now = known.clone();
        now["body"] = "散開は北".into();
        assert_eq!(v.storage.comment_drafts(), [newer.clone(), now]);
    });
    // ファイルごと読めないときは、写しを残す
    store.write(Area::Data, "drafts.json", "[{".as_bytes()).unwrap();
    let (_window, view) = open_with(cx, again());
    assert!(view.update(cx, |v, cx| v.ready_to_close(cx)));
    assert_eq!(store.read(Area::Data, "drafts.json.unreadable").as_deref(), Some("[{".as_bytes()));
}

/// 攻撃を消すと、付いていたコメントの数を知らせる。付いていなければ何も出さない
#[gpui_kit::test]
fn comments_removed_with_an_attack_are_told(cx: &mut TestAppContext) {
    use raid_room_core::CommentTarget;
    let mut plan = small_plan();
    plan.add_comment(CommentTarget::Event("e1".into()), "ST", "ここは無敵");
    let (_window, view) = open(cx, plan);
    view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        v.delete_selected(cx);
        assert!(v.status.contains("コメント 1 件"), "{}", v.status);
        v.undo(cx);
        assert!(v.plan.comments.len() == 1 && v.status.is_empty());
        v.selection = Selection::Event("e2".into());
        v.delete_selected(cx);
        assert!(v.status.is_empty());
    });
}

/// 書きかけのコメントは、閉じて開き直しても、同じところに続きが出る。2つのウィンドウの分も残る
#[gpui_kit::test]
fn an_unfinished_comment_survives_a_restart(cx: &mut TestAppContext) {
    let start = Startup::offline(small_plan());
    let storage = start.storage.clone();
    let again = || Startup { storage: storage.clone(), ..Startup::offline(small_plan()) };
    let write = |cx: &mut TestAppContext, (window, view): &(WindowHandle<Root>, Entity<PlannerView>), id: &str, text: &'static str| {
        view.update(cx, |v, cx| {
            v.selection = Selection::Event(id.into());
            cx.notify();
        });
        frame(cx, *window);
        cx.update_window((*window).into(), |_, w, cx| {
            view.update(cx, |v, cx| v.comments.input.update(cx, |s, cx| s.set_value(text, w, cx)));
        })
        .unwrap();
    };
    let shown = |cx: &mut TestAppContext, (window, view): &(WindowHandle<Root>, Entity<PlannerView>), id: &str| {
        view.update(cx, |v, cx| {
            v.selection = Selection::Event(id.into());
            cx.notify();
        });
        frame(cx, *window);
        view.read_with(cx, |v, cx| v.comments.input.read(cx).value().to_string())
    };
    let (a, b) = (open_with(cx, start), open_with(cx, again()));
    write(cx, &a, "e1", "散開は");
    write(cx, &b, "e2", "無敵で");
    for w in [&a, &b] {
        assert!(w.1.update(cx, |v, cx| v.ready_to_close(cx)));
    }
    let c = open_with(cx, again());
    assert_eq!((shown(cx, &c, "e1").as_str(), shown(cx, &c, "e2").as_str()), ("散開は", "無敵で"));
    // 送ったものは、次に開いたときには出ない
    shown(cx, &c, "e1");
    cx.update_window(c.0.into(), |_, w, cx| c.1.update(cx, |v, cx| v.submit_comment(w, cx))).unwrap();
    assert!(c.1.update(cx, |v, cx| v.ready_to_close(cx)));
    let d = open_with(cx, again());
    assert_eq!((shown(cx, &d, "e1").as_str(), shown(cx, &d, "e2").as_str()), ("", "無敵で"));
}

/// 練習日の欄を開いたまま同期しても、欄は新しい中身になり、書き足してもほかの人の直しを消さない。
/// ほかの人が直したところは、元に戻すでも戻さず、知らせる
#[gpui_kit::test]
fn an_open_day_follows_the_sync(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        in_room(v);
        add_day(v, cx);
        let id = v.room.schedule.sessions[0].id.clone();
        for memo in ["1回目", "2回目"] {
            v.edit_schedule(cx, |s, _| s.get_mut(&id).unwrap().memo = memo.into());
        }
        v.mode = super::Mode::Schedule;
        v.selection = Selection::Session(id);
        cx.notify();
    });
    frame(cx, window);
    view.update(cx, |v, cx| {
        let mut there = v.room.schedule.clone();
        there.sessions[0].memo = "1回目".into();
        let report = raid_room_sheets::RoomReport { title: "固定A".into(), schedule: Some(there), ..Default::default() };
        super::room_tests::synced(v, &v.room_id.clone(), Vec::new(), report, cx);
    });
    frame(cx, window);
    view.update(cx, |v, cx| {
        assert_eq!(v.days.inputs[3].input.read(cx).value(), "1回目");
        for _ in 0..2 {
            v.undo_schedule(cx);
            assert_eq!(v.room.schedule.sessions[0].memo, "1回目");
            assert_eq!(v.status, super::history::KEPT);
        }
    });
}

/// オートアタックの区間: 帯を押すと選べ、終わりと回数を出す。区分は選ばせない。攻撃の行と重ならないところに名前を出す
#[gpui_kit::test]
fn autos_are_shown_as_a_band(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    for (id, time, secs) in [("a1", 20.5, 30.0), ("a2", 60.0, 1.0)] {
        let mut e = plan.events[0].clone();
        (e.id, e.time, e.name, e.raidwide) = (id.into(), time, raid_room_core::AUTO_ATTACK.into(), false);
        (e.autos, e.takers) = (Some(raid_room_core::Autos { secs, count: 12 }), vec!["m1".into()]);
        plan.events.push(e);
    }
    let mut next = plan.events[0].clone();
    (next.id, next.time, next.name) = ("next".into(), 62.5, "続く全体攻撃".into());
    plan.events.push(next);
    let (window, view) = open(cx, plan);
    frame(cx, window);
    let label = |id: &str| ElementId::Name(format!("ev-{id}").into());
    assert!(has(cx, window, label("a1")), "全体攻撃の下にずらして出す");
    assert!(!has(cx, window, label("a2")), "空きがなければ帯だけ");
    // 区間の中にマウスを置くと、受ける人の軽減が出る。区間の外では出さない
    for (t, shown) in [(40.0, true), (55.0, false)] {
        view.update(cx, |v, cx| {
            v.shown_board_mut().hover_t = Some(t);
            cx.notify();
        });
        frame(cx, window);
        assert_eq!(has(cx, window, "hover-autos"), shown, "{t}");
    }
    click(cx, window, ElementId::Name("autos-a2".into()));
    assert_eq!(view.read_with(cx, |v, _| v.selection.clone()), Selection::Event("a2".into()));
    frame(cx, window);
    assert!(has(cx, window, "autos-facts"));
    assert!(!has(cx, window, "ev-rw") && !has(cx, window, "ev-tb"));
}

/// 攻撃の行のすぐ下に続くオートアタック。この時刻だと、名前をよける計算に端数の誤差が出て、描き終わらずに固まっていた
#[gpui_kit::test]
fn autos_right_after_an_attack_are_drawn(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.events[0].time = 62.1;
    let mut e = plan.events[0].clone();
    (e.id, e.time, e.name, e.raidwide) = ("a1".into(), 63.8, raid_room_core::AUTO_ATTACK.into(), false);
    e.autos = Some(raid_room_core::Autos { secs: 3.0, count: 2 });
    plan.events = vec![plan.events[0].clone(), e];
    let (window, _) = open(cx, plan);
    frame(cx, window);
    assert!(has(cx, window, ElementId::Name("ev-a1".into())));
}

/// とても大きな時刻を打ち間違えても、目盛りを描き終わる
#[gpui_kit::test]
fn a_huge_time_is_drawn(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.events[1].time = 1.0e9;
    let (window, view) = open(cx, plan);
    frame(cx, window);
    view.update(cx, |v, cx| {
        v.board.show_time(1.0e9);
        cx.notify();
    });
    frame(cx, window);
}

/// 列の見出しの名前は、そろって出すか、そろって出さない。狭い列は、画面が余っているときだけ名前の幅まで広げる
#[gpui_kit::test]
fn job_names_in_the_heads_are_all_or_nothing(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    plan.members.push(Member::with_job("m3", "", "GNB"));
    plan.label_members();
    let (window, view) = open(cx, plan);
    view.update(cx, |v, _| (v.ui.icon_only, v.ui.fit_all, v.ui.show_notes) = (true, false, false));
    let heads = |cx: &mut TestAppContext| {
        frame(cx, window);
        view.read_with(cx, |v, _| {
            let t = v.table();
            (t.named_heads(), t.column_width("m2"), t.column_width("m3"), t.max_h_off())
        })
    };
    let (on, _, wide, scroll) = heads(cx);
    assert!(on && scroll == 0.0, "画面が余っているので、スキルの少ない列を広げて名前を出す");
    // 列を増やして、画面の余りをなくす
    let add = |v: &mut PlannerView, n: usize| {
        (0..n).for_each(|i| v.plan.members.push(Member::with_job(format!("x{i}"), "", "GNB")));
        v.plan.label_members();
    };
    view.update(cx, |v, _| add(v, 10));
    // 横に送ったまま左の列を狭めて表が広くなっても、右に空きはできない
    frame(cx, window);
    view.update(cx, |v, _| (v.board.h_off, v.ui.room_width) = (1.0e6, 480.0));
    frame(cx, window);
    view.update(cx, |v, _| {
        v.board.h_off = v.table().max_h_off();
        v.ui.room_width = 200.0;
    });
    frame(cx, window);
    view.update(cx, |v, _| {
        assert!(v.board.h_off > v.table().max_h_off() && v.table().h_off() == v.table().max_h_off());
        (v.board.h_off, v.ui.room_width) = (0.0, 230.0);
    });
    let (on, other, narrow, _) = heads(cx);
    assert!(!on && narrow < wide, "1つでも入らなければ、どの列もアイコンだけで、幅は中身のまま: {narrow} {wide}");
    assert_eq!(other, narrow);
    // スキルの名前を出す広い列なら、画面に収まらなくても名前が入る
    view.update(cx, |v, _| v.ui.icon_only = false);
    let (on, _, _, scroll) = heads(cx);
    assert!(on && scroll > 0.0);
}
