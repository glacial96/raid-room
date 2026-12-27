//! 右パネル: コメント（スレッド、返信、書き直し、書きかけ）

use super::*;

/// コメント欄の入力の使い道
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CommentMode {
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

/// 書きかけ。`drafts.json` に1件ずつ保存する（項目を足すときは `#[serde(default)]`）
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Draft {
    /// 軽減表の ID
    plan: String,
    target: CommentTarget,
    mode: CommentMode,
    body: String,
}

impl Draft {
    fn is_for(&self, (plan, target): &(String, CommentTarget)) -> bool {
        self.plan == *plan && self.target == *target
    }
}

/// 前に閉じたときの書きかけ。消した軽減表のものは除く
pub(super) fn kept_drafts(storage: &raid_room_store::Storage) -> Vec<Draft> {
    read_drafts(storage).0
}

/// 保存してある書きかけと、このアプリでは読めないもの（新しい版が書いたなど。保存し直すときに、そのまま残す）
fn read_drafts(storage: &raid_room_store::Storage) -> (Vec<Draft>, Vec<serde_json::Value>) {
    let (mut drafts, mut unknown) = (Vec::new(), Vec::new());
    for v in storage.comment_drafts() {
        match serde_json::from_value::<Draft>(v.clone()) {
            Ok(d) if storage.plan_file_text(&d.plan).is_some() => drafts.push(d),
            Ok(_) => {}
            Err(_) => unknown.push(v),
        }
    }
    (drafts, unknown)
}

/// コメントの入力欄と、ほかの対象に書きかけたもの
pub(super) struct CommentBox {
    pub(super) input: Entity<InputState>,
    /// 入力が、新しいコメント・返信・書き直しのどれか
    mode: CommentMode,
    /// 入力がどれのものか（プランの ID と対象）。選び直したら入れ替える
    owner: (String, CommentTarget),
    drafts: Vec<Draft>,
    /// 起動したときに読んだ書きかけ（ほかのウィンドウが足したものと見分ける）
    loaded: Vec<Draft>,
    _sub: Subscription,
}

impl CommentBox {
    pub(super) fn new(loaded: Vec<Draft>, window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(CommentMode::New.placeholder()));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_comment(window, cx);
            }
        });
        Self { input, mode: CommentMode::New, owner: (String::new(), CommentTarget::Plan), drafts: loaded.clone(), loaded, _sub: sub }
    }
}

impl PlannerView {
    /// 返信・編集の相手が、今表示しているコメントのものでなければ（選び直した・消えたなど）新しいコメントに戻す。
    /// 返信を残して消されたコメントには、返信はできるが、書き直しはできない
    fn effective_comment_mode(&self) -> CommentMode {
        let target = self.comment_target();
        let find = |id: &str| self.plan.comments.iter().find(|c| c.id == id && c.target == target);
        match &self.comments.mode {
            CommentMode::Reply(id) if find(id).is_none() => CommentMode::New,
            CommentMode::Edit(id) if find(id).is_none_or(|c| c.is_removed()) => CommentMode::New,
            m => m.clone(),
        }
    }

    /// 同期で付ける先（枠・スキル・攻撃）がなくなった書きかけを、プラン全体のコメントの書きかけに移す。移した数を返す
    pub(super) fn rehome_drafts(&mut self, cx: &App) -> usize {
        let plan = &self.plan;
        let gone = |id: &str, target: &CommentTarget| *id == self.plan_id && !plan.has_target(target);
        let mut moved = 0;
        let writing = !self.comments.input.read(cx).value().trim().is_empty();
        let (id, target) = &mut self.comments.owner;
        let now = std::iter::once((&*id, target, &mut self.comments.mode, writing));
        for (id, target, mode, written) in now.chain(self.comments.drafts.iter_mut().map(|d| (&d.plan, &mut d.target, &mut d.mode, true))) {
            if written && gone(id, target) {
                *target = CommentTarget::Plan;
                *mode = CommentMode::New;
                moved += 1;
            }
        }
        // プラン全体のコメントの空の欄が出ていたら、次の描画で書きかけに入れ替える
        if moved > 0 && !writing {
            self.comments.owner = (String::new(), CommentTarget::Plan);
        }
        moved
    }

    /// 入力欄の書きかけ。手を付けていない書き直しは、元の本文と同じなので数えない
    fn draft_now(&self, cx: &App) -> Option<Draft> {
        let body = self.comments.input.read(cx).value().to_string();
        let untouched = match &self.comments.mode {
            // プランを切り替えた直後は、元の本文がもう手元にない
            CommentMode::Edit(id) if self.comments.owner.0 == self.plan_id => {
                self.plan.comments.iter().any(|c| &c.id == id && c.body == body)
            }
            _ => false,
        };
        let (plan, target) = self.comments.owner.clone();
        (!body.trim().is_empty() && !untouched).then(|| Draft { plan, target, mode: self.comments.mode.clone(), body })
    }

    /// 入力欄の書きかけを取っておく
    fn stash_comment(&mut self, cx: &App) {
        let draft = self.draft_now(cx);
        self.comments.drafts.extend(draft);
    }

