//! Google のログインと、ほかの人が作ったシートをブラウザで選んでもらうところ（アプリが触れるのは、作ったシートと選んだシートだけ）

use super::sheets::{SheetBusy, SheetConfirm};
use super::*;

/// ブラウザから戻ったら、続けてすること
#[derive(Clone, Debug, PartialEq)]
pub(super) enum After {
    /// 今いる部屋（シートの ID）の同期
    Sync(String),
    /// この名前の部屋を作る
    Create(String),
    /// この部屋（シートの ID）に入る
    Join(String),
}

impl After {
    /// ログインと一緒に、ブラウザで選んでもらうシート
    fn sheet(&self) -> Option<&str> {
        match self {
            After::Sync(id) | After::Join(id) => Some(id),
            After::Create(_) => None,
        }
    }
}

/// 「アクセス権がない」「見つからない」（共有されていないシート）のエラーか
fn is_access_error(e: &raid_room_sheets::Error) -> bool {
    matches!(e, raid_room_sheets::Error::Api(m) if m.contains("アクセス権がありません") || m.contains("見つかりません"))
}

impl PlannerView {
    /// 部屋の作成・入室・同期を始める。ログインがまだなら、先にブラウザでログインしてもらう
    pub(super) fn with_google(&mut self, then: After, cx: &mut Context<Self>) {
        match self.google_auth().map(|g| g.user().is_some_and(|app| !app.is_logged_in())) {
            Ok(false) => self.go_on(then, cx),
            // 同期したことのある部屋のシートは、ふつうは選んであるので聞かない（別のアカウントなら、同期したときに聞く）
            Ok(true) => {
                let known = matches!(then, After::Sync(_)) && self.room.synced_schedule.is_some();
                self.google_open(then, !known, cx);
            }
            Err(e) => self.sheets.msg = Some(e),
        }
        cx.notify();
    }

    fn go_on(&mut self, then: After, cx: &mut Context<Self>) {
        match then {
            // 待つあいだに別の部屋へ移っていたら、頼まれていない同期はしない
            After::Sync(id) if id == self.room_id => self.room_sync(cx),
            After::Sync(_) => {}
            After::Create(title) => self.create_sheet(title, cx),
            After::Join(id) => self.sync_sheet(id, SheetBusy::Join, cx),
        }
    }

