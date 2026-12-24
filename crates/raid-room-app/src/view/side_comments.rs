//! 右パネル: コメント（スレッド、返信、書き直し、書きかけ）

use super::*;

/// コメント欄の入力の使い道
#[derive(Clone, PartialEq, Debug)]
enum CommentMode {
    New,
    /// このコメントに返信する
    Reply(String),
    /// このコメントを書き直す
    Edit(String),
}

impl CommentMode {
    /// 空の入力欄に出す文字
    fn placeholder(&self) -> &'static str {
        match self {
            CommentMode::New => "コメント",
            CommentMode::Reply(_) => "返信",
            CommentMode::Edit(_) => "コメントを書き直す",
        }
    }
}

/// コメントの入力欄と、ほかの対象に書きかけたもの
pub(super) struct CommentBox {
    pub(super) input: Entity<InputState>,
    /// 入力が、新しいコメント・返信・書き直しのどれか
    mode: CommentMode,
    /// 入力がどれのものか（プランの ID と対象）。選び直したら入れ替える
    owner: (String, CommentTarget),
    drafts: Vec<((String, CommentTarget), CommentMode, String)>,
    _sub: Subscription,
}

impl CommentBox {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(CommentMode::New.placeholder()));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_comment(window, cx);
            }
        });
        Self { input, mode: CommentMode::New, owner: (String::new(), CommentTarget::Plan), drafts: Vec::new(), _sub: sub }
    }
}

impl PlannerView {
    /// 返信・編集の相手が、今表示しているコメントのものでなければ（選び直した・消えたなど）新しいコメントに戻す
    fn effective_comment_mode(&self) -> CommentMode {
        let target = self.comment_target();
        let ok = |id: &str| self.plan.comments.iter().any(|c| c.id == id && c.target == target);
        match &self.comments.mode {
            CommentMode::Reply(id) | CommentMode::Edit(id) if !ok(id) => CommentMode::New,
            m => m.clone(),
        }
    }

    /// 今の対象に取っておいた、書きかけを取り出す
    fn take_comment_draft(&mut self) -> Option<(CommentMode, String)> {
        let i = self.comments.drafts.iter().rposition(|d| d.0 == self.comments.owner)?;
        let (_, mode, body) = self.comments.drafts.remove(i);
        Some((mode, body))
    }

    fn set_comment_mode(&mut self, mode: CommentMode, window: &mut Window, cx: &mut Context<Self>) {
        let editing = matches!(self.effective_comment_mode(), CommentMode::Edit(_));
        let typed = self.comments.input.read(cx).value().to_string();
        let mut mode = mode;
        // 書きかけがあるところで書き直しを始めたら、終わるまで取っておく
        if matches!(mode, CommentMode::Edit(_)) && !editing && !typed.trim().is_empty() {
            self.comments.drafts.push((self.comments.owner.clone(), self.comments.mode.clone(), typed.clone()));
        }
        let text = match &mode {
            CommentMode::Edit(id) => self.plan.comments.iter().find(|c| &c.id == id).map(|c| c.body.clone()).unwrap_or_default(),
            CommentMode::New if editing => match self.take_comment_draft() {
                Some((m, body)) => {
                    mode = m;
                    body
                }
                None => String::new(),
            },
            _ if editing => String::new(),
            _ => typed,
        };
        let placeholder = mode.placeholder();
        self.comments.mode = mode;
        self.comments.input.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// コメント欄の入力を、選んでいるものに合わせて入れ替える（描画の最初と、送る前に呼ぶ）。
    /// 書きかけは対象ごとに取っておく。別の攻撃や別のプランに付かないように、また、戻ってきたら続きを書けるように
    pub(super) fn sync_comment_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = (self.plan_id.clone(), self.comment_target());
        if self.comments.owner == now {
            return;
        }
        let body = self.comments.input.read(cx).value().to_string();
        let left = std::mem::replace(&mut self.comments.owner, now.clone());
        let mode = std::mem::replace(&mut self.comments.mode, CommentMode::New);
        if !body.trim().is_empty() {
            self.comments.drafts.push((left, mode, body));
        }
        let (mode, body) = self.take_comment_draft().unwrap_or((CommentMode::New, String::new()));
        let placeholder = mode.placeholder();
        self.comments.mode = mode;
        self.comments.input.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(body, window, cx);
        });
    }

    pub(super) fn submit_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_comment_draft(window, cx);
        let body = self.comments.input.read(cx).value().trim().to_string();
        let mode = self.effective_comment_mode();
        if body.is_empty() && !matches!(mode, CommentMode::Edit(_)) {
            return;
        }
        let author = self.author.clone();
        match &mode {
            CommentMode::New => {
                let target = self.comment_target();
                self.plan.add_comment(target, &author, &body);
            }
            CommentMode::Reply(id) => {
                self.plan.add_reply(id, &author, &body);
            }
            // 空にして確定したら、書き直しをやめる（消すのはごみ箱のボタンで）
            CommentMode::Edit(id) => {
                if !body.is_empty()
                    && let Some(c) = self.plan.comments.iter_mut().find(|c| &c.id == id)
                {
                    c.body = body;
                }
            }
        }
        self.set_comment_mode(CommentMode::New, window, cx);
        // 書き直しを終えたときは、その前の書きかけが戻っている
        if !matches!(mode, CommentMode::Edit(_)) {
            self.comments.input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.changed(cx);
    }

    pub(super) fn delete_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        self.plan.remove_comment(id);
        self.changed(cx);
    }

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
                Input::new(&self.comments.input)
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
