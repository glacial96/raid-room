//! FF Logs からの取り込み

use super::*;

/// 取り込みに使う FF Logs の認証
enum FfAuth {
    /// ログインした人の権限
    User(std::sync::Arc<raid_room_fflogs::login::UserLogin>),
    /// 自分で作ったクライアントの ID と Secret
    Creds(String, String),
}

impl FfAuth {
    async fn client(self) -> Result<raid_room_fflogs::Client, raid_room_fflogs::Error> {
        match self {
            FfAuth::User(login) => Ok(raid_room_fflogs::Client::with_user_token(storage::http(), login.access_token().await?)),
            FfAuth::Creds(id, secret) => raid_room_fflogs::Client::connect(storage::http(), &id, &secret).await,
        }
    }
}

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

    /// URL の戦闘と同じボスの、レポートの中の全部の戦闘と照合する（1晩の練習の振り返り）
    pub(super) fn start_night_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().trim().to_string();
        let Some(auth) = self.fflogs_auth() else {
            self.ff_setup_open = true;
            cx.notify();
            return;
        };
        let book = self.skills.clone();
        let opts = raid_room_fflogs::Options { anonymize: self.import_anonymize, include_casts: false };
        self.importing = true;
        self.import_msg = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { raid_room_fflogs::pulls_with(&auth.client().await?, &url, &book, &opts).await })
                .await;
            this.update_in(cx, |this, _, cx| {
                this.importing = false;
                match result {
                    Ok(pulls) => this.set_review(pulls, true, cx),
                    Err(e) => this.import_msg = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 照合するログを入れて、結果を出す（プランは変えない）。`night`: 1晩ぶんをまとめる
    pub(super) fn set_review(&mut self, pulls: Vec<raid_room_core::Pull>, night: bool, cx: &mut Context<Self>) {
        // ログとプランでパッチが違うと、スキルの ID が違って照合できないものがある
        let log_patch = pulls.first().and_then(|p| self.skills.for_plan(&p.plan)).map(|b| b.game_version.clone());
        let plan_patch = self.plan_patch();
        if let Some(lp) = log_patch.filter(|lp| *lp != plan_patch) {
            self.status = format!("ログはパッチ {lp}、プランはパッチ {plan_patch} です。パッチで変わったスキルは照合できません").into();
        }
        let result = if night { ReviewResult::Night(Default::default()) } else { ReviewResult::One(Default::default()) };
        self.review_log = Some(ReviewLog { pulls, result });
        self.refresh_review();
        cx.notify();
    }

    /// 照合の結果を、今のプランで計算し直す
    pub(super) fn refresh_review(&mut self) {
        let Some(log) = &mut self.review_log else { return };
        log.result = match &log.result {
            ReviewResult::Night(_) => ReviewResult::Night(raid_room_core::summarize_practice(&self.plan, &log.pulls)),
            ReviewResult::One(_) => ReviewResult::One(log.pulls.first().map(|p| raid_room_core::compare_pull(&self.plan, p)).unwrap_or_default()),
        };
    }

    /// 取り込んだプランを、選んだ方法で反映する
    pub(super) fn apply_import(&mut self, imported: Plan, mode: ImportMode, window: &mut Window, cx: &mut Context<Self>) {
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
                self.open_plan(storage::new_plan_id(), imported, window, cx);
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

    /// FF Logs の認証情報（テスト用の起動では読まない）
    fn fflogs_credentials(&self) -> Option<(String, String)> {
        if self.offline { None } else { storage::fflogs_credentials() }
    }

    /// FF Logs へのログイン（アプリにクライアント ID が入っている版だけ。テスト用の起動では使わない）
    fn fflogs_login(&self) -> Option<std::sync::Arc<raid_room_fflogs::login::UserLogin>> {
        if self.offline { None } else { storage::fflogs_login() }
    }

    /// 取り込みに使う認証。ログインしていればそれを、なければ自分のクライアント（ID と Secret）
    fn fflogs_auth(&self) -> Option<FfAuth> {
        if let Some(l) = self.fflogs_login().filter(|l| l.is_logged_in()) {
            return Some(FfAuth::User(l));
        }
        self.fflogs_credentials().map(|(id, secret)| FfAuth::Creds(id, secret))
    }

    /// 「FF Logs でログイン」: ブラウザを開いて、戻ってくるのを待つ
    fn fflogs_login_start(&mut self, cx: &mut Context<Self>) {
        let Some(login) = self.fflogs_login() else { return };
        let pending = match login.start_login() {
            Ok(p) => p,
            Err(e) => {
                self.ff_msg = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        cx.open_url(&pending.url);
        self.ff_login_busy = true;
        self.ff_msg = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { login.finish_login(pending, std::time::Duration::from_secs(300)).await })
                .await;
            this.update(cx, |this, cx| {
                this.ff_login_busy = false;
                match result {
                    Ok(()) => {
                        this.ff_setup_open = false;
                        this.import_msg = Some("FF Logs にログインしました。レポートの URL を貼って取り込めます".into());
                    }
                    Err(e) => this.ff_msg = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// FF Logs にログインする案内（アプリにクライアント ID が入っている版）
    fn render_fflogs_login(&self, login: &raid_room_fflogs::login::UserLogin, cx: &mut Context<Self>) -> impl IntoElement {
        let logged_in = login.is_logged_in();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_lg()
            .bg(surface())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(Ic::LogIn).size(px(15.0)).text_color(accent()))
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(if logged_in { "FF Logs にログイン中" } else { "FF Logs にログイン" }))
                    .when(logged_in, |d| {
                        d.child(Button::new("ff-setup-close").xsmall().ghost().icon(Ic::X).tooltip("閉じる").on_click(cx.listener(|this, _, _, cx| {
                            this.ff_setup_open = false;
                            cx.notify();
                        })))
                    }),
            )
            .when(!logged_in, |d| {
                d.child(div().text_xs().text_color(text_dim()).child(
                    "ログを読むために、最初に一度だけ FF Logs にログインします。ブラウザが開くので、ふだんの FF Logs のアカウントでログインして許可してください。自分が見られる非公開のレポートも読めるようになります。",
                ))
                .child(
                    Button::new("ff-login")
                        .primary()
                        .icon(Ic::LogIn)
                        .label("FF Logs でログイン")
                        .loading(self.ff_login_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.ff_login_busy {
                                this.fflogs_login_start(cx);
                            }
                        })),
                )
                .when(self.ff_login_busy, |d| d.child(div().text_xs().text_color(text_dim()).child("開いたブラウザで FF Logs にログインしてください")))
            })
            .when(logged_in, |d| {
                d.child(
                    Button::new("ff-logout")
                        .small()
                        .ghost()
                        .icon(Ic::LogOut)
                        .label("ログアウト")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(l) = this.fflogs_login() {
                                l.logout();
                            }
                            this.ff_msg = Some("ログアウトしました".into());
                            cx.notify();
                        })),
                )
            })
            .when_some(self.ff_msg.clone(), |d, m| d.child(div().text_xs().text_color(text_dim()).child(m)))
            .child(
                Button::new("ff-custom")
                    .xsmall()
                    .ghost()
                    .label("自分の API クライアントを使う（詳しい人向け）")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ff_custom = true;
                        this.ff_msg = None;
                        cx.notify();
                    })),
            )
    }

    /// 入力された Client ID / Secret で FF Logs につながるか確かめて、つながれば保存する
    fn save_fflogs_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.ff_id_input.read(cx).value().trim().to_string();
        let secret = self.ff_secret_input.read(cx).value().trim().to_string();
        if id.is_empty() || secret.is_empty() {
            self.ff_msg = Some("Client ID と Client Secret の両方を貼ってください".into());
            cx.notify();
            return;
        }
        self.ff_checking = true;
        self.ff_msg = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (id2, secret2) = (id.clone(), secret.clone());
            let result = cx.background_executor().spawn(async move { raid_room_fflogs::Client::connect(storage::http(), &id2, &secret2).await.map(|_| ()) }).await;
            this.update_in(cx, |this, window, cx| {
                this.ff_checking = false;
                match result {
                    Ok(()) => match storage::save_fflogs_credentials(&id, &secret) {
                        Ok(()) => {
                            this.ff_setup_open = false;
                            this.ff_secret_input.update(cx, |s, cx| s.set_value("", window, cx));
                            this.import_msg = Some("FF Logs とつながりました。レポートの URL を貼って取り込めます".into());
                        }
                        Err(e) => this.ff_msg = Some(e),
                    },
                    Err(raid_room_fflogs::Error::Auth(_)) => {
                        this.ff_msg = Some("つながりませんでした。Client ID と Client Secret が正しいか（前後に余分な文字がないか）確かめてください".into())
                    }
                    Err(e) => this.ff_msg = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// FF Logs とつなぐための案内（最初の1回だけ）
    fn render_fflogs_setup(&self, has_creds: bool, cx: &mut Context<Self>) -> impl IntoElement {
        const CLIENTS_URL: &str = "https://www.fflogs.com/api/clients/";
        const REDIRECT: &str = "http://localhost";
        let step = |n: &'static str, title: &'static str| {
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .size(px(18.0))
                        .rounded_full()
                        .bg(accent().opacity(0.2))
                        .text_color(accent())
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(n),
                )
                .child(div().flex_1().min_w_0().text_sm().child(title))
        };
        let field = |label: &'static str, value: &'static str| {
            div()
                .flex()
                .gap_2()
                .text_xs()
                .child(div().flex_none().w(px(96.0)).text_color(text_faint()).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let indent = || div().pl(px(26.0)).flex().flex_col().gap_1();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_lg()
            .bg(surface())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(Ic::KeyRound).size(px(15.0)).text_color(accent()))
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(if has_creds { "FF Logs との接続" } else { "FF Logs とつなぐ（最初に1回だけ）" }))
                    .when(has_creds, |d| {
                        d.child(Button::new("ff-setup-close").xsmall().ghost().icon(Ic::X).tooltip("閉じる").on_click(cx.listener(|this, _, _, cx| {
                            this.ff_setup_open = false;
                            cx.notify();
                        })))
                    }),
            )
            .child(div().text_xs().text_color(text_dim()).child(
                "ログを読むには、FF Logs で自分用の「API クライアント」を作り、その ID と Secret をここに貼ります。無料で、2〜3分で終わります。",
            ))
            .child(step("1", "FF Logs にログインして、クライアントのページを開く"))
            .child(
                indent()
                    .child(
                        Button::new("ff-open-clients")
                            .small()
                            .icon(Ic::ExternalLink)
                            .label("ページを開く")
                            .on_click(cx.listener(|_, _, _, cx| cx.open_url(CLIENTS_URL))),
                    )
                    .child(div().text_xs().text_color(text_faint()).child("ログインを求められたら、ふだんの FF Logs のアカウントで。アカウントがなければ、そこで無料で作れます")),
            )
            .child(step("2", "「Create Client」を押して、次のとおり入れて「Create」"))
            .child(
                indent()
                    .child(field("Client Name", "なんでもよい（例: 軽減表）"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().flex_none().w(px(96.0)).text_color(text_faint()).child("Redirect URLs"))
                            .child(div().font_family("monospace").child(REDIRECT))
                            .child(Button::new("ff-copy-redirect").xsmall().ghost().icon(Ic::Copy).tooltip("コピー").on_click(cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(REDIRECT.to_string()));
                                this.ff_msg = Some(format!("{REDIRECT} をコピーしました"));
                                cx.notify();
                            }))),
                    )
                    .child(field("Public Client", "チェックしない")),
            )
            .child(step("3", "できたクライアントの「Client ID」と「Client Secret」をコピーして、ここに貼る"))
            .child(
                indent()
                    .child(Input::new(&self.ff_id_input).small())
                    .child(Input::new(&self.ff_secret_input).small().mask_toggle())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("ff-save")
                                    .small()
                                    .primary()
                                    .icon(Ic::Check)
                                    .label("つないで保存")
                                    .loading(self.ff_checking)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if !this.ff_checking {
                                            this.save_fflogs_setup(window, cx);
                                        }
                                    })),
                            )
                            .when(has_creds, |d| {
                                d.child(
                                    Button::new("ff-forget")
                                        .small()
                                        .ghost()
                                        .icon(Ic::Trash)
                                        .label("保存した接続を消す")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            storage::delete_fflogs_credentials();
                                            this.ff_msg = Some("消しました".into());
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .when_some(self.ff_msg.clone(), |d, m| d.child(div().text_xs().text_color(text_dim()).child(m))),
            )
            .child(div().text_xs().text_color(text_faint()).child("ID と Secret はこのパソコンにだけ保存し、FF Logs からログを読むときにしか使いません。"))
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
        let option = |id: &'static str, label: &'static str, tip: &'static str, checked: bool, cx: &mut Context<Self>, set: fn(&mut Self, bool)| {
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
                            .tooltip("プランは変えずに、レポートの中の同じボスの戦闘すべてと照合して、何度もずれた軽減を多い順に並べます")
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

    /// 照合できなかったメンバー（ログに同じジョブの人がいない）は、黙って飛ばさずに先に出す。だれも照合できなければ、その知らせを Err で返す
    fn review_head(&self, unmatched: &[String]) -> Result<Div, AnyElement> {
        let head = div().flex().flex_col().gap_1();
        if unmatched.len() == self.plan.members.len() {
            return Err(head
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_sm()
                        .text_color(warn())
                        .child(Icon::new(Ic::TriangleAlert).size(px(15.0)))
                        .child("照合できませんでした（同じジョブのメンバーがログにいません）"),
                )
                .into_any_element());
        }
        if unmatched.is_empty() {
            return Ok(head);
        }
        let names: Vec<String> =
            unmatched.iter().filter_map(|id| self.plan.member(id)).map(|m| format!("{}（{}）", m.name, m.job_label())).collect();
        Ok(head.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(warn())
                .child(Icon::new(Ic::TriangleAlert).size(px(12.0)))
                .child(div().flex_1().min_w_0().child(format!("ログにいない: {}", names.join("、")))),
        ))
    }

    /// 照合の結果の1行（印・時刻・だれが・何を・どうずれたか）。押すとその時刻へスクロールする
    #[allow(clippy::too_many_arguments)]
    fn review_row(&self, id: String, icon: Ic, color: Hsla, t: f32, member: &raid_room_core::Member, skill: &Skill, label: String, tip: String, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(ElementId::Name(id.into()))
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .child(Icon::new(icon).size(px(14.0)).text_color(color))
            .child(div().w(px(50.0)).flex_none().text_right().text_xs().child(format_time(t)))
            .child(
                div()
                    .w(px(56.0))
                    .flex_none()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(member_color(member))
                    .child(member.name.clone()),
            )
            .child(self.icon(skill, 20.0))
            .child(div().flex_1().min_w_0().text_xs().child(skill.name.clone()))
            .child(div().flex_none().text_xs().text_color(color).child(label))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            // 一覧を残したまま見られるよう、選択は変えずにその時刻へスクロールするだけ
            .on_click(cx.listener(move |this, _, _, cx| {
                this.scroll_to_time(t);
                cx.notify();
            }))
    }

    /// ずれがなかったとき
    fn review_all_good(text: String) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_sm()
            .text_color(good())
            .child(Icon::new(Ic::CircleCheck).size(px(16.0)))
            .child(text)
    }

    /// 1つの戦闘との照合の結果
    fn render_review(&self, review: &raid_room_core::Review, cx: &mut Context<Self>) -> AnyElement {
        use raid_room_core::DeviationKind;
        let mut head = match self.review_head(&review.unmatched_members) {
            Ok(h) => h,
            Err(e) => return e,
        };
        if let Some(u) = review.until {
            head = head.child(div().text_xs().text_color(text_faint()).child(format!("ログの終わり {} まで照合", format_time(u))));
        }
        if review.deviations.is_empty() {
            return head.child(Self::review_all_good(format!("すべて予定どおり（{}秒以内）", raid_room_core::ON_TIME_SEC))).into_any_element();
        }
        let mut list = div().flex().flex_col().gap_0p5();
        for (i, d) in review.deviations.iter().enumerate() {
            let (Some(skill), Some(member)) = (self.book.get(&d.skill_id), self.plan.member(&d.member_id)) else { continue };
            let (icon, color, label, tip) = match d.kind {
                DeviationKind::Missing => (Ic::CircleX, danger(), "未使用".to_string(), "予定していたが、使われなかった"),
                DeviationKind::Early(s) => (Ic::Clock, warn(), format!("{s:.1}秒早い"), "予定より早く使った"),
                DeviationKind::Late(s) => (Ic::Clock, warn(), format!("{s:.1}秒遅い"), "予定より遅く使った"),
                DeviationKind::Extra => (Ic::Plus, text_dim(), "予定外".to_string(), "予定にない使用"),
                DeviationKind::Down => (Ic::Skull, text_dim(), "倒れていた".to_string(), "倒れていて使えなかった"),
            };
            let t = d.planned.or(d.actual).unwrap_or(0.0);
            list = list.child(self.review_row(format!("rev-{i}"), icon, color, t, member, skill, label, tip.to_string(), cx));
        }
        head.child(list).into_any_element()
    }

    /// 1晩の練習をまとめた照合の結果。何度もずれた軽減を、ずれた回数の多い順に
    fn render_night(&self, summary: &raid_room_core::PracticeSummary, cx: &mut Context<Self>) -> AnyElement {
        let head = match self.review_head(&summary.unmatched_members) {
            Ok(h) => h,
            Err(e) => return e,
        };
        let deepest = summary.deepest.map(|t| format!("（最長 {}）", format_time(t))).unwrap_or_default();
        let head = head.child(div().text_xs().text_color(text_faint()).child(format!("{}回の戦闘と照合{deepest}。ずれた回数 / そこまで進んだ回数", summary.pulls)));
        if summary.habits.is_empty() {
            return head.child(Self::review_all_good("2回以上ずれた軽減はありません".into())).into_any_element();
        }
        let mut list = div().flex().flex_col().gap_0p5();
        for (i, h) in summary.habits.iter().enumerate() {
            let (Some(skill), Some(member)) = (self.book.get(&h.skill_id), self.plan.member(&h.member_id)) else { continue };
            // 半分以上でずれたものは赤、それ以外は黄色
            let color = if h.off() * 2 >= h.reached { danger() } else { warn() };
            let icon = if h.missing * 2 >= h.off() { Ic::CircleX } else { Ic::Clock };
            list = list.child(self.review_row(
                format!("habit-{i}"),
                icon,
                color,
                h.time,
                member,
                skill,
                format!("{} / {}", h.off(), h.reached),
                habit_detail(h),
                cx,
            ));
        }
        head.child(list).into_any_element()
    }
}

/// ずれ方の内訳（「未使用 3回・遅い 2回（およそ 4.1秒）・倒れていた 1回」）
fn habit_detail(h: &raid_room_core::Habit) -> String {
    let around = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let mut parts = Vec::new();
    if h.missing > 0 {
        parts.push(format!("未使用 {}回", h.missing));
    }
    if !h.early.is_empty() {
        parts.push(format!("早い {}回（平均 {:.1}秒）", h.early.len(), around(&h.early)));
    }
    if !h.late.is_empty() {
        parts.push(format!("遅い {}回（平均 {:.1}秒）", h.late.len(), around(&h.late)));
    }
    if h.down > 0 {
        parts.push(format!("ほかに、倒れていた {}回", h.down));
    }
    parts.join("・")
}
