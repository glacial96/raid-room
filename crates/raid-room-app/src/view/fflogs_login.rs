//! FF Logs とつなぐ（ログイン、自分の API クライアントの設定）

use super::*;

/// 取り込みに使う FF Logs の認証
#[derive(Clone)]
pub(super) enum FfAuth {
    /// ログインした人の権限
    User(std::sync::Arc<raid_room_fflogs::login::UserLogin>),
    /// 自分で作ったクライアントの ID と Secret
    Creds(String, String),
}

impl FfAuth {
    pub(super) async fn client(self) -> Result<raid_room_fflogs::Client, raid_room_fflogs::Error> {
        match self {
            FfAuth::User(login) => Ok(raid_room_fflogs::Client::with_user_token(platform::http(), login.access_token().await?)),
            FfAuth::Creds(id, secret) => raid_room_fflogs::Client::connect(platform::http(), &id, &secret).await,
        }
    }
}

impl PlannerView {
    /// FF Logs の認証情報（テスト用の起動では、環境変数を読まない）
    pub(super) fn fflogs_credentials(&self) -> Option<(String, String)> {
        if self.offline { None } else { platform::fflogs_env_credentials() }.or_else(|| self.storage.fflogs_credentials())
    }

    /// FF Logs へのログイン（アプリにクライアント ID が入っている版だけ。テスト用の起動では使わない）
    pub(super) fn fflogs_login(&self) -> Option<std::sync::Arc<raid_room_fflogs::login::UserLogin>> {
        if self.offline { None } else { platform::fflogs_login() }
    }

    /// 取り込みに使う認証。ログインしていればそれを、なければ自分のクライアント（ID と Secret）
    pub(super) fn fflogs_auth(&self) -> Option<FfAuth> {
        if let Some(l) = self.fflogs_login().filter(|l| l.is_logged_in()) {
            return Some(FfAuth::User(l));
        }
        self.fflogs_credentials().map(|(id, secret)| FfAuth::Creds(id, secret))
    }

    /// 接続の設定を閉じる。直前の回の画面では、軽減表に取り込むパネルは出さずに閉じる
    fn close_fflogs_setup(&mut self) {
        self.ff_setup_open = false;
        if self.mode == Mode::Live {
            self.selection = Selection::None;
        }
    }

    /// FF Logs とつながったあと。直前の回の画面から来たのなら、続けて最新の回を取る
    pub(super) fn fflogs_connected(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.close_fflogs_setup();
        if self.mode == Mode::Live {
            self.fetch_live(cx);
        } else {
            self.import_msg = Some(msg.into());
        }
    }

    /// 「FF Logs でログイン」: ブラウザを開いて、戻ってくるのを待つ
    pub(super) fn fflogs_login_start(&mut self, cx: &mut Context<Self>) {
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
            let result =
                cx.background_executor().spawn(async move { login.finish_login(pending, std::time::Duration::from_secs(300)).await }).await;
            this.update(cx, |this, cx| {
                this.ff_login_busy = false;
                match result {
                    Ok(()) => {
                        this.fflogs_connected("FF Logs にログインしました。レポートの URL を貼って取り込めます", cx);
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
    pub(super) fn render_fflogs_login(&self, login: &raid_room_fflogs::login::UserLogin, cx: &mut Context<Self>) -> impl IntoElement {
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
                            this.close_fflogs_setup();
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
    pub(super) fn save_fflogs_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            let result = cx
                .background_executor()
                .spawn(async move { raid_room_fflogs::Client::connect(platform::http(), &id2, &secret2).await.map(|_| ()) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.ff_checking = false;
                match result {
                    Ok(()) => match this.storage.save_fflogs_credentials(&id, &secret) {
                        Ok(()) => {
                            this.ff_secret_input.update(cx, |s, cx| s.set_value("", window, cx));
                            this.fflogs_connected("FF Logs とつながりました。レポートの URL を貼って取り込めます", cx);
                        }
                        Err(e) => this.ff_msg = Some(e),
                    },
                    Err(raid_room_fflogs::Error::Auth(_)) => {
                        this.ff_msg = Some(
                            "つながりませんでした。Client ID と Client Secret が正しいか（前後に余分な文字がないか）確かめてください"
                                .into(),
                        )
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
    pub(super) fn render_fflogs_setup(&self, has_creds: bool, cx: &mut Context<Self>) -> impl IntoElement {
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
                .child(div().flex_none().w(px(96.0)).text_color(text_dim()).child(label))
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
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(if has_creds {
                        "FF Logs とつながっています"
                    } else {
                        "FF Logs とつなぐ（最初に1回だけ）"
                    }))
                    .when(has_creds, |d| {
                        d.child(Button::new("ff-setup-close").xsmall().ghost().icon(Ic::X).tooltip("閉じる").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.close_fflogs_setup();
                                cx.notify();
                            },
                        )))
                    }),
            )
            .child(div().text_xs().text_color(text_dim()).child(if has_creds {
                "別のクライアントに替えるときだけ、下の手順でつなぎ直します。"
            } else {
                "FF Logs で自分用の「API クライアント」を作り、ID と Secret を貼ります。無料で、2〜3分です。"
            }))
            .child(step("1", "クライアントのページを開いて、ログインする"))
            .child(
                indent()
                    .child(
                        Button::new("ff-open-clients")
                            .small()
                            .icon(Ic::ExternalLink)
                            .label("ページを開く")
                            .on_click(cx.listener(|_, _, _, cx| cx.open_url(CLIENTS_URL))),
                    )
                    .child(div().text_xs().text_color(text_dim()).child("アカウントは無料で作れます")),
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
                            .child(div().flex_none().w(px(96.0)).text_color(text_dim()).child("Redirect URLs"))
                            .child(div().font_family("monospace").child(REDIRECT))
                            .child(
                                Button::new("ff-copy-redirect")
                                    .xsmall()
                                    .ghost()
                                    .icon(if self.ff_copied { Ic::Check } else { Ic::Copy })
                                    .tooltip("コピー")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(REDIRECT.to_string()));
                                        this.ff_copied = true;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(field("Public Client", "チェックしない")),
            )
            .child(step("3", "できた Client ID と Client Secret を貼る"))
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
                                d.child(Button::new("ff-forget").small().ghost().icon(Ic::Trash).label("保存した接続を消す").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.storage.delete_fflogs_credentials();
                                        this.ff_msg = None;
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
                    .when_some(self.ff_msg.clone(), |d, m| d.child(div().text_xs().text_color(warn()).child(m))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(text_dim())
                    .child("ID と Secret はこのパソコンにだけ保存し、FF Logs からログを読むときにしか使いません。"),
            )
    }
}
