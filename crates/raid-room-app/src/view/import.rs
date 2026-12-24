//! FF Logs からの取り込み

use raid_room_fflogs::{Fetched, Fight, Report};

use super::fflogs_login::FfAuth;
use super::*;

/// どの戦闘を読むか選んだあとにすること
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum PickFor {
    Import(ImportMode),
    /// まとめて照合
    Night,
}

/// 読んだあと、続ける前に人に聞くこと
pub(super) enum Ask {
    /// URL だけでは戦闘が決まらなかったので、選んでもらう
    Fight { choices: raid_room_fflogs::Choices, then: PickFor },
    /// 違うボスのログらしいので、攻撃を差し替える前に確かめる
    OtherBoss { label: String, log: Box<Plan> },
}

/// アイコン付きの注意の1行
pub(super) fn warn_line(text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_xs()
        .text_color(warn())
        .child(Icon::new(Ic::TriangleAlert).size(px(13.0)))
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// 読んだ結果の知らせ
pub(super) struct Note {
    pub(super) text: String,
    /// 失ったもの。目立たせる
    pub(super) lost: Option<String>,
}

impl<T: Into<String>> From<T> for Note {
    fn from(text: T) -> Self {
        Self { text: text.into(), lost: None }
    }
}

/// 「攻撃だけ差し替え」でなくなったもの
fn lost_note(done: &raid_room_core::Replaced) -> Option<String> {
    let parts: Vec<String> = [("攻撃がなくなった割り当て", done.orphaned), ("消えたコメント", done.lost_comments)]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(what, n)| format!("{what} {n}件"))
        .collect();
    (!parts.is_empty()).then(|| format!("{}（Ctrl+Z で戻せます）", parts.join("・")))
}

