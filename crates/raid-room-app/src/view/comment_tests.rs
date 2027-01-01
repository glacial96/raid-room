//! 書き直し中のコメントが、同期などでほかから直されたときのテスト（docs/specs/sheet-sync.md の 5.3）

use gpui_kit::base::Root;
use gpui_kit::{AppContext, ElementId, Entity, TestAppContext, WindowHandle};
use raid_room_core::{CommentTarget, Plan};

use super::tests::{click, finish_sync, frame, has, open, open_with, small_plan, type_comment};
use super::{PlannerView, Selection, Startup};

/// コメントが1つあるプランを開き、鉛筆を押したところ
struct Editing {
    window: WindowHandle<Root>,
    view: Entity<PlannerView>,
    id: String,
}

impl Editing {
    fn start(cx: &mut TestAppContext) -> Self {
        Self::start_with(cx, "散開は南")
    }

    fn start_with(cx: &mut TestAppContext, body: &str) -> Self {
        let mut plan = small_plan();
        let id = plan.add_comment(CommentTarget::Plan, "MT", body);
        let (window, view) = open(cx, plan);
        click(cx, window, "open-notes");
        frame(cx, window);
        let e = Self { window, view, id };
        e.pencil(cx);
        e
    }

    fn pencil(&self, cx: &mut TestAppContext) {
        click(cx, self.window, ElementId::Name(format!("edit-{}", self.id).into()));
        frame(cx, self.window);
    }

    fn write(&self, cx: &mut TestAppContext, text: &str) {
        type_comment(cx, self.window, &self.view, text);
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window.into(), keys);
        frame(cx, self.window);
    }

    /// ほかの人の直しが、同期で届く（描き直す前まで）
    fn arrive(&self, cx: &mut TestAppContext, edit: impl FnOnce(&mut Plan)) {
        self.view.update(cx, |v, cx| {
            let sent = v.plan.clone();
            let mut synced = sent.clone();
            edit(&mut synced);
            finish_sync(v, &sent, Some(&sent), &synced, &Default::default(), cx);
            cx.notify();
        });
    }

    fn fixed_to(&self, cx: &mut TestAppContext, body: &str) {
        self.arrive(cx, |p| p.comments.iter_mut().find(|c| c.id == self.id).unwrap().body = body.into());
    }

    fn enter(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, w, cx| self.view.update(cx, |v, cx| v.submit_comment(w, cx))).unwrap();
        frame(cx, self.window);
    }

    fn input(&self, cx: &mut TestAppContext) -> String {
        self.view.read_with(cx, |v, cx| v.comments.input.read(cx).value().to_string())
    }

    fn bodies(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.view.read_with(cx, |v, _| v.plan.comments.iter().map(|c| c.body.clone()).collect())
    }
}

/// 鉛筆を押しただけなら、欄は届いた直しに変わる。描き直す前に Enter を押しても、直しは消えない
#[gpui_kit::test]
fn an_untouched_edit_follows_the_sync(cx: &mut TestAppContext) {
    let e = Editing::start(cx);
    e.fixed_to(cx, "散開は北");
    frame(cx, e.window);
    assert_eq!(e.input(cx), "散開は北");
    assert!(!has(cx, e.window, "comment-replace"));
    e.fixed_to(cx, "散開は東");
    e.enter(cx);
    assert_eq!(e.bodies(cx), ["散開は東"]);
}

/// 直しかけなら、Enter では置き換えずに知らせる。置き換えるのは、届いた直しを見てボタンを押したときだけ
#[gpui_kit::test]
fn a_touched_edit_asks_before_replacing(cx: &mut TestAppContext) {
    let e = Editing::start(cx);
    e.write(cx, "散開は南東");
    e.fixed_to(cx, "散開は北");
    for _ in 0..2 {
        e.enter(cx);
        assert_eq!(e.bodies(cx), ["散開は北"], "Enter を2度押しても残る");
        assert_eq!(e.input(cx), "散開は南東");
        assert!(has(cx, e.window, "comment-replace"));
    }
    click(cx, e.window, "comment-replace");
    frame(cx, e.window);
    assert_eq!(e.bodies(cx), ["散開は南東"]);
    assert_eq!(e.input(cx), "");
    // やめれば、届いた直しのまま
    e.pencil(cx);
    e.write(cx, "やっぱり南");
    e.fixed_to(cx, "散開は北");
    frame(cx, e.window);
    click(cx, e.window, "comment-mode-cancel");
    frame(cx, e.window);
    assert_eq!((e.bodies(cx), e.input(cx)), (vec!["散開は北".to_string()], String::new()));
}