    /// 閉じる前に、書きかけを保存する。次に開いたとき、同じところに続きが出る。書けなければ理由
    pub(super) fn keep_drafts(&mut self, cx: &App) -> Result<(), String> {
        let mine: Vec<Draft> = self.comments.drafts.iter().cloned().chain(self.draft_now(cx)).collect();
        // ほかのウィンドウが、このウィンドウを開いたあとに残したもの
        let (mut all, mut values) = read_drafts(&self.storage);
        all.retain(|d| !self.comments.loaded.contains(d) && !mine.contains(d));
        all.extend(mine.iter().cloned());
        for d in &all {
            values.push(serde_json::to_value(d).map_err(|e| e.to_string())?);
        }
        self.storage.save_comment_drafts(&values)?;
        self.comments.loaded = mine;
        Ok(())
    }

    /// 返信か書き直しを始める。それまでの書きかけは取っておき、前に同じことをしかけていれば続きから
    fn start_comment(&mut self, mode: CommentMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.effective_comment_mode() != mode {
            self.stash_comment(cx);
            let kept = self.comments.drafts.iter().rposition(|d| d.is_for(&self.comments.owner) && d.mode == mode);
            let body = match (kept, &mode) {
                (Some(i), _) => self.comments.drafts.remove(i).body,
                (None, CommentMode::Edit(id)) => {
                    self.plan.comments.iter().find(|c| &c.id == id).map(|c| c.body.clone()).unwrap_or_default()
                }
                (None, _) => String::new(),
            };
            self.show_comment_input(mode, body, window, cx);
        }
        self.comments.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// 今の入力を終えて（送った・やめた・対象が変わった）、今の対象でいちばん新しい書きかけに戻る
    fn resume_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (mode, body) = match self.comments.drafts.iter().rposition(|d| d.is_for(&self.comments.owner)) {
            Some(i) => {
                let Draft { mode, body, .. } = self.comments.drafts.remove(i);
                (mode, body)
            }
            None => (CommentMode::New, String::new()),
        };
        self.show_comment_input(mode, body, window, cx);
        cx.notify();
    }

    fn show_comment_input(&mut self, mode: CommentMode, body: String, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = mode.placeholder();
        self.comments.mode = mode;
        self.comments.input.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(body, window, cx);
        });
    }

    /// コメント欄の入力を、選んでいるものに合わせて入れ替える（描画の最初と、送る前に呼ぶ）。
    /// 書きかけは対象ごとに取っておく。別の攻撃や別のプランに付かないように、また、戻ってきたら続きを書けるように
    pub(super) fn sync_comment_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = (self.plan_id.clone(), self.comment_target());
        if self.comments.owner == now {
            return;
        }
        self.stash_comment(cx);
        self.comments.owner = now;
        self.resume_comment(window, cx);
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
        self.resume_comment(window, cx);
        // 前の書きかけが戻ったら、入力欄から離れる。勢いで Enter を2度押しても、その書きかけまで送らないように。
        // 表にも移らない（続けて押した Backspace で、選んでいるスキルが消えないように）
        if !self.comments.input.read(cx).value().is_empty() {
            window.blur(cx);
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
            // 書き直している・返信しているコメントを枠で示す
            let active = mode == CommentMode::Edit(c.id.clone()) || mode == CommentMode::Reply(c.id.clone());
            let btn = |kind: &str, icon: Ic, tip: &'static str| {
                Button::new(ElementId::Name(format!("{kind}-{}", c.id).into())).xsmall().ghost().icon(icon).tooltip(tip)
            };
            let (removed, has_replies) = (c.is_removed(), self.plan.replies_to(&c.id).next().is_some());
            let (edit_id, del_id, reply_id) = (c.id.clone(), c.id.clone(), c.id.clone());
            list = list.child(
                // 返信は、字下げと左の線で返信先の下に付ける
                div().when(is_reply, |d| d.ml_4().border_l_2().border_color(line())).child(
                    div()
                        .id(ElementId::Name(format!("comment-{}", c.id).into()))
                        .group("comment")
                        .flex()
                        .gap_1()
                        .p_2()
                        .rounded_md()
                        .bg(surface())
                        // 枠はいつも付けておく。選んだときに中の文字が動かないように
                        .border_1()
                        .border_color(if active { accent() } else { surface() })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(div().when(removed, |d| d.text_color(text_faint())).child(c.body.clone()))
                                .when(!removed, |d| d.child(div().text_xs().text_color(text_faint()).child(c.author.clone()))),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_start()
                                .when(!is_reply, |d| {
                                    d.child(btn("reply", Ic::Reply, "返信").on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_comment(CommentMode::Reply(reply_id.clone()), window, cx)
                                    })))
                                })
                                .when(!removed, |d| {
                                    d.child(btn("edit", Ic::Pencil, "書き直す").on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_comment(CommentMode::Edit(edit_id.clone()), window, cx)
                                    })))
                                    .child(
                                        btn("del", Ic::Trash, if has_replies { "削除（返信は残ります）" } else { "削除" })
                                            .on_click(cx.listener(move |this, _, _, cx| this.delete_comment(&del_id, cx))),
                                    )
                                }),
                        ),
                ),
            );
        }
        // 返信・書き直しのときは、何をしているかを入力欄の上に出す（×でやめる）
        let banner = match &mode {
            CommentMode::New => None,
            CommentMode::Reply(id) => {
                let to = self.plan.comments.iter().find(|c| &c.id == id);
                let who = to.map(|c| if c.is_removed() { c.body.clone() } else { c.author.clone() }).unwrap_or_default();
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
                                .on_click(cx.listener(|this, _, window, cx| this.resume_comment(window, cx))),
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