impl PlannerView {
    /// ログを読み始める。つなぐ方法がまだなければ、設定を開いて None（テスト用の起動でも、通信しないので None）
    pub(super) fn begin_log(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(String, FfAuth)> {
        let url = self.url_input.read(cx).value().trim().to_string();
        // 入力の位置を欄に残さない（取り込んだあとの Ctrl+Z が、欄の文字だけを戻してしまうので）
        self.focus.focus(window, cx);
        cx.notify();
        let Some(auth) = self.fflogs_auth() else {
            self.ff_setup_open = true;
            return None;
        };
        if url.is_empty() {
            self.import_msg = Some("FF Logs のレポートの URL を貼ってください".into());
            return None;
        }
        self.import_msg = None;
        self.import_ask = None;
        if self.offline {
            return None;
        }
        self.importing = true;
        Some((url, auth))
    }

    /// 取り込む（`mode` は押したときの反映のしかた。照合ならプランは変えない）
    pub(super) fn start_import(&mut self, mode: ImportMode, window: &mut Window, cx: &mut Context<Self>) {
        let Some((url, auth)) = self.begin_log(window, cx) else { return };
        let book = self.skills.clone();
        // 照合では、プランに入れるかどうかの設定によらず、詠唱も時刻を合わせる手がかりにする
        let include_casts = self.ui.import_casts || mode == ImportMode::Compare;
        let opts = raid_room_fflogs::Options { anonymize: self.ui.import_anonymize, include_casts };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = auth.client().await?;
                    raid_room_fflogs::import_with(&client, &url, &book, &opts).await
                })
                .await;
            this.update_in(cx, |this, window, cx| this.import_done(result, mode, window, cx)).ok();
        })
        .detach();
    }

    /// 読んだ結果を反映する
    pub(super) fn import_done(
        &mut self,
        result: Result<Fetched<(Fight, Report)>, raid_room_fflogs::Error>,
        mode: ImportMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.importing = false;
        // 読めなかったときに、前の照合の結果を今の結果と見間違えないように
        self.review_log = None;
        match result {
            Ok(Fetched::Done((fight, r))) if mode == ImportMode::Compare => {
                self.set_review(fight.label(), vec![raid_room_core::Pull { plan: r.plan, downs: r.downs }], false, cx);
            }
            Ok(Fetched::Done((fight, r))) if mode == ImportMode::EventsOnly => {
                if raid_room_core::same_boss(&self.plan, &r.plan) == Some(false) {
                    self.import_ask = Some(Ask::OtherBoss { label: fight.label(), log: Box::new(r.plan) });
                } else {
                    self.swap_events(r.plan, cx);
                }
            }
            Ok(Fetched::Done((fight, r))) => {
                let summary = format!(
                    "取り込みました: {}（{}人、攻撃 {}件、軽減 {}件）",
                    fight.label(),
                    r.plan.members.len(),
                    r.plan.events.len(),
                    r.matched_casts
                );
                self.apply_import(r.plan, mode, window, cx);
                self.import_msg = Some(summary.into());
            }
            Ok(Fetched::Choose(choices)) => self.import_ask = Some(Ask::Fight { choices, then: PickFor::Import(mode) }),
            Err(e) => self.import_msg = Some(e.to_string().into()),
        }
        cx.notify();
    }

    /// 欄の URL のレポートのコード
    fn url_report(&self, cx: &App) -> Option<String> {
        raid_room_fflogs::ReportRef::parse(&self.url_input.read(cx).value()).ok().map(|r| r.code)
    }

    /// 一覧で選んだ戦闘を URL に入れて、続きをする
    fn pick_fight(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        let Some(Ask::Fight { choices, then }) = self.import_ask.take() else { return };
        let url = raid_room_fflogs::ReportRef { fight: Some(id), ..choices.report }.url();
        self.url_input.update(cx, |s, cx| s.set_value(url, window, cx));
        match then {
            PickFor::Import(mode) => self.start_import(mode, window, cx),
            PickFor::Night => self.start_night_review(window, cx),
        }
    }

    /// 戦闘の一覧。押すと、その戦闘で続きをする
    fn render_fight_pick(&self, choices: &raid_room_fflogs::Choices, then: PickFor, cx: &mut Context<Self>) -> impl IntoElement {
        let ask = match then {
            PickFor::Import(ImportMode::NewPlan) => "どの戦闘を取り込みますか",
            PickFor::Import(ImportMode::Replace) => "どの戦闘で置き換えますか",
            PickFor::Import(ImportMode::EventsOnly) => "どの戦闘の攻撃に差し替えますか",
            PickFor::Import(ImportMode::Compare) => "どの戦闘と照合しますか",
            PickFor::Night => "どのボスの戦闘と照合しますか",
        };
        let missing = choices.report.fight.map(|n| format!("このレポートに、{n}番の戦闘はありません"));
        let mut list = div().id("fight-pick").test_support().flex().flex_col().gap_0p5();
        let row = |id: u64, icon: Ic, color: Hsla, label: String, cx: &mut Context<Self>| {
            div()
                .id(ElementId::Name(format!("fight-{id}").into()))
                .test_support()
                .flex()
                .items_center()
                .gap_1p5()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(surface_hover()))
                .child(Icon::new(icon).size(px(13.0)).text_color(color))
                .child(div().text_xs().child(label))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_fight(id, window, cx)))
        };
        for b in &choices.bosses {
            list = list.child(div().pt_1().text_xs().font_weight(FontWeight::BOLD).text_color(accent()).child(b.name.clone()));
            // まとめて照合では、ボスごとに1行だけ
            if let (PickFor::Night, Some(f)) = (then, b.fights.first()) {
                list = list.child(row(f.id, Ic::Layers, text_faint(), format!("{}回の戦闘", b.pulls), cx));
                continue;
            }
            for f in &b.fights {
                let (icon, color) = if f.kill { (Ic::CircleCheck, good()) } else { (Ic::Skull, text_faint()) };
                list = list.child(row(f.id, icon, color, f.short_label(), cx));
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when_some(missing, |d, m| d.child(div().text_xs().text_color(warn()).child(m)))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(ask))
            .child(list)
    }

    /// 違うボスのログらしいときに、差し替える前に確かめる
    fn render_other_boss(&self, label: &str, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("swap-other-boss")
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(label.to_string()))
            .child(warn_line("プランと攻撃が合いません。違うボスのログかもしれません。差し替えると、合わない攻撃とコメントが消えます"))
            .child(div().flex().child(Button::new("swap-anyway").xsmall().danger().label("このまま差し替える").on_click(cx.listener(
                |this, _, window, cx| {
                    if let Some(Ask::OtherBoss { log, .. }) = this.import_ask.take() {
                        // 書きかけの欄に入力の位置が残っていても、Ctrl+Z がプランに効くように
                        this.focus.focus(window, cx);
                        this.swap_events(*log, cx);
                        cx.notify();
                    }
                },
            ))))
    }

    /// 攻撃だけをログのものに差し替え、起きたことを知らせる。
    /// 知らせは、次の編集で消える `status` ではなく取り込みの欄に出す（保存の失敗の知らせも上書きしない）
    fn swap_events(&mut self, log: Plan, cx: &mut Context<Self>) {
        // 待つ間に書いたものを、差し替える前のプランに確定する
        self.commit_inputs(cx);
        let text = format!("攻撃を差し替えました（{}件）", log.events.len());
        let done = raid_room_core::replace_events(&mut self.plan, &self.book, log);
        self.names_stale();
        self.changed(cx);
        self.import_msg = Some(Note { text, lost: lost_note(&done) });
    }

    /// 取り込んだプランを、選んだ方法で反映する
    pub(super) fn apply_import(&mut self, imported: Plan, mode: ImportMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode != ImportMode::Compare {
            // 取り込みを待つ間に書いたものは、今のプランに確定する（同じ ID が別の攻撃を指す、新しいプランに書かないように）
            self.commit_inputs(cx);
        }
        match mode {
            ImportMode::Replace => {
                self.review_log = None;
                self.plan = imported;
                self.selection = Selection::Import;
                self.lanes.clear();
                self.names_stale();
                self.changed(cx);
            }
            ImportMode::NewPlan => {
                self.open_plan(self.storage.new_plan_id(platform::now_secs()), imported, window, cx);
                self.selection = Selection::Import;
            }
            ImportMode::Compare => {
                self.set_review(imported.title.clone(), vec![raid_room_core::Pull { plan: imported, downs: Vec::new() }], false, cx)
            }
            ImportMode::EventsOnly => self.swap_events(imported, cx),
        }
    }

    pub(super) fn render_import(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_creds = self.fflogs_credentials().is_some();
        let has_auth = self.fflogs_auth().is_some();
        // 照合の結果があるときは、接続を消したあとでも結果のほうを出す
        if (!has_auth && self.review_log.is_none()) || self.ff_setup_open {
            // ログインできる版ならログインの案内、そうでなければ自分のクライアントを作る案内
            let setup = match self.fflogs_login().filter(|_| !self.ff_custom) {
                Some(login) => self.render_fflogs_login(&login, cx).into_any_element(),
                None => self.render_fflogs_setup(has_creds, cx).into_any_element(),
            };
            return div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Icon::new(Ic::CloudDownload).size(px(16.0)).text_color(accent()))
                        .child(div().text_base().font_weight(FontWeight::BOLD).child("FF Logs")),
                )
                .when(self.ff_custom && self.fflogs_login().is_some(), |d| {
                    d.child(
                        Button::new("ff-back-to-login")
                            .xsmall()
                            .ghost()
                            .icon(Ic::ChevronLeft)
                            .label("FF Logs にログインする方法に戻る")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ff_custom = false;
                                this.ff_msg = None;
                                cx.notify();
                            })),
                    )
                })
                .child(setup)
                .into_any_element();
        }
        // チェックボックスは短いラベルにして、詳しい説明はツールチップに
        let option =
            |id: &'static str, label: &'static str, tip: &'static str, checked: bool, cx: &mut Context<Self>, set: fn(&mut Self, bool)| {
                div()
                    .id(SharedString::from(format!("{id}-wrap")))
                    .child(checkbox::Checkbox::new(id).label(label).checked(checked).on_click(cx.listener(move |this, v: &bool, _, cx| {
                        set(this, *v);
                        this.save_ui(cx);
                        cx.notify();
                    })))
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(Ic::CloudDownload).size(px(16.0)).text_color(accent()))
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("FF Logs"))
                    .child(div().flex_1().text_xs().text_color(text_dim()).child("レポートの URL"))
                    .child(Button::new("ff-settings").xsmall().ghost().icon(Ic::KeyRound).tooltip("FF Logs との接続の設定").on_click(cx.listener(|this, _, _, cx| {
                        this.ff_setup_open = true;
                        this.ff_custom = false;
                        this.ff_msg = None;
                        cx.notify();
                    }))),
            )
            .child(Input::new(&self.url_input).small().prefix(Icon::new(Ic::Link).size(px(13.0)).text_color(text_faint())))
            .child(option(
                "imp-anon",
                "役割名で表示（MT/ST/H1…）",
                "キャラクター名の代わりに MT・ST・H1… の役割名を使います",
                self.ui.import_anonymize,
                cx,
                |this, v| this.ui.import_anonymize = v,
            ))
            .child(option(
                "imp-casts",
                "ギミックの詠唱も取り込む",
                "被弾のない詠唱（ギミックの名前）も、ボスの攻撃の行として取り込みます",
                self.ui.import_casts,
                cx,
                |this, v| this.ui.import_casts = v,
            ))
            .child({
                // 反映のしかた（概念なので文字で。説明はツールチップ）
                let modes = [
                    (ImportMode::NewPlan, "新しいプラン", "新しいプランとして開きます（今のプランはそのまま残ります）"),
                    (ImportMode::Replace, "置き換え", "今のプランを、取り込んだ内容で置き換えます"),
                    (ImportMode::EventsOnly, "攻撃だけ差し替え", "攻撃のタイムラインだけ差し替えます（メンバーと割り当ては残ります。同じ名前で時刻が近い攻撃へのコメントも残ります）"),
                ];
                let mut group = ButtonGroup::new("imp-mode").small();
                for (m, label, tip) in modes {
                    group = group.child(
                        Button::new(SharedString::from(format!("imp-mode-{m:?}")))
                            .label(label)
                            .tooltip(tip)
                            .when(self.import_mode == m, |b| b.primary()),
                    );
                }
                group.on_click(cx.listener(move |this, sel: &Vec<usize>, _, cx| {
                    if let Some(&i) = sel.first() {
                        this.import_mode = modes[i].0;
                        cx.notify();
                    }
                }))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        // 置き換わる方式では、押すボタン自体を赤くして文字でも伝える
                        Button::new("do-import")
                            .small()
                            .when(self.import_mode == ImportMode::NewPlan, |b| b.primary())
                            .when(matches!(self.import_mode, ImportMode::Replace | ImportMode::EventsOnly), |b| b.danger())
                            .icon(Ic::CloudDownload)
                            .label(match self.import_mode {
                                ImportMode::NewPlan => "取り込む",
                                ImportMode::Replace => "置き換えて取り込む",
                                ImportMode::EventsOnly => "攻撃を差し替える",
                                ImportMode::Compare => "照合する",
                            })
                            .loading(self.importing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.importing {
                                    this.start_import(this.import_mode, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("do-compare")
                            .small()
                            .ghost()
                            .icon(Ic::ListChecks)
                            .label("ログと照合")
                            .tooltip("プランは変えずに、練習のログで使わなかった・早すぎた・遅すぎた軽減を一覧にします")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.importing {
                                    this.start_import(ImportMode::Compare, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("do-night")
                            .small()
                            .ghost()
                            .icon(Ic::Layers)
                            .label("まとめて照合")
                            .tooltip("プランは変えずに、レポートの中の同じボスの戦闘すべてと照合して、何度もずれた軽減を多い順に並べます。結果はこの PC に残り、次の練習日の照合で比べられます")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.importing {
                                    this.start_night_review(window, cx);
                                }
                            })),
                    )
                    // データが置き換わるときだけ、文字で警告する（ボタンの下に折り返す）
                    .when_some(
                        match self.import_mode {
                            ImportMode::NewPlan | ImportMode::Compare => None,
                            ImportMode::Replace => Some("今のプランは置き換わります（Ctrl+Z で戻せます）"),
                            ImportMode::EventsOnly => Some("なくなった攻撃のコメントは消えます"),
                        },
                        |d, warning| {
                            d.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(text_dim())
                                    .child(Icon::new(Ic::TriangleAlert).size(px(12.0)).text_color(warn()))
                                    .child(div().flex_1().min_w_0().child(warning)),
                            )
                        },
                    ),
            )
            .when_some(self.import_msg.as_ref(), |d, note| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_xs()
                        .child(note.text.clone())
                        .when_some(note.lost.clone(), |d, lost| d.child(warn_line(lost))),
                )
            })
            // URL を貼り替えたら、前のレポートの一覧は出さない
            .when_some(self.import_ask.as_ref(), |d, ask| match ask {
                Ask::Fight { choices, then } if self.url_report(cx).as_ref() == Some(&choices.report.code) => {
                    d.child(self.render_fight_pick(choices, *then, cx))
                }
                Ask::Fight { .. } => d,
                Ask::OtherBoss { label, .. } => d.child(self.render_other_boss(label, cx)),
            })
            .when_some(self.review_log.as_ref(), |d, log| d.child(self.render_review_log(log, cx)))
            .into_any_element()
    }
}
