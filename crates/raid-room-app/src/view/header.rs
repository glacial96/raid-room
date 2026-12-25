//! メンバーとスキルの見出し、横スクロールのバー

use super::*;

impl Table<'_> {
    // ─── 描画: ヘッダ ───

    pub(super) fn render_header(&self, cx: &mut Context<PlannerView>) -> impl IntoElement {
        let lane_w = self.lane_w();
        let icon_only = self.icon_only();
        let mut cols = div().absolute().top_0().left(px(-self.board.h_off)).h_full().flex();
        let text_w = |s: &str| s.chars().map(|c| if c.is_ascii() { 9.0 } else { 12.0 }).sum::<f32>();
        // ログのキャラクターの名前は長い。だれかの名前が切れるなら、だれの役か分かるジョブの方を全員に出す
        let cut = |m: &&raid_room_core::Member| text_w(&m.name) + 16.0 > self.column_width(&m.id);
        let job_only = !self.editable() && self.visible_members().iter().any(cut);
        for m in self.visible_members() {
            let color = member_color(m);
            let me = self.is_me(m);
            let lanes = if self.compact() { Vec::new() } else { self.board.lanes.get(&m.id).cloned().unwrap_or_default() };
            let job = m.job_label();
            // ジョブの名前は、途中で切れるなら出さない（ツールチップには出す）。幅は全角 12・半角 9 で見積もる
            let need = text_w(&m.name) * 1.17 + text_w(&job) + 26.0 + if me { 19.0 } else { 0.0 };
            let job_fits = need <= self.column_width(&m.id);
            let tip = match self.editable() {
                true => format!("{}（{job}）: 名前・ジョブ・並び順を変える", m.name),
                false => format!("{}（{job}）", m.name),
            };
            let lane_row = div().flex().px(px(COL_PAD)).children(lanes.iter().filter_map(|sid| self.book.get(sid)).map(|sk| {
                let cell = div()
                    .id(ElementId::Name(format!("lane-{}-{}", m.id, sk.id).into()))
                    .flex_none()
                    .w(px(lane_w))
                    .h(px(LANE_HEAD_H))
                    .flex()
                    .items_center()
                    .tooltip({
                        let tip = format!("{}\n{}", sk.name, skill_summary(sk));
                        move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
                    });
                if icon_only {
                    cell.justify_center().child(self.app.icon(sk, 22.0))
                } else {
                    // 正式名称を省略せずに出す。アイコンの横に、列の幅いっぱいで2行まで（最長のスキル名でも収まる）
                    cell.gap_1().pr_0p5().items_center().child(self.app.icon(sk, 18.0)).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .line_height(px(13.0))
                            .text_color(text_main().opacity(0.75))
                            .child(sk.name.clone()),
                    )
                }
            }));
            cols = cols.child(
                div().flex_none().w(px(self.column_width(&m.id))).h_full().px(px(2.0)).pt_1().child(
                    div()
                        .size_full()
                        .rounded_t_lg()
                        .bg(if me { my_column(color) } else { column() })
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(div().h(px(if me { 5.0 } else { 3.0 })).w_full().bg(color))
                        .child(
                            div()
                                .id(ElementId::Name(format!("mhead-{}", m.id).into()))
                                .test_support()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .px_2()
                                .h(px(22.0))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .when(self.app.selection == Selection::Member(m.id.clone()), |d| d.bg(surface_hover()))
                                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                .when(self.editable(), |d| {
                                    let mid = m.id.clone();
                                    d.cursor_pointer().hover(|d| d.bg(surface_hover())).on_click(cx.listener(move |this, _, _, cx| {
                                        this.selection = Selection::Member(mid.clone());
                                        cx.notify();
                                    }))
                                })
                                .when(me, |d| d.child(Icon::new(Ic::User).size(px(13.0)).text_color(color)))
                                .when(!job_only, |d| {
                                    d.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(text_main()).child(m.name.clone()))
                                })
                                .when(job_fits || job_only, |d| d.child(div().text_xs().text_color(color).child(job))),
                        )
                        .child(lane_row),
                ),
            );
        }
        div()
            .flex()
            .flex_none()
            .h(px(HEADER_H))
            .w_full()
            .bg(bg())
            .text_xs()
            .text_color(text_dim())
            // 左の3列（時間・ボスの攻撃・軽減率）には見出しを付けない（中身で分かる）
            .child(div().flex_none().w(px(LEFT_W)))
            .child(div().relative().flex_1().h_full().overflow_hidden().child(cols))
    }

    /// 横スクロールのバーの、つまみの幅と左端（バーの左端から）
    fn hbar_thumb(&self) -> Option<(f32, f32)> {
        let total = self.members_width();
        let view = self.viewport_members_width();
        (total > view + 1.0).then(|| {
            let thumb_w = (view / total * view).max(40.0);
            let thumb_x = self.board.h_off / (total - view) * (view - thumb_w);
            (thumb_w, thumb_x)
        })
    }

    /// 表の下の横スクロールバー（列が画面に収まらないときだけ）。
    /// ドラッグはウィンドウ全体で追う（バーから外れても、ボタンを離すまで続く。`drag_hbar`）
    pub(super) fn render_hbar(&self, cx: &mut Context<PlannerView>) -> Option<impl IntoElement> {
        let (thumb_w, thumb_x) = self.hbar_thumb()?;
        let dragging = self.app.hbar_drag.is_some();
        Some(
            div().flex().flex_none().h(px(14.0)).w_full().bg(bg()).child(div().flex_none().w(px(LEFT_W))).child(
                div()
                    .id("hbar")
                    .relative()
                    .flex_1()
                    .h_full()
                    .cursor_pointer()
                    .group("hbar")
                    .child(div().absolute().left_0().right_0().top(px(5.0)).h(px(4.0)).rounded_full().bg(line().opacity(0.5)))
                    .child(
                        div()
                            .absolute()
                            .top(px(3.0))
                            .left(px(thumb_x))
                            .w(px(thumb_w))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(text_faint().opacity(if dragging { 0.95 } else { 0.6 }))
                            .group_hover("hbar", |d| d.bg(text_faint().opacity(0.9))),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            let b = this.shown_board().body_bounds.get();
                            let x = f32::from(ev.position.x) - f32::from(b.origin.x) - LEFT_W;
                            // つまみをつかんだら、つかんだ位置を保って動かす。つまみの外なら、そこへつまみの中央を移す
                            let grab = if x >= thumb_x && x <= thumb_x + thumb_w { x - thumb_x } else { thumb_w / 2.0 };
                            this.hbar_drag = Some(grab);
                            this.drag_hbar(ev.position.x);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            ),
        )
    }
}

impl PlannerView {
    /// 横スクロールバーのドラッグ中: つまみの左端を、ポインタの位置からつかんだ分だけ左に置く
    pub(super) fn drag_hbar(&mut self, x: Pixels) {
        let table = self.table();
        let (Some(grab), Some((thumb_w, _))) = (self.hbar_drag, table.hbar_thumb()) else { return };
        let view = table.viewport_members_width();
        let left = f32::from(x) - f32::from(table.board.body_bounds.get().origin.x) - LEFT_W - grab;
        let ratio = (left / (view - thumb_w).max(1.0)).clamp(0.0, 1.0);
        let max = table.max_h_off();
        self.set_h_off(ratio * max);
    }
}
