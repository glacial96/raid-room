//! 初めの画面: 部屋に入る・作る。入ったことのある部屋があれば、そこへ1回で戻れる

use super::sheets::{SheetBusy, SheetConfirm};
use super::*;

/// 初めの画面の入力欄
pub(super) struct StartForm {
    /// 作る部屋の名前
    pub(super) name: Entity<InputState>,
    /// もらったリンク
    pub(super) link: Entity<InputState>,
    _subs: [Subscription; 2],
}

impl StartForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("例: 火曜固定"));
        let link = cx.new(|cx| InputState::new(window, cx).placeholder("https://docs.google.com/..."));
        let enter = |i: &Entity<InputState>, act: fn(&mut PlannerView, &mut Context<PlannerView>), cx: &mut Context<PlannerView>| {
            cx.subscribe(i, move |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    act(this, cx);
                }
            })
        };
        let _subs = [enter(&name, PlannerView::create_room, cx), enter(&link, PlannerView::join_room, cx)];
        Self { name, link, _subs }
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        [&self.name, &self.link].iter().any(|i| i.focus_handle(cx).is_focused(window))
    }
}

fn card(title: &'static str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .rounded_lg()
        .bg(surface())
        .border_1()
        .border_color(line())
        .child(div().text_base().font_weight(FontWeight::BOLD).child(title))
}

impl PlannerView {
    pub(super) fn render_start(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.sheets.busy;
        let label = |text: &'static str| div().text_xs().text_color(text_dim()).child(text);
        let rooms = self.other_rooms();
        let returning = !rooms.is_empty();
        let view = cx.entity();
        let known = div().flex().flex_col().gap_1().children(rooms.iter().map(|r| {
            let id = r.id.clone();
            sidebar::known_room("start", r, &view)
                .bg(surface())
                .on_click(cx.listener(move |this, _, _, cx| this.return_to_room(&id, cx)))
                .test_support()
        }));
        let content = div()
            .w(px(760.0))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_5()
            .p_4()
            .child(div().text_center().text_xl().font_weight(FontWeight::BOLD).child("部屋に入る"))
            .when(returning, |d| d.child(div().flex().flex_col().gap_2().child(label("前に入った部屋")).child(known)))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .child(
                        card("招かれた部屋に入る")
                            .child(label("もらったリンク"))
                            .child(Input::new(&self.start.link).prefix(Icon::new(Ic::Link).size(px(13.0)).text_color(text_faint())))
                            .child(div().flex_1().child(label("部屋の軽減表と日程が、すべてそろいます。")))
                            .child(
                                Button::new("room-join")
                                    .label("部屋に入る")
                                    .loading(busy == Some(SheetBusy::Join))
                                    .on_click(cx.listener(|this, _, _, cx| this.join_room(cx))),
                            ),
                    )
                    .child(
                        card("新しく作る")
                            .child(label("部屋の名前"))
                            .child(Input::new(&self.start.name))
                            .child(div().flex_1().child(label("この名前のスプレッドシートが、あなたの Google ドライブにできます。")))
                            .child(
                                Button::new("room-create")
                                    .primary()
                                    .label("部屋を作る")
                                    .loading(busy == Some(SheetBusy::Create))
                                    .on_click(cx.listener(|this, _, _, cx| this.create_room(cx))),
                            ),
                    ),
            )
            // うまくいかなかったわけと、次にすること
            .when(busy == Some(SheetBusy::Login) || self.sheets.confirm.is_some() || self.sheets.msg.is_some(), |d| {
                let allow = matches!(self.sheets.confirm, Some(SheetConfirm::Allow(_)));
                d.child(
                    div()
                        .id("start-msg")
                        .test_support()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded_md()
                        .bg(warn().opacity(0.12))
                        .text_sm()
                        .children(self.sheets.msg.clone().map(|m| div().child(m)))
                        .when(allow, |d| d.child(self.render_allow(cx)))
                        .when(!allow, |d| d.children(self.render_google_wait(cx))),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_center()
                    .gap_4()
                    .child(
                        Button::new("start-log")
                            .ghost()
                            .icon(Ic::Timer)
                            .label("ログから軽減を見る")
                            .tooltip("部屋に入らなくても、FF Logs のログに入っていた軽減を見られます")
                            .on_click(cx.listener(|this, _, window, cx| this.set_mode(Mode::Log, window, cx))),
                    )
                    .child(
                        Button::new("start-blank")
                            .ghost()
                            .icon(Ic::Plus)
                            .label("空の軽減表を作る")
                            .tooltip("部屋を作らずに、この PC だけで始めます。あとから部屋に出せます")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.new_plan(8, cx);
                            })),
                    )
                    .child(
                        Button::new("start-sample")
                            .ghost()
                            .icon(Ic::Table2)
                            .label("見本の軽減表を開く")
                            .on_click(cx.listener(|this, _, _, cx| this.open_sample(cx))),
                    ),
            );
        div()
            .id("start")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(div().min_h_full().flex().items_center().justify_center().child(content))
    }
}
