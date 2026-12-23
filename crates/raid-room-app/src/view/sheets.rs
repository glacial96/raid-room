//! Google スプレッドシートとの同期

use super::*;

impl PlannerView {
    // ─── Google スプレッドシート ───

    pub(super) fn google_auth(&mut self) -> Result<&storage::GoogleAuth, String> {
        if self.google.as_ref().is_none_or(|g| g.is_err()) {
            self.google = Some(storage::google_auth());
        }
        self.google.as_ref().expect("set").as_ref().map_err(|e| e.clone())
    }

    pub(super) fn sheet_id(&self, cx: &App) -> Option<String> {
        raid_room_sheets::spreadsheet_id(&self.sheet_input.read(cx).value())
    }

    /// 最後の同期から、アプリ側で変更したか
    pub(super) fn sheet_dirty(&self) -> bool {
        match &self.meta.synced {
            Some(s) => s.plan_json != self.plan.to_json(),
            None => false,
        }
    }

    /// 通信に使う接続を作る（URLの保存も行う）
    pub(super) fn sheets_client(&mut self, cx: &mut Context<Self>) -> Option<raid_room_sheets::Sheets> {
        let Some(id) = self.sheet_id(cx) else {
            self.sheet_msg = Some("スプレッドシートのURLを貼ってください".into());
            return None;
        };
        let url = self.sheet_input.read(cx).value().to_string();
        if self.meta.sheet_url != url {
            self.meta.sheet_url = url;
            if !self.offline {
                storage::save_meta(&self.plan_id, &self.meta);
            }
        }
        let auth = self.sheets_auth()?;
        Some(raid_room_sheets::Sheets::new(id, auth, storage::http()))
    }

    /// 通信に使う認証（ログインしていなければ、その旨をメッセージに出して None）
    fn sheets_auth(&mut self) -> Option<std::sync::Arc<dyn raid_room_sheets::TokenSource>> {
        match self.google_auth().and_then(|g| g.token_source()) {
            Ok(src) => Some(src),
            Err(e) => {
                self.sheet_msg = Some(e);
                None
            }
        }
    }

