//! 左の列: いる部屋（名前・日程・軽減表・招待）を1つの枠にまとめ、部屋と関係のないものは枠の外に置く。細く畳める

use super::room::KnownRoom;
use super::sheets::Bell;
use super::*;

/// 広げているときの幅の、下限と上限。下限は、部屋の名前と2つのボタン、日程の行が収まる幅
const WIDE: (f32, f32) = (200.0, 480.0);
/// 小さい窓でも、軽減表のスキルの列をこれだけは残す（ジョブの名前と、スキル3つほど）
const TABLE_REST: f32 = 115.0;
/// 境目をつかめる範囲（線の左と右）
const GRIP: (f32, f32) = (6.0, 4.0);

/// 左の列の幅を、この窓で使える範囲に収める
fn fit_width(width: f32, window: &Window) -> f32 {
    let rest = f32::from(window.viewport_size().width) - SIDE_W - LEFT_W - TABLE_REST;
    // とても小さい窓でも、はじめの幅までは広げられる
    width.clamp(WIDE.0, rest.clamp(UiSettings::default().room_width, WIDE.1)).round()
}
const NARROW: f32 = 48.0;

/// メニューの1行（左寄せのアイコンと文字）
pub(super) fn menu_item(id: &'static str, icon: Ic, label: &'static str) -> Button {
    let icon = Icon::new(icon).size(px(14.0)).flex_none().text_color(text_dim());
    Button::new(id).small().ghost().w_full().child(div().flex_1().flex().items_center().gap_2().child(icon).child(label))
}

/// 開いているメニューの中の操作。押すと、することをしてからメニューを閉じる
pub(super) struct Menu {
    pub(super) view: Entity<PlannerView>,
    pub(super) popover: Entity<PopoverState>,
}

impl Menu {
    pub(super) fn act(
        &self,
        act: impl Fn(&mut PlannerView, &mut Window, &mut Context<PlannerView>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (view, popover) = (self.view.clone(), self.popover.clone());
        move |_, window, cx| {
            view.update(cx, |this, cx| act(this, window, cx));
            popover.update(cx, |p, cx| p.dismiss(window, cx));
        }
    }
}

/// 列の1行。`current` は、今見ているもの
fn row(id: impl Into<ElementId>, icon: Ic, current: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .px_2()
        .h(px(30.0))
        .rounded_md()
        .cursor_pointer()
        .text_sm()
        .when(!current, |d| d.hover(|d| d.bg(surface_hover())))
        .when(current, |d| d.bg(accent().opacity(0.18)).font_weight(FontWeight::SEMIBOLD))
        .child(Icon::new(icon).size(px(14.0)).flex_none().text_color(if current { accent() } else { text_dim() }))
}

fn heading(text: &'static str) -> Div {
    div().flex_1().text_xs().text_color(text_dim()).child(text)
}

/// アイコンの右上に付ける印
fn dot(color: Hsla) -> Div {
    div().absolute().top(px(3.0)).right(px(3.0)).size(px(6.0)).rounded_full().bg(color)
}

/// 答えていない人の数
fn badge(n: usize) -> Div {
    div().flex_none().px(px(5.0)).rounded_full().bg(warn()).text_size(px(10.0)).text_color(on_bubble()).child(n.to_string())
}

/// 並べ替えるためにつかんでいる軽減表
#[derive(Clone)]
struct DraggedPlan {
    id: String,
    title: SharedString,
    private: bool,
    /// 今の順番
    at: usize,
}

/// つかんでいるあいだ、マウスに付いてくる札
impl Render for DraggedPlan {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let card = div()
            .max_w(px(180.0))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(accent())
            .bg(frame())
            .text_sm()
            .text_color(text_main())
            .truncate()
            .child(self.title.clone());
        // 入る先の名前に重ならないように、少し右下に出す
        div().pl_4().pt_5().child(card)
    }
}

