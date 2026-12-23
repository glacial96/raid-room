//! 右パネル: コメント（スレッド、返信、書き直し）

use super::*;

impl PlannerView {
    pub(super) fn render_comments(&self, target: CommentTarget, cx: &mut Context<Self>) -> impl IntoElement {
        let threads: Vec<(raid_room_core::Comment, bool)> =
            self.plan.comment_threads(&target).into_iter().map(|(c, r)| (c.clone(), r)).collect();
        let mode = self.effective_comment_mode();
        let mut list = div().flex().flex_col().gap_1();
        for (c, is_reply) in threads {
            let editing = mode == CommentMode::Edit(c.id.clone());
            let btn = |kind: &str, icon: Ic, tip: &'static str| {
                Button::new(ElementId::Name(format!("{kind}-{}", c.id).into())).xsmall().ghost().icon(icon).tooltip(tip)
            };
            let (edit_id, del_id, reply_id) = (c.id.clone(), c.id.clone(), c.id.clone());
            list = list.child(
                div()
                    .id(ElementId::Name(format!("comment-{}", c.id).into()))
                    .group("comment")
                    .flex()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .bg(surface())
                    .when(is_reply, |d| d.ml_4().border_l_2().border_color(line()))
                    .when(editing, |d| d.border_1().border_color(accent()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().child(c.body.clone()))
                            .child(div().text_xs().text_color(text_faint()).child(c.author.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_start()
                            .when(!is_reply, |d| {
                                d.child(btn("reply", Ic::Reply, "返信").on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_comment_mode(CommentMode::Reply(reply_id.clone()), window, cx)
                                })))
                            })
                            .child(btn("edit", Ic::Pencil, "書き直す").on_click(cx.listener(move |this, _, window, cx| {
                                this.set_comment_mode(CommentMode::Edit(edit_id.clone()), window, cx)
                            })))
                            .child(
                                btn("del", Ic::Trash, if is_reply { "削除" } else { "削除（返信も消えます）" })
                                    .on_click(cx.listener(move |this, _, _, cx| this.delete_comment(&del_id, cx))),
                            ),
                    ),
            );
        }
        // 返信・書き直しのときは、何をしているかを入力欄の上に出す（×でやめる）
        let banner = match &mode {
            CommentMode::New => None,
            CommentMode::Reply(id) => {
                let who = self.plan.comments.iter().find(|c| &c.id == id).map(|c| c.author.clone()).unwrap_or_default();
                Some((Ic::Reply, format!("{who} への返信")))
            }
            CommentMode::Edit(_) => Some((Ic::Pencil, "書き直し中（Enter で確定）".to_string())),
        };
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(list)
            .when_some(banner, |d, (icon, text)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(text_dim())
                        .child(Icon::new(icon).size(px(12.0)))
                        .child(div().flex_1().child(text))
                        .child(
                            Button::new("comment-mode-cancel")
                                .xsmall()
                                .ghost()
                                .icon(Ic::X)
                                .tooltip("やめる")
                                .on_click(cx.listener(|this, _, window, cx| this.set_comment_mode(CommentMode::New, window, cx))),
                        ),
                )
            })
            .child(
                Input::new(&self.comment_input)
                    .small()
                    .prefix(Icon::new(Ic::MessageCircle).size(px(13.0)).text_color(text_faint()))
                    .suffix(
                        Button::new("add-comment")
                            .xsmall()
                            .ghost()
                            .icon(Ic::CornerDownLeft)
                            .tooltip(match mode {
                                CommentMode::New => "追加（Enter）",
                                CommentMode::Reply(_) => "返信する（Enter）",
                                CommentMode::Edit(_) => "確定（Enter）",
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.submit_comment(window, cx))),
                    ),
            )
    }

}
