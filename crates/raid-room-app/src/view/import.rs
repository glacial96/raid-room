//! FF Logs からの取り込み

use super::*;

impl PlannerView {
    /// 取り込む（`mode` は押したときの反映のしかた。照合ならプランは変えない）
    pub(super) fn start_import(&mut self, mode: ImportMode, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().trim().to_string();
        let Some(auth) = self.fflogs_auth() else {
            self.ff_setup_open = true;
            cx.notify();
            return;
        };
        let book = self.skills.clone();
        let opts = raid_room_fflogs::Options { anonymize: self.import_anonymize, include_casts: self.import_casts };
        self.importing = true;
        self.import_msg = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = auth.client().await?;
                    raid_room_fflogs::import_with(&client, &url, &book, &opts).await
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.importing = false;
                match result {
                    Ok(r) => {
                        let summary = format!(
                            "{}（{}人、攻撃 {}件、軽減 {}件）",
                            if mode == ImportMode::Compare { "ログを読みました" } else { "取り込みました" },
                            r.plan.members.len(),
                            r.plan.events.len(),
                            r.matched_casts
                        );
                        if mode == ImportMode::Compare {
                            this.set_review(vec![raid_room_core::Pull { plan: r.plan, downs: r.downs }], false, cx);
                        } else {
                            this.apply_import(r.plan, mode, window, cx);
                        }
                        this.import_msg = Some(summary);
                        cx.notify();
                    }
                    Err(e) => {
                        this.import_msg = Some(e.to_string());
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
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
            ImportMode::Compare => self.set_review(vec![raid_room_core::Pull { plan: imported, downs: Vec::new() }], false, cx),
            ImportMode::EventsOnly => {
                self.review_log = None;
                let (moved, orphaned) = raid_room_core::replace_events(&mut self.plan, &self.book, imported);
                self.names_stale();
                self.changed(cx);
                if moved + orphaned > 0 {
                    self.status = if orphaned > 0 {
                        format!("割り当て {moved}件を攻撃に合わせて動かしました。{orphaned}件は対応する攻撃がなく、そのままです")
                    } else {
                        format!("割り当て {moved}件を攻撃に合わせて動かしました")
                    }
                    .into();
                }
            }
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
                self.import_anonymize,
                cx,
                |this, v| this.import_anonymize = v,
            ))
            .child(option(
                "imp-casts",
                "ギミックの詠唱も取り込む",
                "被弾のない詠唱（ギミックの名前）も、ボスの攻撃の行として取り込みます",
                self.import_casts,
                cx,
                |this, v| this.import_casts = v,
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
                            ImportMode::EventsOnly => Some("攻撃の行は置き換わります（Ctrl+Z で戻せます）"),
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
            .when_some(self.import_msg.clone(), |d, m| d.child(div().text_xs().child(m)))
            .when_some(self.review_log.as_ref(), |d, log| match &log.result {
                ReviewResult::One(r) => d.child(self.render_review(r, cx)),
                ReviewResult::Night(s) => d.child(self.render_night(s, cx)),
            })
            .into_any_element()
    }
}