    /// ブラウザを開いて、ログインと、（`pick` なら）シートを選ぶのを待つ。戻ったら `then` を続ける
    fn google_open(&mut self, then: After, pick: bool, cx: &mut Context<Self>) {
        if self.sheets.busy.is_some() {
            return;
        }
        let app = match self.google_auth().map(|g| g.user().cloned()) {
            Ok(Some(app)) => app,
            Ok(None) => return,
            Err(e) => {
                self.sheets.msg = Some(e);
                cx.notify();
                return;
            }
        };
        let sheet = then.sheet().filter(|_| pick).map(str::to_string);
        let pending = match app.start_login(sheet.as_deref()) {
            Ok(p) => p,
            Err(e) => {
                self.sheets.msg = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        cx.open_url(&pending.url);
        self.sheets.busy = Some(SheetBusy::Login);
        self.sheets.cancel = Some(pending.canceler());
        self.sheets.msg = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor().spawn(async move { app.finish_login(pending, std::time::Duration::from_secs(300)).await }).await;
            this.update(cx, |this, cx| {
                this.sheets.busy = None;
                let canceled = this.sheets.cancel.take().is_none();
                match result {
                    Ok(picked) => this.google_opened(sheet, &picked, (!canceled).then_some(then), cx),
                    // 自分でやめたのは、エラーとして見せない
                    Err(_) if canceled => {}
                    Err(raid_room_sheets::Error::Auth(m)) => this.sheets.msg = Some(m),
                    Err(e) => this.sheets.msg = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// ブラウザから戻った。`sheet` は選んでほしかったシート、`picked` は選んだもの
    pub(super) fn google_opened(&mut self, sheet: Option<String>, picked: &[String], then: Option<After>, cx: &mut Context<Self>) {
        // 別のアカウントかもしれないので、前に選んだものは忘れる
        self.sheets.allowed = sheet.clone().filter(|id| picked.contains(id));
        match sheet {
            Some(id) if self.sheets.allowed.is_none() => {
                self.sheets.msg = Some("シートが選ばれなかったので、まだ部屋に入れません".into());
                self.sheets.confirm = Some(SheetConfirm::Allow(id));
            }
            _ => {
                self.sheets.msg = Some("Google にログインしました".into());
                if self.sheets.allowed.is_some() {
                    self.sheets.clear_confirm();
                }
                if let Some(then) = then {
                    self.go_on(then, cx);
                }
            }
        }
    }

    /// ブラウザから戻るのを待つのをやめる
    fn google_cancel(&mut self) {
        if let Some(c) = self.sheets.cancel.take() {
            c.cancel();
        }
    }

    /// 同期できなかった。まだ選んでいないシートなら、ブラウザで選んでもらう
    pub(super) fn sheet_failed(&mut self, sheet: &str, e: &raid_room_sheets::Error) {
        let user = matches!(&self.sheets.google, Some(Ok(g)) if g.user().is_some());
        if user && is_access_error(e) && self.sheets.allowed.as_deref() != Some(sheet) {
            self.sheets.confirm = Some(SheetConfirm::Allow(sheet.to_string()));
        } else {
            self.sheets.msg = Some(self.explain_sheet_error(e));
        }
    }

    /// ログインの前の、同期のパネル
    pub(super) fn render_google_login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = self.sheets.busy == Some(SheetBusy::Login);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xs().text_color(text_dim()).child("部屋の同期には、Google のログインが必要です"))
            .child(Button::new("g-login").primary().icon(Ic::LogIn).label("Google でログイン").loading(waiting).on_click(cx.listener(
                |this, _, _, cx| {
                    let room = this.room_id.clone();
                    this.with_google(After::Sync(room), cx)
                },
            )))
            .children(self.render_google_wait(cx))
            .when_some(self.sheets.msg.clone(), |d, m| d.child(div().text_xs().child(m)))
    }

    /// ブラウザから戻るのを待っているあいだの案内と、やめるボタン
    pub(super) fn render_google_wait(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        (self.sheets.busy == Some(SheetBusy::Login)).then(|| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().text_xs().text_color(text_dim()).child("開いたブラウザで、ログインと許可をしてください"))
                .child(self.render_google_cancel(cx))
        })
    }

    /// ブラウザで、このシートを選んでもらう
    pub(super) fn render_allow(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = self.sheets.busy == Some(SheetBusy::Login);
        div()
            .id("sheet-allow")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(accent().opacity(0.10))
            .child(div().text_xs().text_color(text_main()).child("最初に一度だけ、ブラウザでこのシートを選びます"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("sheet-pick")
                            .xsmall()
                            .primary()
                            .icon(Ic::ExternalLink)
                            .label("シートを選ぶ")
                            .loading(waiting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let Some(SheetConfirm::Allow(id)) = this.sheets.confirm.clone() else { return };
                                let then = if id == this.room_id { After::Sync(id) } else { After::Join(id) };
                                this.google_open(then, true, cx);
                            })),
                    )
                    .when(waiting, |d| d.child(self.render_google_cancel(cx))),
            )
            .when(waiting, |d| {
                d.child(div().text_xs().text_color(text_dim()).child("シートが出ないときは、シートをブラウザで開けるか確かめてください"))
            })
    }

    fn render_google_cancel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("g-login-cancel").xsmall().ghost().label("やめる").on_click(cx.listener(|this, _, _, cx| {
            this.google_cancel();
            cx.notify();
        }))
    }

    /// スプレッドシートのエラーを、どうすればいいかが分かる文にする
    pub(super) fn explain_sheet_error(&self, e: &raid_room_sheets::Error) -> String {
        match e {
            e if is_access_error(e) && self.sheets.google.as_ref().is_some_and(|g| g.as_ref().is_ok_and(|g| g.user().is_some())) => {
                "このスプレッドシートを編集できません。シートの持ち主に、「共有」で「リンクを知っている全員」・「編集者」にしてもらうか、あなたの Google アカウントを編集者に追加してもらってください"
                    .into()
            }
            e if is_access_error(e) => {
                let mut msg = "このスプレッドシートを編集できません。スプレッドシートの「共有」で、一般的なアクセスを「リンクを知っている全員」・「編集者」にしてください。".to_string();
                // リンクを公開したくない人向け: アプリのアカウントを個別に共有する方法もある
                if let Some(email) = self.sheets.google.as_ref().and_then(|g| g.as_ref().ok()).and_then(|g| g.service_email()) {
                    msg += &format!("（リンクを公開しない場合は、{email} を編集者として追加）");
                }
                msg
            }
            raid_room_sheets::Error::Http(_) => {
                "同期できませんでした。インターネットの接続を確かめて、もう一度押してください".into()
            }
            e => e.to_string(),
        }
    }
}