/// 届いた直しが、自分の書いた文と同じなら、聞かない
#[gpui_kit::test]
fn the_same_fix_is_not_asked(cx: &mut TestAppContext) {
    let e = Editing::start(cx);
    e.write(cx, "散開は北");
    e.fixed_to(cx, "散開は北");
    frame(cx, e.window);
    assert!(!has(cx, e.window, "comment-replace"));
    e.enter(cx);
    assert_eq!((e.bodies(cx), e.input(cx)), (vec!["散開は北".to_string()], String::new()));
}

/// 別の攻撃を見ているあいだに直されても、戻ってきた書きかけで上書きしない
#[gpui_kit::test]
fn a_put_away_edit_asks_before_replacing(cx: &mut TestAppContext) {
    let e = Editing::start(cx);
    e.write(cx, "散開は南東");
    e.view.update(cx, |v, cx| {
        v.selection = Selection::Event("e1".into());
        cx.notify();
    });
    frame(cx, e.window);
    e.fixed_to(cx, "散開は北");
    frame(cx, e.window);
    click(cx, e.window, "open-notes");
    frame(cx, e.window);
    assert_eq!(e.input(cx), "散開は南東");
    e.enter(cx);
    assert_eq!(e.bodies(cx), ["散開は北"]);
    assert!(has(cx, e.window, "comment-replace"));
}

/// 閉じているあいだに直されても、開き直した書きかけで上書きしない
#[gpui_kit::test]
fn a_reopened_edit_asks_before_replacing(cx: &mut TestAppContext) {
    let store = std::sync::Arc::new(raid_room_store::MemoryStore::default());
    let startup = |plan: Plan| Startup { storage: raid_room_store::Storage::new(store.clone()), ..Startup::offline(plan) };
    let mut plan = small_plan();
    let id = plan.add_comment(CommentTarget::Plan, "MT", "散開は南");
    let opened = |cx: &mut TestAppContext, plan: &Plan| {
        let (window, view) = open_with(cx, startup(plan.clone()));
        click(cx, window, "open-notes");
        frame(cx, window);
        Editing { window, view, id: id.clone() }
    };
    let e = opened(cx, &plan);
    e.pencil(cx);
    e.write(cx, "散開は南東");
    e.view.update(cx, |v, cx| {
        v.persist(cx);
        assert!(v.ready_to_close(cx));
    });
    plan.comments[0].body = "散開は北".into();
    let e = opened(cx, &plan);
    assert_eq!(e.input(cx), "散開は南東");
    e.enter(cx);
    assert_eq!(e.bodies(cx), ["散開は北"]);
    assert!(has(cx, e.window, "comment-replace"));
}

/// 鉛筆を押しただけのコメントが消されたら、欄に残った元の文を、新しいコメントとして書き戻さない。
/// 前の書きかけが戻っても、その Enter では送らない
#[gpui_kit::test]
fn an_untouched_edit_goes_away_with_the_comment(cx: &mut TestAppContext) {
    let e = Editing::start(cx);
    click(cx, e.window, "comment-mode-cancel");
    e.write(cx, "書きかけ");
    e.pencil(cx);
    assert_eq!(e.input(cx), "散開は南");
    e.arrive(cx, |p| p.remove_comment(&e.id));
    cx.simulate_keystrokes(e.window.into(), "enter");
    frame(cx, e.window);
    assert!(e.bodies(cx).is_empty(), "{:?}", e.bodies(cx));
    assert_eq!(e.input(cx), "書きかけ");
}

/// 攻撃ごと消されたときも、手を付けていない書き直しは、プラン全体の書きかけに移さない
#[gpui_kit::test]
fn an_untouched_edit_is_not_moved_to_the_plan(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let id = plan.add_comment(CommentTarget::Event("e1".into()), "MT", "散開は南");
    let (window, view) = open(cx, plan);
    view.update(cx, |v, _| v.selection = Selection::Event("e1".into()));
    frame(cx, window);
    let e = Editing { window, view, id };
    e.pencil(cx);
    e.arrive(cx, |p| {
        p.remove_event("e1");
    });
    frame(cx, window);
    click(cx, window, "open-notes");
    frame(cx, window);
    assert_eq!(e.input(cx), "");
}