    /// 新しいスプレッドシートを作って（リンクを知っている全員が編集できる）、今のプランを入れる
    pub(super) fn sheet_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(auth) = self.sheets_auth() else {
            cx.notify();
            return;
        };
        let title = format!("レイドルーム - {}", self.plan.title);
        self.sheet_busy = Some(SheetBusy::Create);
        self.sheet_confirm = None;
        self.sheet_msg = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { raid_room_sheets::Sheets::create_shared(auth, storage::http(), &title).await.map(|s| s.url()) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.sheet_busy = None;
                match result {
                    Ok(url) => {
                        this.sheet_input.update(cx, |s, cx| s.set_value(url.clone(), window, cx));
                        this.meta.sheet_url = url;
                        this.meta.sheet_plan = None;
                        this.sheet_sync_with(raid_room_sheets::PlanChoice::New(storage::random_token(8)), cx);
                    }
                    Err(e) => this.sheet_msg = Some(this.explain_sheet_error(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn google_login(&mut self, cx: &mut Context<Self>) {
        let app = match self.google_auth().map(|g| g.user().cloned()) {
            Ok(Some(app)) => app,
            Ok(None) => return,
            Err(e) => {
                self.sheet_msg = Some(e);
                cx.notify();
                return;
            }
        };
        let pending = match app.start_login() {
            Ok(p) => p,
            Err(e) => {
                self.sheet_msg = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        cx.open_url(&pending.url);
        self.sheet_busy = Some(SheetBusy::Login);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { app.finish_login(pending, std::time::Duration::from_secs(300)).await })
                .await;
            this.update(cx, |this, cx| {
                this.sheet_busy = None;
                this.sheet_msg = Some(match result {
                    Ok(()) => "Google にログインしました".into(),
                    Err(e) => e.to_string(),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 同期する（docs/sheet-sync.md の 5.1）。このシートのどのプランと同期するかは、前回の同期の記録から
    pub(super) fn sheet_sync(&mut self, cx: &mut Context<Self>) {
        let same_sheet = self.meta.synced.as_ref().is_some_and(|s| Some(&s.spreadsheet_id) == self.sheet_id(cx).as_ref());
        let choice = match (&self.meta.sheet_plan, same_sheet) {
            (Some(id), true) => raid_room_sheets::PlanChoice::Existing(id.clone()),
            _ => raid_room_sheets::PlanChoice::Unknown(storage::random_token(8)),
        };
        self.sheet_sync_with(choice, cx);
    }

    pub(super) fn sheet_sync_with(&mut self, choice: raid_room_sheets::PlanChoice, cx: &mut Context<Self>) {
        // ほかのウィンドウで直された古い中身を、シートに書かない
        if self.disk_changed {
            self.status = "ほかのウィンドウでこのプランが直されています。読み直してから同期してください".into();
            cx.notify();
            return;
        }
        let Some(sheets) = self.sheets_client(cx) else {
            cx.notify();
            return;
        };
        let local = self.plan.clone();
        let book = self.skills.clone();
        // 前回の同期の控え（このシートの、このプランと同期したときだけ）
        let base = match &choice {
            raid_room_sheets::PlanChoice::Existing(id) if self.meta.sheet_plan.as_ref() == Some(id) => self
                .meta
                .synced
                .as_ref()
                .filter(|s| s.spreadsheet_id == sheets.id())
                .and_then(|s| Plan::from_json(&s.plan_json).ok()),
            _ => None,
        };
        let had_base = base.is_some();
        // 部屋の日程と、その控え（このシートの部屋と同期したことがあるときだけ）
        let schedule = self.room.schedule.clone();
        let schedule_base = if self.room_id == sheets.id() { self.room.synced_schedule.clone() } else { None };
        let choices = self.sheet_choices.clone();
        let client = self.id_salt.clone();
        self.sheet_busy = Some(SheetBusy::Sync);
        self.sheet_warnings.clear();
        self.sheet_msg = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let req = raid_room_sheets::SyncRequest {
                        local: &local,
                        base: base.as_ref(),
                        plan: choice,
                        choices: &choices,
                        client: &client,
                        now: storage::now_secs(),
                        schedule: &schedule,
                        schedule_base: schedule_base.as_ref(),
                    };
                    raid_room_sheets::sync(&sheets, &book, &req).await.map(|o| (o, sheets.id().to_string(), local))
                })
                .await;
            this.update(cx, |this, cx| {
                this.sheet_busy = None;
                match result {
                    Ok((raid_room_sheets::SyncOutcome::Done(r), id, local)) => {
                        this.sheet_confirm = None;
                        this.sheet_choices.clear();
                        // 控えのないとき（この PC で初めてこのシートのプランと同期した）は、シートの内容を取り込む
                        let replaced = !had_base && r.plan.to_json() != local.to_json();
                        let e = &r.sheet_edits;
                        let mut msg = vec!["同期しました。".to_string()];
                        let parts: Vec<String> = [(e.added, "足された"), (e.changed, "直された"), (e.removed, "消された")]
                            .iter()
                            .filter(|(n, _)| *n > 0)
                            .map(|(n, w)| format!("{w}もの {n}件"))
                            .collect();
                        if !parts.is_empty() {
                            msg.push(format!("シートで{}を取り込みました。", parts.join("・")));
                        }
                        if replaced {
                            msg.push("このパソコンで初めての同期なので、シートの内容にしました（前の内容は「元に戻す」で戻せます）。".into());
                        }
                        if this.meta.synced.as_ref().is_none_or(|s| s.spreadsheet_id != id) {
                            msg.push("メンバーにはスプレッドシートのリンクを送ってください（右のボタンでコピー）。".into());
                        }
                        this.sheet_msg = Some(msg.join(""));
                        this.sheet_warnings = e.warnings.iter().chain(&r.notes).cloned().collect();
                        if r.plan.to_json() != this.plan.to_json() {
                            this.plan = r.plan;
                            this.names_stale();
                            this.lanes.clear();
                            this.changed(cx);
                        }
                        this.meta.sheet_plan = Some(r.plan_id);
                        this.set_synced(id.clone(), this.plan.to_json());
                        // 部屋（シート）の日程と名前
                        this.room_id = id;
                        this.room.title = r.sheet_title.clone();
                        this.room.schedule = r.schedule.clone();
                        this.room.synced_schedule = Some(r.schedule);
                        this.save_room();
                    }
                    Ok((raid_room_sheets::SyncOutcome::Conflicts(cs), _, _)) => {
                        this.sheet_confirm = Some(SheetConfirm::Conflicts(cs));
                    }
                    Ok((raid_room_sheets::SyncOutcome::ChoosePlan(ps), _, _)) => {
                        this.sheet_confirm = Some(SheetConfirm::ChoosePlan(ps));
                    }
                    Ok((raid_room_sheets::SyncOutcome::Busy(who), _, _)) => {
                        this.sheet_msg = Some(format!("ほかの人（{who}）が同期しています。少し待ってから、もう一度同期してください。"));
                    }
                    Err(e) => this.sheet_msg = Some(this.explain_sheet_error(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn set_synced(&mut self, spreadsheet_id: String, plan_json: String) {
        let s = storage::SyncedState { spreadsheet_id, plan_json };
        self.meta.synced = Some(s);
        if !self.offline {
            storage::save_meta(&self.plan_id, &self.meta);
        }
    }

    pub(super) fn render_sheets(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        // 認証の状態: ログイン不要（サービスアカウント）なら何も出さない
        enum AuthUi {
            LoggedIn(bool),
            NoLogin,
            Missing(String),
        }
        let auth_ui = match self.google_auth().map(|g| g.user().map(|app| app.is_logged_in())) {
            Ok(Some(logged_in)) => AuthUi::LoggedIn(logged_in),
            Ok(None) => AuthUi::NoLogin,
            Err(e) => AuthUi::Missing(e),
        };
        let busy = self.sheet_busy;
        let same_sheet = self.meta.synced.as_ref().is_some_and(|s| Some(&s.spreadsheet_id) == self.sheet_id(cx).as_ref());
        // 同期の状態はアイコンと色で（説明はツールチップ）
        let (state_icon, state_color, state_tip) = if !same_sheet {
            (Ic::CloudOff, text_faint(), "このスプレッドシートとは、まだ同期していません")
        } else if self.sheet_dirty() {
            (Ic::CloudAlert, warn(), "同期していない変更があります")
        } else {
            (Ic::CloudCheck, good(), "同期済み")
        };
        let has_url = self.sheet_id(cx).is_some();
        let logged_in = matches!(auth_ui, AuthUi::LoggedIn(true) | AuthUi::NoLogin);
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(Ic::Sheet).size(px(16.0)).text_color(good()))
                    .child(div().flex_1().text_base().font_weight(FontWeight::BOLD).child("Google スプレッドシート"))
                    .when(has_url, |d| {
                        d.child(
                            div()
                                .id("sync-state")
                                .p_1()
                                .child(Icon::new(state_icon).size(px(15.0)).text_color(state_color))
                                .tooltip(move |window, cx| Tooltip::new(state_tip).build(window, cx)),
                        )
                    })
                    .when(matches!(auth_ui, AuthUi::LoggedIn(true)), |d| {
                        d.child(
                            Button::new("g-logout")
                                .xsmall()
                                .ghost()
                                .icon(Ic::LogOut)
                                .tooltip("Google からログアウト（別のアカウントでログインし直すとき）")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Ok(Some(app)) = this.google_auth().map(|g| g.user()) {
                                        app.logout();
                                    }
                                    this.sheet_msg = Some("ログアウトしました".into());
                                    cx.notify();
                                })),
                        )
                    }),
            );
        // 1. ログイン（必要なときだけ）
        match auth_ui {
            AuthUi::Missing(label) => {
                return panel.child(div().text_xs().text_color(text_dim()).child(label));
            }
            AuthUi::LoggedIn(false) => {
                return panel
                    .child(
                        div()
                            .text_xs()
                            .text_color(text_dim())
                            .child("スプレッドシートを作って、メンバーと共有します。最初に一度だけ Google にログインしてください。"),
                    )
                    .child(
                        Button::new("g-login")
                            .primary()
                            .icon(Ic::LogIn)
                            .label("Google でログイン")
                            .loading(busy == Some(SheetBusy::Login))
                            .on_click(cx.listener(|this, _, _, cx| this.google_login(cx))),
                    )
                    .when(busy == Some(SheetBusy::Login), |d| {
                        d.child(div().text_xs().text_color(text_dim()).child("開いたブラウザで Google にログインしてください"))
                    })
                    .when_some(self.sheet_msg.clone(), |d, m| d.child(div().text_xs().child(m)));
            }
            AuthUi::LoggedIn(true) | AuthUi::NoLogin => {}
        }
        let _ = logged_in;
        let creating = busy == Some(SheetBusy::Create);
        let url_input = Input::new(&self.sheet_input)
            .small()
            .prefix(Icon::new(Ic::Link).size(px(13.0)).text_color(text_faint()))
            .when(has_url, |i| {
                i.suffix(
                    div()
                        .flex()
                        .child(Button::new("sheet-copy").xsmall().ghost().icon(Ic::Copy).tooltip("リンクをコピー（メンバーに送る用）").on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(id) = this.sheet_id(cx) {
                                    let url = format!("https://docs.google.com/spreadsheets/d/{id}/edit");
                                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                                    this.sheet_msg = Some("リンクをコピーしました".into());
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(Button::new("sheet-open").xsmall().ghost().icon(Ic::ExternalLink).tooltip("ブラウザで開く").on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(id) = this.sheet_id(cx) {
                                    cx.open_url(&format!("https://docs.google.com/spreadsheets/d/{id}/edit"));
                                }
                            }),
                        )),
                )
            });
        // 2. まだシートがなければ、作るボタンを大きく出す（作ってあるシートの URL を貼ることもできる）
        if !has_url {
            panel = panel
                .child(
                    Button::new("sheet-create")
                        .primary()
                        .icon(Ic::FilePlus)
                        .label("新しいスプレッドシートを作る")
                        .loading(creating)
                        .tooltip("自分の Google ドライブに作り、「リンクを知っている全員」が編集できるようにして、今のプランを書き出します")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.sheet_busy.is_none() {
                                this.sheet_create(window, cx);
                            }
                        })),
                )
                .child(div().text_xs().text_color(text_faint()).child("または、使っているシートの URL を貼る"))
                .child(url_input);
        } else {
            let syncing = busy == Some(SheetBusy::Sync);
            panel = panel.child(url_input).child(
                div().flex().gap_2().child(
                    Button::new("sheet-sync")
                        .small()
                        .primary()
                        .icon(Ic::RefreshCw)
                        .label("同期")
                        .loading(syncing)
                        .tooltip("スプレッドシートで直されたものを取り込み、アプリで直したものを書き込みます")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.sheet_busy.is_none() {
                                this.sheet_sync(cx);
                            }
                        })),
                ),
            );
        }
        match self.sheet_confirm.clone() {
            Some(SheetConfirm::Conflicts(cs)) => panel = panel.child(self.render_conflicts(cs, cx)),
            Some(SheetConfirm::ChoosePlan(ps)) => panel = panel.child(self.render_choose_plan(ps, cx)),
            None => {}
        }
        if let Some(m) = self.sheet_msg.clone() {
            panel = panel.child(div().text_xs().child(m));
        }
        for w in self.sheet_warnings.clone() {
            panel = panel.child(div().text_xs().text_color(warn()).child(w));
        }
        panel
    }
}

impl PlannerView {
    /// ぶつかりを1つずつ選んでもらう（アプリの値 / シートの値）。全部選んだら、選んだ内容で同期する
    fn render_conflicts(&self, cs: Vec<raid_room_sheets::Conflict>, cx: &mut Context<Self>) -> impl IntoElement {
        let all_chosen = cs.iter().all(|c| self.sheet_choices.contains_key(&c.key));
        let mut list = div().flex().flex_col().gap_2();
        for (i, c) in cs.iter().enumerate() {
            let chosen = self.sheet_choices.get(&c.key).copied();
            let pick = |name: &'static str, label: String, choice: raid_room_sheets::Choice, cx: &mut Context<Self>| {
                let key = c.key.clone();
                Button::new(ElementId::Name(format!("{name}-{i}").into()))
                    .xsmall()
                    .label(label)
                    .when(chosen == Some(choice), |b| b.primary())
                    .when(chosen != Some(choice), |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sheet_choices.insert(key.clone(), choice);
                        cx.notify();
                    }))
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(text_main()).child(c.label.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(pick("pick-local", format!("アプリ: {}", c.local), raid_room_sheets::Choice::Local, cx))
                            .child(pick("pick-remote", format!("シート: {}", c.remote), raid_room_sheets::Choice::Remote, cx)),
                    ),
            );
        }
        div()
            .id("sheet-conflicts")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(warn().opacity(0.14))
            .child(div().text_xs().text_color(text_main()).child(format!(
                "アプリとスプレッドシートで、同じところが違う内容に直されています（{}件）。残すほうを選んでください。まだ何も書き込んでいません。",
                cs.len()
            )))
            .child(list)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("conflicts-sync")
                            .xsmall()
                            .primary()
                            .label("選んだ内容で同期する")
                            .disabled(!all_chosen)
                            .on_click(cx.listener(|this, _, _, cx| this.sheet_sync(cx))),
                    )
                    .child(Button::new("conflicts-cancel").xsmall().ghost().label("やめる").on_click(cx.listener(|this, _, _, cx| {
                        this.sheet_confirm = None;
                        this.sheet_choices.clear();
                        cx.notify();
                    }))),
            )
    }

    /// シートのどのプランと同期するか選んでもらう（1つのシートに複数のプランを入れられる）
    fn render_choose_plan(&self, ps: Vec<raid_room_sheets::PlanSummary>, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col().gap_1();
        for (i, p) in ps.iter().enumerate() {
            let id = p.id.clone();
            list = list.child(
                Button::new(ElementId::Name(format!("plan-pick-{i}").into()))
                    .xsmall()
                    .ghost()
                    .icon(Ic::Sheet)
                    .label(p.title.clone())
                    .tooltip("このプランと同期する（アプリのプランは、シートの内容になります。前の内容は「元に戻す」で戻せます）")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sheet_confirm = None;
                        this.meta.sheet_plan = Some(id.clone());
                        this.sheet_sync_with(raid_room_sheets::PlanChoice::Existing(id.clone()), cx);
                    })),
            );
        }
        div()
            .id("sheet-choose-plan")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(accent().opacity(0.10))
            .child(div().text_xs().text_color(text_main()).child("このスプレッドシートには、もうプランがあります。どれと同期しますか？"))
            .child(list)
            .child(
                Button::new("plan-new")
                    .xsmall()
                    .icon(Ic::FilePlus)
                    .label("このプランを新しく足す")
                    .tooltip("今のプランを、このスプレッドシートに別のプランとして足します（タブが増えます）")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sheet_confirm = None;
                        this.sheet_sync_with(raid_room_sheets::PlanChoice::New(storage::random_token(8)), cx);
                    })),
            )
    }
}

