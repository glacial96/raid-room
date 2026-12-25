//! FF Logs とつなぐ（自分で作ったクライアントの ID でログインする）

use std::sync::Arc;

use raid_room_fflogs::login::{REDIRECT_URI, UserLogin};

use super::*;

/// 取り込みに使う FF Logs の認証
#[derive(Clone)]
pub(super) enum FfAuth {
    /// ログインした人の権限
    User(Arc<UserLogin>),
    /// 環境変数の ID と Secret（開発用。公開のレポートだけ読める）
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

/// ブラウザでのログインを待っているあいだ
pub(super) struct LoginWait {
    cancel: platform::LoginCancel,
    _task: Task<()>,
}

impl PlannerView {
    /// 取り込みに使う認証。ログインしていればそれを使う（テスト用の起動では、環境変数を読まない）
    pub(super) fn fflogs_auth(&self) -> Option<FfAuth> {
        if let Some(l) = self.ff_login.clone().filter(|l| l.is_logged_in()) {
            return Some(FfAuth::User(l));
        }
        if self.offline {
            return None;
        }
        platform::fflogs_env_credentials().map(|(id, secret)| FfAuth::Creds(id, secret))
    }

    /// 接続の設定を閉じる。振り返りとログの画面では、軽減表に取り込むパネルは出さずに閉じる
    fn close_fflogs_setup(&mut self) {
        self.ff_setup_open = false;
        if self.mode.shows_log() {
            self.selection = Selection::None;
        }
    }

    /// FF Logs にログインしたあと。振り返りかログの画面から来たのなら、続けて最新の回を取る
    pub(super) fn fflogs_connected(&mut self, cx: &mut Context<Self>) {
        self.close_fflogs_setup();
        if self.mode.shows_log() {
            self.fetch_live(self.mode != Mode::Log, cx);
        } else {
            self.import_msg = Some("FF Logs にログインしました。レポートの URL を貼って取り込めます".into());
        }
    }

    /// ログを読めなかったときの文。ログインが切れていたら、ログインの案内を開く
    pub(super) fn fflogs_failed(&mut self, e: &raid_room_fflogs::Error) -> String {
        let msg = e.to_string();
        if matches!(e, raid_room_fflogs::Error::Auth(_)) {
            if let Some(l) = &self.ff_login {
                l.logout();
            }
            self.ff_msg = Some(msg.clone());
            self.ff_setup_open = true;
            self.selection = Selection::Import;
        }
        msg
    }