impl PlannerView {
    pub(super) fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.ui.narrow_room { self.render_narrow(cx).into_any_element() } else { self.render_wide(window, cx).into_any_element() }
    }

    /// 次の練習日の日付
    fn next_session(&self) -> Option<String> {
        self.room.schedule.next(&platform::today()).map(|s| raid_room_core::schedule::day_label(&s.date))
    }

    /// 1週間以内の練習日に、まだ答えていない日がある人の数と、その名前の説明
    pub(super) fn waiting_soon(&self) -> Option<(usize, String)> {
        let members = self.asked_members();
        let names = self.room.schedule.waiting_soon(&platform::today(), &members);
        let list: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
        (!list.is_empty()).then(|| (list.len(), format!("1週間以内に未回答: {}", list.join("、"))))
    }

    fn narrow_button(&self, cx: &mut Context<Self>) -> Button {
        let narrow = self.ui.narrow_room;
        icon_btn("room-narrow", if narrow { Ic::ChevronsRight } else { Ic::ChevronsLeft }, if narrow { "列を広げる" } else { "列を畳む" })
            .on_click(cx.listener(|this, _, _, cx| {
                this.ui.narrow_room = !this.ui.narrow_room;
                this.save_ui(cx);
            }))
    }

    /// 部屋の同期。押すと、いつも同期する。点は、自分の変更か、シート側で変わったものが、まだそろっていない印
    fn sync_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let waiting = self.room_dirty() || self.sheets.watch.there();
        let tip = if waiting { "同期する（まだ同期していないものがあります）" } else { "同期する" };
        div()
            .relative()
            .flex_none()
            .child(icon_btn("room-sync", Ic::RefreshCw, tip).loading(self.sheets.busy.is_some()).on_click(cx.listener(|this, _, _, cx| {
                if this.sheets.busy.is_some() {
                    return;
                }
                if this.google_auth().is_ok_and(|g| g.token_source().is_ok()) {
                    this.room_sync(cx);
                } else {
                    // ログインの案内は、知らせの欄にある
                    this.selection = Selection::Sheets;
                    cx.notify();
                }
            })))
            .when(waiting, |d| d.child(dot(warn()).id("sync-waiting").test_support()))
    }

    /// 同期の知らせ。押すと欄を開き、もう1回押すと閉じる
    fn bell_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mark = self.sheets.bell();
        let (tip, text, color) = match mark {
            Some(Bell::Count(n)) => (format!("同期の知らせ（{n}件）"), if n > 99 { "99+".into() } else { n.to_string() }, accent()),
            Some(Bell::Alert) => ("同期の知らせ（確かめることがあります）".into(), "!".into(), danger()),
            None => ("同期の知らせ".into(), String::new(), accent()),
        };
        div()
            .relative()
            .flex_none()
            .child(
                icon_btn("room-bell", Ic::Bell, tip)
                    .selected(self.selection == Selection::Sheets)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Selection::Sheets, cx))),
            )
            .when(mark.is_some(), |d| {
                let mark = div()
                    .id("bell-mark")
                    .test_support()
                    .absolute()
                    .top(px(-3.0))
                    .right(px(-3.0))
                    .min_w(px(14.0))
                    .h(px(14.0))
                    .px(px(3.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(color)
                    .text_size(px(9.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(on_bubble())
                    .child(text);
                d.child(mark)
            })
    }

    /// 境目を引っぱるための細い帯。線の両側でつかめるように、列と表の上に重ねる。畳んでいれば出さない
    pub(super) fn width_handle(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let width = self.wide_width(window);
        let line = div().absolute().left(px(GRIP.0 - 2.0)).w(px(2.0)).h_full();
        let handle = div()
            .id("room-width")
            .test_support()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(width - GRIP.0))
            .w(px(GRIP.0 + GRIP.1))
            .cursor_col_resize()
            .group("room-width")
            .child(line.when(self.side_drag.is_some(), |d| d.bg(accent())).group_hover("room-width", |d| d.bg(accent())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.side_drag = Some(f32::from(ev.position.x) - width);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        (!self.ui.narrow_room).then_some(handle)
    }

    /// 今の窓での、左の列の幅。窓を狭くしても、覚えた幅は変えない
    fn wide_width(&self, window: &Window) -> f32 {
        fit_width(self.ui.room_width, window)
    }

    /// 境目を引っぱっているあいだ、帯から外れても、ボタンを離すまで追う
    pub(super) fn drag_side(&mut self, ev: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some(grab) = self.side_drag else { return };
        if ev.pressed_button == Some(MouseButton::Left) {
            // 小さい窓で触っただけでは、大きい窓で決めた幅を忘れない
            let width = fit_width(f32::from(ev.position.x) - grab, window);
            if width != self.wide_width(window) {
                self.ui.room_width = width;
                cx.notify();
            }
        } else {
            self.end_side_drag(cx);
        }
    }

    /// 引っぱり終わった。この幅を覚える
    pub(super) fn end_side_drag(&mut self, cx: &mut Context<Self>) {
        if self.side_drag.take().is_some() {
            self.save_ui(cx);
        }
    }

    fn render_wide(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.wide_width(window);
        let in_room = self.room_sheet().is_some();
        let header = div().flex().flex_none().items_center().justify_between().gap_1().h(px(34.0)).map(|d| {
            if in_room {
                d.child(div().flex_1().min_w_0().child(self.render_room_menu(width, cx)))
                    .child(self.sync_button(cx))
                    .child(self.bell_button(cx))
            } else {
                d.child(
                    Button::new("room-start")
                        .w_full()
                        .small()
                        .primary()
                        .icon(Ic::LogIn)
                        .label("部屋に入る")
                        .on_click(cx.listener(|this, _, window, cx| this.show_start(window, cx))),
                )
            }
        });
        let schedule = row("mode-schedule", Ic::CalendarDays, self.mode == Mode::Schedule)
            .child(div().child("日程"))
            .when_some(self.waiting_soon(), |d, (n, tip)| {
                let tip = SharedString::from(tip);
                let badge = badge(n).id("schedule-waiting").test_support();
                d.child(badge.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            })
            .child(div().flex_1())
            // 人数は1週間ぶんなので、この日の人数に見えないように離す
            .when_some(self.next_session(), |d, label| d.child(div().text_xs().text_color(text_dim()).child(label)))
            .on_click(cx.listener(|this, _, window, cx| this.set_mode(Mode::Schedule, window, cx)))
            .test_support();
        let n = self.room.members().len();
        let members = row("mode-members", Ic::Users, self.mode == Mode::Members)
            .child(div().flex_1().child("メンバー"))
            .when(n > 0, |d| d.child(div().text_xs().text_color(text_dim()).child(n.to_string())))
            .on_click(cx.listener(|this, _, window, cx| this.set_mode(Mode::Members, window, cx)))
            .test_support();
        let private = self.plans_shown(true);
        let mut plans = div().id("room-plans").flex_1().min_h_0().flex().flex_col().gap_0p5().overflow_y_scroll();
        plans = plans.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .pl_2()
                .h(px(28.0))
                .child(heading(if in_room { "軽減表" } else { "軽減表（自分だけ）" }))
                .child(self.render_add_plan(cx)),
        );
        for (at, p) in self.plans_shown(!in_room).into_iter().enumerate() {
            plans = plans.child(self.render_plan_row(p, at, !in_room, cx));
        }
        let below_private = !in_room || !private.is_empty();
        if in_room && !private.is_empty() {
            plans = plans.child(self.private_heading(cx));
            for (at, p) in private.into_iter().enumerate() {
                plans = plans.child(self.render_plan_row(p, at, true, cx));
            }
        }
        plans = plans.child(self.below_plans(below_private, cx));
        let frame = div()
            .id("room")
            .test_support()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(line())
            .bg(frame())
            .child(header)
            .child(schedule)
            .child(members)
            .child(plans)
            .children(self.room_url().map(|url| self.render_invite(url, cx)));
        let log = row("mode-log", Ic::Timer, self.mode == Mode::Log)
            .flex_1()
            .min_w_0()
            .child("ログから軽減を見る")
            .on_click(cx.listener(|this, _, window, cx| this.set_mode(Mode::Log, window, cx)))
            .test_support();
        div()
            .w(px(width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(bg())
            .border_r_1()
            .border_color(line())
            .child(frame)
            .child(div().flex().flex_none().items_center().gap_1().child(log).child(self.narrow_button(cx)))
    }

    /// 畳んだ列
    fn render_narrow(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, icon: Ic, tip: String, mode: Mode, cx: &mut Context<Self>| {
            icon_btn(id, icon, tip)
                .selected(self.mode == mode)
                .on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
        };
        let waiting = self.waiting_soon();
        let days = waiting.as_ref().map_or("日程".to_string(), |(n, _)| format!("日程（1週間以内に{n}人が未回答）"));
        div()
            .w(px(NARROW))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .py_2()
            .bg(bg())
            .border_r_1()
            .border_color(line())
            .child(self.narrow_button(cx))
            .map(|d| {
                if self.room_sheet().is_some() {
                    d.child(self.sync_button(cx)).child(self.bell_button(cx))
                } else {
                    d.child(
                        icon_btn("room-start", Ic::LogIn, "部屋に入る")
                            .on_click(cx.listener(|this, _, window, cx| this.show_start(window, cx))),
                    )
                }
            })
            .when(!self.plan_id.is_empty(), |d| d.child(item("mode-plan", Ic::Table2, "軽減表".into(), Mode::Plan, cx)))
            .child(
                div()
                    .relative()
                    .child(item("mode-schedule", Ic::CalendarDays, days, Mode::Schedule, cx))
                    .when(waiting.is_some(), |d| d.child(dot(warn()))),
            )
            .child(item("mode-members", Ic::Users, "メンバー".into(), Mode::Members, cx))
            .child(div().flex_1())
            .child(item("mode-log", Ic::Timer, "ログから軽減を見る".into(), Mode::Log, cx))
    }

    /// 部屋のリンク（スプレッドシートの URL）と、コピー・開くボタン
    fn render_invite(&self, url: String, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let copied = self.invite_copied;
        let (icon, tip) = if copied { (Ic::Check, "コピーしました") } else { (Ic::Copy, "リンクをコピー") };
        let (shown, open) = (url.clone(), url);
        div().id("room-invite").test_support().flex().flex_none().flex_col().gap_1().px_2().pb_1().child(heading("メンバーを招く")).child(
            div()
                .flex()
                .items_center()
                .h(px(30.0))
                .pl_2()
                .pr_1()
                .rounded_md()
                .border_1()
                .border_color(line())
                .bg(bg())
                .child(
                    div()
                        .id("invite-url")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(text_dim())
                        .child(shown.clone())
                        .tooltip(move |window, cx| Tooltip::new(shown.clone()).build(window, cx)),
                )
                .child(icon_btn("invite-copy", icon, tip).xsmall().on_click(cx.listener(|this, _, _, cx| this.copy_invite(cx))))
                .child(
                    icon_btn("invite-open", Ic::ExternalLink, "スプレッドシートを開く")
                        .xsmall()
                        .on_click(move |_, _, cx| cx.open_url(&open)),
                ),
        )
    }

    /// 「自分だけ」の見出し: 部屋の一覧のすぐ下なので、部屋のものを落とすといちばん後ろへ、「自分だけ」のものは先頭へ入る（線の出る側）
    fn private_heading(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let head = div().id("plans-private").flex().flex_none().items_center().pl_2().mt_2().h(px(28.0)).child(heading("自分だけ"));
        head.test_support()
            .drag_over::<DraggedPlan>(|s, d, _, _| if d.private { s.border_b_2() } else { s.border_t_2() }.border_color(accent()))
            .on_drop(cx.listener(|this, d: &DraggedPlan, _, cx| {
                this.move_plan(&d.id, d.private, if d.private { 0 } else { usize::MAX }, cx);
            }))
    }

    /// 一覧の下の空き: すぐ上の一覧（`private`）のものだけ、いちばん後ろへ入る
    fn below_plans(&self, private: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let empty = div().id("plans-end").flex_1().min_h(px(8.0));
        empty
            .test_support()
            .drag_over::<DraggedPlan>(move |s, d, _, _| if d.private == private { s.border_t_2().border_color(accent()) } else { s })
            .on_drop(cx.listener(move |this, d: &DraggedPlan, _, cx| {
                if d.private == private {
                    this.move_plan(&d.id, private, usize::MAX, cx);
                }
            }))
    }

    /// 軽減表の1行。上下に引っぱると並べ替えられる。`at` は一覧の中の順番
    fn render_plan_row(
        &self,
        p: &raid_room_store::PlanEntry,
        at: usize,
        private: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // 部屋の中では、部屋に出していないものに鍵を付ける
        let icon = if private && self.room_sheet().is_some() { Ic::Lock } else { Ic::Table2 };
        let open = p.id == self.plan_id;
        // 名前は、打ち替えたらすぐに（一覧の読み直しを待たずに）変わるように
        let title = if open { self.plan.title.clone() } else { p.title.clone() };
        let id = p.id.clone();
        let drag = DraggedPlan { id: id.clone(), title: title.clone().into(), private, at };
        let current = open && self.mode.has_plan();
        row(SharedString::from(format!("plan-{}", p.id)), icon, current)
            .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
            .drag_over::<DraggedPlan>(move |s, d, _, _| match d.at.cmp(&at) {
                // 線の出る側に入る
                _ if d.private != private => s,
                std::cmp::Ordering::Less => s.border_b_2().border_color(accent()),
                std::cmp::Ordering::Greater => s.border_t_2().border_color(accent()),
                std::cmp::Ordering::Equal => s,
            })
            .on_drop(cx.listener(move |this, d: &DraggedPlan, _, cx| {
                if d.private == private {
                    this.move_plan(&d.id, private, at, cx);
                }
            }))
            .group("plan-row")
            .relative()
            // 「…」のメニューを開いているあいだも、どの行のものか分かるように
            .when(!current && self.row_menu.as_ref() == Some(&p.id), |d| d.bg(surface_hover()))
            .child(div().flex_1().min_w_0().truncate().child(title.clone()))
            .child(self.render_row_menu(&p.id, private, current, cx))
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.switch_plan(id.clone(), window, cx)))
            .test_support()
    }

    /// 軽減表の行の右端の、引っぱる印と「…」。マウスを乗せると出る（ふだんは名前を隠さない）。
    /// 「…」から、開かなくても、その軽減表の名前を変える・複製・削除などができる。`current` は、行に今見ている色が付いているか
    fn render_row_menu(&self, id: &str, private: bool, current: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let (open, confirm) = (self.row_menu.as_deref() == Some(id), self.delete_warning(id));
        let has_room = self.room_sheet().is_some();
        let title_input = self.plan_title.input.clone();
        let (id, changed, changed_id) = (id.to_string(), view.clone(), id.to_string());
        let button = Button::new(SharedString::from(format!("plan-more-{id}"))).xsmall().ghost().icon(Ic::Ellipsis);
        let menu = Popover::new(SharedString::from(format!("plan-row-menu-{id}")))
            .anchor(Anchor::TopLeft)
            .trigger(button.tooltip("名前・複製・削除"))
            .on_open_change(move |open, _, cx| {
                changed.update(cx, |this, cx| {
                    this.confirm_delete = None;
                    this.row_menu = open.then(|| changed_id.clone());
                    cx.notify();
                })
            })
            .content(move |_, _, cx| {
                let menu = Menu { view: view.clone(), popover: cx.entity() };
                let actions = plans::plan_actions(&menu, &id, has_room, has_room && !private, confirm);
                let title = plans::title_field(view.clone(), &title_input);
                // 今見ている行の太字を、メニューに引き継がない
                div().flex().flex_col().gap_1().p_1().w(px(220.0)).font_weight(FontWeight::NORMAL).child(title).child(actions)
            });
        // 開いているあいだは、マウスが外れても消さない（メニューも一緒に消えるため）
        let back = if current { frame().blend(accent().opacity(0.18)) } else { surface_hover() };
        div()
            .absolute()
            .right(px(4.0))
            .flex()
            .items_center()
            .gap_1()
            .pl_1()
            .bg(back)
            .when(!open, |d| d.invisible().group_hover("plan-row", |s| s.visible()))
            .when(self.plans_shown(private).len() > 1, |d| d.child(Icon::new(Ic::GripVertical).size(px(12.0)).text_color(text_faint())))
            .child(menu)
    }

    /// 軽減表を追加する
    fn render_add_plan(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        Popover::new("plan-add")
            .anchor(Anchor::TopLeft)
            .trigger(Button::new("plan-add-btn").xsmall().ghost().icon(Ic::Plus).tooltip("軽減表を追加する"))
            .content(move |_, _, cx| {
                let menu = Menu { view: view.clone(), popover: cx.entity() };
                let size = |id: &'static str, label: &'static str, n: usize| {
                    menu_item(id, Ic::FilePlus, label).on_click(menu.act(move |this, _, cx| {
                        this.new_plan(n, cx);
                    }))
                };
                let import = menu_item("plan-import", Ic::CloudDownload, "FF Logs から取り込む").on_click(menu.act(|this, window, cx| {
                    this.set_mode(Mode::Plan, window, cx);
                    this.import_mode = ImportMode::NewPlan;
                    this.selection = Selection::Import;
                }));
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .w(px(200.0))
                    .child(import)
                    .child(size("plan-new", "空の軽減表（8人）", 8))
                    .child(size("plan-new-4", "空の軽減表（4人）", 4))
            })
    }

    /// 部屋の名前。押すと、名前の変更・ほかの部屋への移動が開く
    fn render_room_menu(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let input = self.room_name.input.clone();
        let name = self.room_title().to_string();
        let rooms = self.other_rooms();
        Popover::new("room-menu")
            .anchor(Anchor::TopLeft)
            .trigger(
                Button::new("room-menu-btn")
                    .ghost()
                    // 列の余白と、右の2つのボタンを除いた幅
                    .max_w(px(width - 90.0))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(name.clone()))
                    .tooltip(name)
                    .dropdown_caret(true),
            )
            .content(move |_, _, cx| {
                let menu = Menu { view: view.clone(), popover: cx.entity() };
                let known = rooms.iter().map(|room| {
                    let id = room.id.clone();
                    let enter = menu.act(move |this, _, cx| this.return_to_room(&id, cx));
                    known_room("menu", room, &view).on_click(enter).test_support()
                });
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .w(px(280.0))
                    .child(bound::menu_field(
                        view.clone(),
                        Input::new(&input).small().prefix(Icon::new(Ic::Pencil).size(px(12.0)).text_color(text_faint())),
                    ))
                    .child(div().h(px(1.0)).bg(line()))
                    .children(known)
                    .child(
                        menu_item("room-other", Ic::LogIn, "ほかの部屋に入る・作る")
                            .on_click(menu.act(|this, window, cx| this.show_start(window, cx))),
                    )
            })
    }
}

/// 入ったことのある部屋の1行（押したときに戻るのは、呼ぶ側で付ける）
pub(super) fn known_room(place: &str, room: &KnownRoom, view: &Entity<PlannerView>) -> Stateful<Div> {
    let (forget, forget_id) = (view.clone(), room.id.clone());
    div()
        .id(SharedString::from(format!("{place}-room-{}", room.id)))
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_sm()
        .hover(|d| d.bg(surface_hover()))
        .child(Icon::new(Ic::FolderOpen).size(px(14.0)).flex_none().text_color(text_dim()))
        .child(div().flex_1().min_w_0().truncate().child(room.name.clone()))
        .child(
            Button::new(SharedString::from(format!("{place}-forget-{}", room.id)))
                .xsmall()
                .ghost()
                .icon(Ic::X)
                .tooltip("一覧から外す（部屋は残ります）")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    forget.update(cx, |this, cx| this.forget_room(&forget_id, cx));
                }),
        )
}