/// 知らせが出たあとに打ち直して、途中で元の文や届いた文と同じになっても、続きの Enter で上書きしない
#[gpui_kit::test]
fn retyping_through_a_matching_text_still_asks(cx: &mut TestAppContext) {
    for (mine, on_the_way) in [("散開は南東", "散開は南"), ("散開は北東", "散開は北")] {
        let e = Editing::start(cx);
        e.write(cx, mine);
        e.fixed_to(cx, "散開は北");
        frame(cx, e.window);
        e.keys(cx, "backspace");
        assert_eq!(e.input(cx), on_the_way, "打っている欄は変わらない");
        e.keys(cx, "backspace");
        cx.simulate_input(e.window.into(), "西");
        e.keys(cx, "enter");
        assert_eq!((e.bodies(cx), e.input(cx)), (vec!["散開は北".to_string()], "散開は西".to_string()));
        assert!(has(cx, e.window, "comment-replace"));
    }
}

/// 欄は改行を捨てるが、改行のあるコメントでも、鉛筆を押しただけなら手を付けていないと見る
#[gpui_kit::test]
fn an_untouched_edit_with_line_breaks_follows_the_sync(cx: &mut TestAppContext) {
    let e = Editing::start_with(cx, "散開は南\n頭割りは北");
    e.fixed_to(cx, "散開は東\n頭割りは北");
    frame(cx, e.window);
    assert_eq!(e.input(cx), "散開は東頭割りは北");
    assert!(!has(cx, e.window, "comment-replace"));
    e.keys(cx, "enter");
    assert_eq!(e.bodies(cx), ["散開は東\n頭割りは北"], "触らずに Enter を押しても、改行は残る");
    e.pencil(cx);
    e.arrive(cx, |p| p.remove_comment(&e.id));
    e.keys(cx, "enter");
    assert_eq!((e.bodies(cx), e.input(cx)), (Vec::new(), String::new()));
}

/// 解決済みにすると、数字が減って畳まれる。開いて戻せる。返信しても戻る
#[gpui_kit::test]
fn resolved_notes_fold_and_come_back(cx: &mut TestAppContext) {
    let mut plan = small_plan();
    let a = plan.add_comment(CommentTarget::Plan, "MT", "2層の後半から");
    let (window, view) = open(cx, plan);
    click(cx, window, "open-notes");
    frame(cx, window);
    let key = |kind: &str| ElementId::Name(format!("{kind}-{a}").into());
    let left = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.plan.open_notes());
    assert!(!has(cx, window, "resolved-comments"));
    click(cx, window, key("resolve"));
    frame(cx, window);
    assert_eq!(left(cx), 0);
    assert!(!has(cx, window, key("comment")) && has(cx, window, "resolved-comments"));
    click(cx, window, "resolved-comments");
    frame(cx, window);
    click(cx, window, key("reopen"));
    frame(cx, window);
    assert_eq!(left(cx), 1);
    assert!(has(cx, window, key("comment")) && !has(cx, window, "resolved-comments"));

    click(cx, window, key("resolve"));
    frame(cx, window);
    click(cx, window, "resolved-comments");
    frame(cx, window);
    click(cx, window, key("reply"));
    type_comment(cx, window, &view, "了解");
    cx.update_window(window.into(), |_, w, cx| view.update(cx, |v, cx| v.submit_comment(w, cx))).unwrap();
    frame(cx, window);
    assert_eq!(left(cx), 1);

    // ほかのものへのコメントには、解決済みのボタンを出さない
    let e = view.update(cx, |v, cx| {
        let e = v.plan.events[0].id.clone();
        let c = v.plan.add_comment(CommentTarget::Event(e.clone()), "MT", "散開");
        v.app.selection = Selection::Event(e);
        cx.notify();
        c
    });
    frame(cx, window);
    assert!(has(cx, window, ElementId::Name(format!("reply-{e}").into())));
    assert!(!has(cx, window, ElementId::Name(format!("resolve-{e}").into())));
}
