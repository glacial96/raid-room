//! Google のログインと、ほかの人が作ったシートをブラウザで選んでもらうところ（アプリが触れるのは、作ったシートと選んだシートだけ）

use super::sheets::{SheetBusy, SheetConfirm};
use super::*;

/// 「アクセス権がない」「見つからない」（共有されていないシート）のエラーか
fn is_access_error(e: &raid_room_sheets::Error) -> bool {
    matches!(e, raid_room_sheets::Error::Api(m) if m.contains("アクセス権がありません") || m.contains("見つかりません"))
}

impl PlannerView {
    /// 「Google でログイン」。もらった URL が貼ってあれば、続けてそのシートも選んでもらう（ブラウザに行くのが1回で済む）
    fn google_login(&mut self, cx: &mut Context<Self>) {
        self.google_open(self.sheet_to_pick(cx), false, cx);
    }

    /// ログインと一緒に選んでもらうシート。同期したことのあるシートは、ふつうは選んであるので聞かない
    /// （別のアカウントなら、同期したときに聞く）
    fn sheet_to_pick(&self, cx: &App) -> Option<String> {
        self.sheet_id(cx).filter(|id| self.meta.synced.as_ref().is_none_or(|s| s.spreadsheet_id != *id))
    }

    /// ブラウザを開いて、ログインと、シート（`sheet`）を選ぶのを待つ。`sync` なら、選んだあとに同期する
    fn google_open(&mut self, sheet: Option<String>, sync: bool, cx: &mut Context<Self>) {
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
        let plan_id = self.plan_id.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor().spawn(async move { app.finish_login(pending, std::time::Duration::from_secs(300)).await }).await;
            this.update(cx, |this, cx| {
                this.sheets.busy = None;
                let canceled = this.sheets.cancel.take().is_none();
                match result {
                    // 待つあいだに別のプランやシートに変えていたら、頼まれていない同期はしない
                    Ok(picked) => {
                        let same = this.plan_id == plan_id && this.sheet_id(cx) == sheet;
                        this.google_opened(sheet, &picked, sync && same && !canceled, cx);
                    }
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
    pub(super) fn google_opened(&mut self, sheet: Option<String>, picked: &[String], sync: bool, cx: &mut Context<Self>) {
        // 別のアカウントかもしれないので、前に選んだものは忘れる
        self.sheets.allowed = sheet.clone().filter(|id| picked.contains(id));
        match sheet {
            Some(id) if self.sheets.allowed.is_none() => {
                self.sheets.msg = Some("シートが選ばれなかったので、まだ同期できません".into());
                self.sheets.confirm = Some(SheetConfirm::Allow(id));
            }
            _ => {
                self.sheets.msg = Some("Google にログインしました".into());
                if self.sheets.allowed.is_some() {
                    self.sheets.clear_confirm();
                }
                if sync {
                    self.sheet_sync(cx);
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

    /// ログインの前のパネル。もらったシートの URL は、ログインの前に貼れる
    pub(super) fn render_google_login(&self, url_input: impl IntoElement, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = self.sheets.busy == Some(SheetBusy::Login);
        let picking = self.sheet_to_pick(cx).is_some();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(self.sheet_id(cx).is_none(), |d| {
                d.child(div().text_xs().text_color(text_dim()).child("メンバーと共有するには、ログインが必要です"))
                    .child(div().text_xs().text_color(text_dim()).child("もらったシートの URL があれば、先に貼る"))
            })
            .child(url_input)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("g-login")
                            .flex_1()
                            .primary()
                            .icon(Ic::LogIn)
                            .label("Google でログイン")
                            .loading(waiting)
                            .on_click(cx.listener(|this, _, _, cx| this.google_login(cx))),
                    )
                    .when(waiting, |d| d.child(self.render_google_cancel(cx))),
            )
            .when(waiting, |d| {
                let hint = if picking {
                    "ブラウザで、このシートを選んで許可してください"
                } else {
                    "開いたブラウザで Google にログインしてください"
                };
                d.child(div().text_xs().text_color(text_dim()).child(hint))
            })
            .when_some(self.sheets.msg.clone(), |d, m| d.child(div().text_xs().child(m)))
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
                                let sheet = this.sheet_id(cx);
                                this.google_open(sheet, true, cx);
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
            e => e.to_string(),
        }
    }
}
