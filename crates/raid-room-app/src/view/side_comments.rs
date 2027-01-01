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
    /// 書き直しで、最後に見た元の本文（`CommentBox::base` と同じ）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<String>,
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
    /// 書き直しで、最後に見た元の本文。今の本文と違えば、書いているあいだにほかで直されている。
    /// None は分からない（前の版の書きかけ。確定の前に聞く）
    base: Option<String>,
    /// 人が欄に打ったか。欄と元の本文を比べて決めない（打っている途中でたまたま一致する。欄は改行を捨てるので、触らなくても違う）
    touched: bool,
    /// 入力がどれのものか（プランの ID と対象）。選び直したら入れ替える
    owner: (String, CommentTarget),
    drafts: Vec<Draft>,
    /// 解決済みのコメントを開いて見せているか
    show_resolved: bool,
    /// 起動したときに読んだ書きかけ（ほかのウィンドウが足したものと見分ける）
    loaded: Vec<Draft>,
    _sub: Subscription,
}

impl CommentBox {
    pub(super) fn new(loaded: Vec<Draft>, window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(CommentMode::New.placeholder()));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::PressEnter { .. } => this.submit_comment(window, cx),
                // アプリが入れた文（`set_value`）では来ない
                InputEvent::Change => this.comments.touched = true,
                _ => {}
            }
        });
        Self {
            input,
            mode: CommentMode::New,
            base: None,
            touched: false,
            owner: (String::new(), CommentTarget::Plan),
            drafts: loaded.clone(),
            show_resolved: false,
            loaded,
            _sub: sub,
        }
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
        let writing = self.draft_now(cx).is_some();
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

    /// 入力欄の書きかけ。手を付けていない書き直しは数えない
    fn draft_now(&self, cx: &App) -> Option<Draft> {
        let body = self.comments.input.read(cx).value().to_string();
        let editing = matches!(self.comments.mode, CommentMode::Edit(_));
        let untouched = editing && !self.comments.touched;
        let base = self.comments.base.clone().filter(|_| editing);
        let (plan, target) = self.comments.owner.clone();
        (!body.trim().is_empty() && !untouched).then(|| Draft { plan, target, mode: self.comments.mode.clone(), body, base })
    }

    /// 軽減表 `id` に、書きかけのコメントがあるか（前に閉じたウィンドウが残したものも）
    pub(super) fn has_draft(&self, id: &str, cx: &App) -> bool {
        let kept = read_drafts(&self.storage).0;
        self.draft_now(cx).iter().chain(&self.comments.drafts).chain(&kept).any(|d| d.plan == id)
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
            let (body, base) = match (kept, &mode) {
                (Some(i), _) => {
                    let Draft { body, base, .. } = self.comments.drafts.remove(i);
                    (body, base)
                }
                (None, CommentMode::Edit(id)) => {
                    let body = self.plan.comments.iter().find(|c| &c.id == id).map(|c| c.body.clone()).unwrap_or_default();
                    (body.clone(), Some(body))
                }
                (None, _) => (String::new(), None),
            };
            self.show_comment_input(mode, body, base, window, cx);
            self.comments.touched = kept.is_some();
        }
        self.comments.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// 今の入力を終えて（送った・やめた・対象が変わった）、今の対象でいちばん新しい書きかけに戻る
    fn resume_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (mode, body, base) = match self.comments.drafts.iter().rposition(|d| d.is_for(&self.comments.owner)) {
            Some(i) => {
                let Draft { mode, body, base, .. } = self.comments.drafts.remove(i);
                (mode, body, base)
            }
            None => (CommentMode::New, String::new(), None),
        };
        self.show_comment_input(mode, body, base, window, cx);
        // 取っておくのは、手を付けた書きかけだけ
        self.comments.touched = true;
        cx.notify();
    }

    /// `resume_comment` をして、前の書きかけが戻ったら、入力欄から離れる。勢いで Enter を押しても、その書きかけまで送らないように。
    /// 表にも移らない（続けて押した Backspace で、選んでいるスキルが消えないように）
    fn resume_unfocused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.resume_comment(window, cx);
        if !self.comments.input.read(cx).value().is_empty() {
            window.blur(cx);
        }
    }

    fn show_comment_input(&mut self, mode: CommentMode, body: String, base: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = mode.placeholder();
        self.comments.base = base;
        self.comments.mode = mode;
        self.comments.input.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(body, window, cx);
        });
    }

    /// コメント欄の入力を、選んでいるものと、同期などで変わった元の本文に合わせる（描画の最初と、送る前に呼ぶ）。
    /// 書きかけは対象ごとに取っておく。別の攻撃や別のプランに付かないように、また、戻ってきたら続きを書けるように
    pub(super) fn sync_comment_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = (self.plan_id.clone(), self.comment_target());
        if self.comments.owner != now {
            self.stash_comment(cx);
            self.comments.owner = now;
            self.comments.show_resolved = false;
            self.resume_comment(window, cx);
        }
        self.follow_edited_comment(window, cx);
    }

    /// 書き直しているコメントがほかで直された・消されたとき、手を付けていなければ欄を合わせる。
    /// 手を付けていれば欄はそのままにし、確定の前に聞く（`edited_under`）
    fn follow_edited_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let CommentMode::Edit(id) = &self.comments.mode else { return };
        if self.comments.touched {
            return;
        }
        match self.plan.comments.iter().find(|c| &c.id == id && !c.is_removed()).map(|c| c.body.clone()) {
            // 消された。元の文を新しいコメントとして書き戻さない
            None => self.resume_unfocused(window, cx),
            Some(body) if self.comments.base.as_ref() != Some(&body) => {
                self.comments.input.update(cx, |s, cx| s.set_value(body.clone(), window, cx));
                self.comments.base = Some(body);
            }
            Some(_) => {}
        }
    }

    /// 書き直しているあいだに、元のコメントがほかで直されていれば、その本文。欄の文と同じなら、消えるものがないので聞かない
    fn edited_under(&self, cx: &App) -> Option<String> {
        let CommentMode::Edit(id) = self.effective_comment_mode() else { return None };
        let body = &self.plan.comments.iter().find(|c| c.id == id)?.body;
        let same = self.comments.input.read(cx).value().trim() == body;
        (self.comments.base.as_ref() != Some(body) && !same).then(|| body.clone())
    }

    /// ほかで直された本文 `seen` を見たうえで、書き直した文で置き換える
    fn replace_comment(&mut self, seen: String, window: &mut Window, cx: &mut Context<Self>) {
        self.comments.base = Some(seen);
        self.submit_comment(window, cx);
    }

    pub(super) fn submit_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.comments.mode.clone();
        self.sync_comment_draft(window, cx);
        // 書き直しが終わって前の書きかけが戻った（まだ見ていないので送らない）か、ほかの人の直しを消してしまう
        if (matches!(was, CommentMode::Edit(_)) && was != self.comments.mode) || self.edited_under(cx).is_some() {
            cx.notify();
            return;
        }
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
            // 手を付けていなければ何も変えない（欄は改行を捨てている）。空にして確定したら、書き直しをやめる（消すのはごみ箱のボタンで）
            CommentMode::Edit(id) => {
                if self.comments.touched && !body.is_empty() {
                    self.plan.edit_comment(id, &body);
                }
            }
        }
        self.resume_unfocused(window, cx);
        self.changed(cx);
    }

    pub(super) fn delete_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        self.plan.remove_comment(id);
        self.changed(cx);
    }

    fn resolve_comment(&mut self, id: &str, resolved: bool, cx: &mut Context<Self>) {
        self.plan.set_resolved(id, resolved);
        self.changed(cx);
    }

    /// コメントか返信の1件。`done` は、解決済みのまとまりの中
    fn render_comment(&self, c: &raid_room_core::Comment, is_reply: bool, done: bool, mode: &CommentMode, cx: &mut Context<Self>) -> Div {
        // 書き直している・返信しているコメントを枠で示す
        let active = *mode == CommentMode::Edit(c.id.clone()) || *mode == CommentMode::Reply(c.id.clone());
        let btn = |kind: &str, icon: Ic, tip: &'static str| {
            Button::new(ElementId::Name(format!("{kind}-{}", c.id).into())).xsmall().ghost().icon(icon).tooltip(tip)
        };
        let (removed, has_replies) = (c.is_removed(), self.plan.replies_to(&c.id).next().is_some());
        let (edit_id, del_id, reply_id, done_id) = (c.id.clone(), c.id.clone(), c.id.clone(), c.id.clone());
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
                        .child(
                            div()
                                .when(removed, |d| d.text_color(text_faint()))
                                .when(!removed && done, |d| d.text_color(text_dim()))
                                .child(c.body.clone()),
                        )
                        .when(!removed, |d| d.child(div().text_xs().text_color(text_faint()).child(c.author.clone()))),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_start()
                        .when(!is_reply && c.target == CommentTarget::Plan, |d| {
                            let (kind, icon, tip) = if done {
                                ("reopen", Ic::RotateCcw, "未解決に戻す")
                            } else {
                                ("resolve", Ic::CircleCheck, "解決済みにする")
                            };
                            d.child(
                                btn(kind, icon, tip).on_click(cx.listener(move |this, _, _, cx| this.resolve_comment(&done_id, !done, cx))),
                            )
                        })
                        .when(!is_reply, |d| {
                            d.child(btn("reply", Ic::Reply, "返信").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.start_comment(CommentMode::Reply(reply_id.clone()), window, cx)
                                }),
                            ))
                        })
                        .when(!removed, |d| {
                            d.child(btn("edit", Ic::Pencil, "書き直す").on_click(
                                cx.listener(move |this, _, window, cx| this.start_comment(CommentMode::Edit(edit_id.clone()), window, cx)),
                            ))
                            .child(
                                btn("del", Ic::Trash, if has_replies { "削除（返信は残ります）" } else { "削除" })
                                    .on_click(cx.listener(move |this, _, _, cx| this.delete_comment(&del_id, cx))),
                            )
                        }),
                ),
        )
    }

    pub(super) fn render_comments(&self, target: CommentTarget, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.effective_comment_mode();
        // 解決済みにできるのは、プラン全体へのコメントだけ
        let mut threads = [(Vec::new(), 0), (Vec::new(), 0)];
        let (mut done, mut writing) = (false, false);
        for (c, is_reply) in self.plan.comment_threads(&target) {
            if !is_reply {
                done = target == CommentTarget::Plan && c.resolved;
                threads[usize::from(done)].1 += 1;
            }
            // 返信・書き直しの相手は、畳まない
            writing |= done && (mode == CommentMode::Edit(c.id.clone()) || mode == CommentMode::Reply(c.id.clone()));
            threads[usize::from(done)].0.push(self.render_comment(c, is_reply, done, &mode, cx));
        }
        let [(list, _), (resolved, resolved_n)] = threads;
        let list = div().flex().flex_col().gap_1().children(list);
        let show_resolved = self.comments.show_resolved || writing;
        let under = self.edited_under(cx);
        let asking = under.is_some();
        // 返信・書き直しのときは、何をしているかを入力欄の上に出す（×でやめる）
        let banner = match &mode {
            CommentMode::New => None,
            CommentMode::Reply(id) => {
                let to = self.plan.comments.iter().find(|c| &c.id == id);
                let who = to.map(|c| if c.is_removed() { c.body.clone() } else { c.author.clone() }).unwrap_or_default();
                Some((Ic::Reply, format!("{who} への返信")))
            }
            CommentMode::Edit(_) if asking => Some((Ic::Pencil, "上の文が直されました".to_string())),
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
                        .text_color(if asking { warn() } else { text_dim() })
                        .child(Icon::new(icon).size(px(12.0)))
                        .child(div().flex_1().min_w_0().child(text))
                        .when_some(under, |d, seen| {
                            d.child(
                                Button::new("comment-replace")
                                    .xsmall()
                                    .label("この文に置き換える")
                                    .on_click(cx.listener(move |this, _, window, cx| this.replace_comment(seen.clone(), window, cx))),
                            )
                        })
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
                            .disabled(asking)
                            .tooltip(match mode {
                                CommentMode::New => "追加（Enter）",
                                CommentMode::Reply(_) => "返信する（Enter）",
                                CommentMode::Edit(_) => "確定（Enter）",
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.submit_comment(window, cx))),
                    ),
            )
            .when(resolved_n > 0, |d| {
                let fold = Button::new("resolved-comments")
                    .xsmall()
                    .ghost()
                    .icon(if show_resolved { Ic::ChevronDown } else { Ic::ChevronRight })
                    .label(format!("解決済み {resolved_n}"))
                    .text_color(text_dim())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.comments.show_resolved = !this.comments.show_resolved;
                        cx.notify();
                    }));
                // 横に広げず、左に寄せる
                d.child(div().flex().child(fold))
            })
            .when(resolved_n > 0 && show_resolved, |d| d.child(div().flex().flex_col().gap_1().children(resolved)))
    }
}