    /// 「FF Logs でログイン」: 貼った ID でブラウザを開いて、戻ってくるのを待つ
    pub(super) fn fflogs_login_start(&mut self, cx: &mut Context<Self>) {
        if self.ff_wait.is_some() {
            return;
        }
        cx.notify();
        let id = self.ff_id_input.read(cx).value().trim().to_string();
        if id.is_empty() {
            self.ff_msg = Some("Client ID を貼ってください".into());
            return;
        }
        // Redirect URLs の値などを貼ったまま進むと、ブラウザでしか間違いが分からない
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            self.ff_msg = Some("Client ID ではないようです。英数字とハイフンだけの値を貼ってください".into());
            return;
        }
        let login = platform::fflogs_login(&id);
        let pending = match login.start_login() {
            Ok(p) => p,
            Err(e) => {
                self.ff_msg = Some(e.to_string());
                return;
            }
        };
        // 許可を待つあいだに閉じても、ID を取りに戻らなくてよいように、先に保存する
        self.ff_msg = self.storage.save_fflogs_client_id(&id).err();
        cx.open_url(&pending.url);
        let cancel = pending.canceler();
        let task = cx.spawn(async move |this, cx| {
            let login2 = login.clone();
            let result = cx
                .background_executor()
                .spawn(async move { login2.finish_login(pending, std::time::Duration::from_secs(300)).await })
                .await;
            this.update(cx, |this, cx| {
                this.ff_wait = None;
                match result {
                    Ok(()) => {
                        this.ff_login = Some(login);
                        this.fflogs_connected(cx);
                    }
                    Err(e) => this.ff_msg = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        });
        self.ff_wait = Some(LoginWait { cancel, _task: task });
    }

    /// ログインを待つのをやめる（ID を間違えたときなど、ブラウザから戻ってこないとき）
    fn fflogs_login_cancel(&mut self) {
        if let Some(w) = self.ff_wait.take() {
            w.cancel.cancel();
        }
    }

    /// FF Logs のログインの設定。ログインしていなければ、クライアントを作ってログインする案内
    pub(super) fn render_fflogs_setup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let logged_in = self.ff_login.as_ref().is_some_and(|l| l.is_logged_in());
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
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(if logged_in {
                        "FF Logs にログイン中"
                    } else if self.ff_login.is_some() {
                        "FF Logs にログイン"
                    } else {
                        "FF Logs にログイン（最初に1回だけ）"
                    }))
                    .when(self.mode.shows_log() || self.fflogs_auth().is_some(), |d| {
                        d.child(Button::new("ff-setup-close").xsmall().ghost().icon(Ic::X).tooltip("閉じる").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.close_fflogs_setup();
                                cx.notify();
                            },
                        )))
                    }),
            )
            .map(|d| if logged_in { d.child(self.render_fflogs_logout(cx)) } else { d.child(self.render_fflogs_steps(cx)) })
    }

    fn render_fflogs_logout(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().child(Button::new("ff-logout").small().ghost().icon(Ic::LogOut).label("ログアウト").on_click(cx.listener(
            |this, _, _, cx| {
                if let Some(l) = &this.ff_login {
                    l.logout();
                }
                // 閉じるまで、この設定を出しておく（すぐログインし直せるように）
                this.ff_setup_open = true;
                this.ff_msg = None;
                cx.notify();
            },
        )))
    }

    fn render_fflogs_steps(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CLIENTS_URL: &str = "https://www.fflogs.com/api/clients/";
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
                .child(div().flex_none().w(px(88.0)).text_color(text_dim()).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let indent = || div().pl(px(26.0)).flex().flex_col().gap_1();
        div()
            .flex()
            .flex_col()
            .gap_3()
            // ID を作り終えた人には、作る話をしない
            .when(self.ff_login.is_none(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(text_dim())
                        .child("自分用の「API クライアント」を作ります（無料、2〜3分）。自分が見られる非公開のログも読めます。"),
                )
            })
            .child(step("1", "クライアントのページを開く"))
            .child(
                indent().child(
                    Button::new("ff-open-clients")
                        .small()
                        .icon(Ic::ExternalLink)
                        .label("ページを開く")
                        .on_click(cx.listener(|_, _, _, cx| cx.open_url(CLIENTS_URL))),
                ),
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
                            .child(div().flex_none().w(px(88.0)).text_color(text_dim()).child("Redirect URLs"))
                            .child(div().font_family("monospace").child(REDIRECT_URI))
                            .child(
                                Button::new("ff-copy-redirect")
                                    .xsmall()
                                    .ghost()
                                    .icon(if self.ff_copied { Ic::Check } else { Ic::Copy })
                                    .tooltip("コピー")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(REDIRECT_URI.to_string()));
                                        this.ff_copied = true;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(field("Public Client", "チェックを入れる")),
            )
            .child(step("3", "できた Client ID を貼って、ログインする"))
            .child(
                indent()
                    .child(Input::new(&self.ff_id_input).small().disabled(self.ff_wait.is_some()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("ff-login")
                                    .small()
                                    .primary()
                                    .icon(Ic::LogIn)
                                    .label("FF Logs でログイン")
                                    .loading(self.ff_wait.is_some())
                                    .on_click(cx.listener(|this, _, _, cx| this.fflogs_login_start(cx))),
                            )
                            .when(self.ff_wait.is_some(), |d| {
                                d.child(Button::new("ff-login-cancel").small().ghost().label("やめる").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.fflogs_login_cancel();
                                        cx.notify();
                                    },
                                )))
                            }),
                    )
                    .when(self.ff_wait.is_some(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(text_dim())
                                .child("ブラウザで許可してください。エラーが出たら、やめて、2 と Client ID を見直します。"),
                        )
                    })
                    .when_some(self.ff_msg.clone(), |d, m| d.child(div().text_xs().text_color(warn()).child(m))),
            )
    }
}