/// 「アクセス権がない」「見つからない」（共有されていないシート）のエラーか
fn is_access_error(msg: &str) -> bool {
    msg.contains("アクセス権がありません") || msg.contains("見つかりません")
}

impl PlannerView {
    /// スプレッドシートのエラーを、どうすればいいかが分かる文にする
    fn explain_sheet_error(&self, e: &raid_room_sheets::Error) -> String {
        match e {
            raid_room_sheets::Error::Api(m) if is_access_error(m) && self.google.as_ref().is_some_and(|g| g.as_ref().is_ok_and(|g| g.user().is_some())) => {
                "このスプレッドシートを編集できません。シートの持ち主に、「共有」で「リンクを知っている全員」・「編集者」にしてもらうか、あなたの Google アカウントを編集者に追加してもらってください。\
                 （ログインのときに、スプレッドシートの許可のチェックを外した場合は、ログアウトしてログインし直してください）"
                    .into()
            }
            raid_room_sheets::Error::Api(m) if is_access_error(m) => {
                let mut msg = "このスプレッドシートを編集できません。スプレッドシートの「共有」で、一般的なアクセスを「リンクを知っている全員」・「編集者」にしてください。".to_string();
                // リンクを公開したくない人向け: アプリのアカウントを個別に共有する方法もある
                if let Some(email) = self.google.as_ref().and_then(|g| g.as_ref().ok()).and_then(|g| g.service_email()) {
                    msg += &format!("（リンクを公開しない場合は、{email} を編集者として追加）");
                }
                msg
            }
            e => e.to_string(),
        }
    }
}
