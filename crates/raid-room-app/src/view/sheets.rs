//! Google スプレッドシートとの同期

use super::*;

/// スプレッドシートの処理中の操作
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SheetBusy {
    /// ブラウザでのログイン待ち
    Login,
    Sync,
    /// 新しいスプレッドシートを作っている
    Create,
}

/// 書き出し・読み込みで確認が必要な状態
#[derive(Clone)]
pub(super) enum SheetConfirm {
    /// アプリとシートで同じところを違う内容に直している。1つずつ選んでもらう
    Conflicts(Vec<raid_room_sheets::Conflict>),
    /// シートにプランがあり、どれと同期するか選んでもらう
    ChoosePlan(Vec<raid_room_sheets::PlanSummary>),
}

/// スプレッドシートとのつながりと、同期のパネルの状態。つなぐ先の URL の控えと同期の記録は `PlannerView::meta` にある
pub(super) struct SheetPanel {
    pub(super) input: Entity<InputState>,
    pub(super) google: Option<Result<platform::google::GoogleAuth, String>>,
    pub(super) busy: Option<SheetBusy>,
    pub(super) msg: Option<String>,
    pub(super) warnings: Vec<String>,
    /// 同期の結果に、まだ見ていない知らせがある（シートのパネルを開くと消える）
    pub(super) unread: bool,
    pub(super) confirm: Option<SheetConfirm>,
    /// ぶつかりの選んだ結果（次の同期に渡す）
    pub(super) choices: HashMap<String, raid_room_sheets::Choice>,
}

impl SheetPanel {
    pub(super) fn new(url: &str, window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("https://docs.google.com/spreadsheets/d/...");
            s.set_value(url.to_string(), window, cx);
            s
        });
        Self { input, google: None, busy: None, msg: None, warnings: Vec::new(), unread: false, confirm: None, choices: HashMap::new() }
    }

    /// 前の同期の知らせを消す
    fn clear_notices(&mut self) {
        self.msg = None;
        self.warnings.clear();
        self.unread = false;
    }

    /// 確認をやめ、途中まで選んだものも忘れる
    fn clear_confirm(&mut self) {
        self.confirm = None;
        self.choices.clear();
    }

    /// 別のプランを開いた・「元に戻す」でつながりが変わった: 前の同期についてのものを何も残さない
    pub(super) fn forget(&mut self) {
        self.clear_notices();
        self.clear_confirm();
    }
}

/// 同期に出したもの。終わったときに、そのあいだに直したものを見分ける
pub(super) struct Sent {
    /// スプレッドシートの ID
    pub(super) sheet: String,
    pub(super) plan: Plan,
    pub(super) schedule: raid_room_core::Schedule,
    /// 前回の同期の控えがあったか
    pub(super) had_base: bool,
    /// シートにあるプランと、初めてつないだか（アプリのプランは、シートの内容に置き換わる）
    pub(super) joined: bool,
    /// 出したときの、つながりの番号（[`super::history::History::link`]）
    pub(super) link: u32,
}

impl PlannerView {
    // ─── Google スプレッドシート ───

    pub(super) fn google_auth(&mut self) -> Result<&platform::google::GoogleAuth, String> {
        if self.sheets.google.as_ref().is_none_or(|g| g.is_err()) {
            self.sheets.google = Some(platform::google::pick(&self.storage));
        }
        self.sheets.google.as_ref().expect("set").as_ref().map_err(|e| e.clone())
    }

    pub(super) fn sheet_id(&self, cx: &App) -> Option<String> {
        raid_room_sheets::spreadsheet_id(&self.sheets.input.read(cx).value())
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
            self.sheets.msg = Some("スプレッドシートのURLを貼ってください".into());
            return None;
        };
        let url = self.sheets.input.read(cx).value().to_string();
        if self.meta.sheet_url != url {
            self.meta.sheet_url = url;
            self.storage.save_meta(&self.plan_id, &self.meta);
        }
        let auth = self.sheets_auth()?;
        Some(raid_room_sheets::Sheets::new(id, auth, platform::http()))
    }

    /// 通信に使う認証（ログインしていなければ、その旨をメッセージに出して None）
    fn sheets_auth(&mut self) -> Option<std::sync::Arc<dyn raid_room_sheets::TokenSource>> {
        match self.google_auth().and_then(|g| g.token_source()) {
            Ok(src) => Some(src),
            Err(e) => {
                self.sheets.msg = Some(e);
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
        self.sheets.busy = Some(SheetBusy::Create);
        self.sheets.confirm = None;
        self.sheets.msg = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { raid_room_sheets::Sheets::create_shared(auth, platform::http(), &title).await.map(|s| s.url()) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.sheets.busy = None;
                match result {
                    Ok(url) => {
                        this.sheets.input.update(cx, |s, cx| s.set_value(url.clone(), window, cx));
                        this.meta.sheet_url = url;
                        this.meta.sheet_plan = None;
                        this.sheet_sync_with(raid_room_sheets::PlanChoice::New(platform::random_token(8)), cx);
                    }
                    Err(e) => this.sheets.msg = Some(this.explain_sheet_error(&e)),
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
                self.sheets.msg = Some(e);
                cx.notify();
                return;
            }
        };
        let pending = match app.start_login() {
            Ok(p) => p,
            Err(e) => {
                self.sheets.msg = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        cx.open_url(&pending.url);
        self.sheets.busy = Some(SheetBusy::Login);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor().spawn(async move { app.finish_login(pending, std::time::Duration::from_secs(300)).await }).await;
            this.update(cx, |this, cx| {
                this.sheets.busy = None;
                this.sheets.msg = Some(match result {
                    Ok(()) => "Google にログインしました".into(),
                    Err(e) => e.to_string(),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 同期する（docs/specs/sheet-sync.md の 5.1）。このシートのどのプランと同期するかは、前回の同期の記録から
    pub(super) fn sheet_sync(&mut self, cx: &mut Context<Self>) {
        let same_sheet = self.meta.synced.as_ref().is_some_and(|s| Some(&s.spreadsheet_id) == self.sheet_id(cx).as_ref());
        let choice = match (&self.meta.sheet_plan, same_sheet) {
            (Some(id), true) => raid_room_sheets::PlanChoice::Existing(id.clone()),
            _ => raid_room_sheets::PlanChoice::Unknown(platform::random_token(8)),
        };
        self.sheet_sync_with(choice, cx);
    }

    pub(super) fn sheet_sync_with(&mut self, choice: raid_room_sheets::PlanChoice, cx: &mut Context<Self>) {
        // 書きかけの名前やメモも、この同期で書く
        self.commit_inputs(cx);
        // ほかのウィンドウで直される前の古い中身を、シートに書かない
        if self.check_disk() {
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
            raid_room_sheets::PlanChoice::Existing(id) if self.meta.sheet_plan.as_ref() == Some(id) => {
                self.meta.synced.as_ref().filter(|s| s.spreadsheet_id == sheets.id()).and_then(|s| Plan::from_json(&s.plan_json).ok())
            }
            _ => None,
        };
        let had_base = base.is_some();
        let joined = !had_base && matches!(choice, raid_room_sheets::PlanChoice::Existing(_));
        let link = self.history.link();
        // ほかのウィンドウで直された日程も、一緒に同期する
        self.save_room();
        // 部屋の日程と、その控え（このシートの部屋と同期したことがあるときだけ）
        let schedule = self.room.schedule.clone();
        let schedule_base = if self.room_id == sheets.id() { self.room.synced_schedule.clone() } else { None };
        let choices = self.sheets.choices.clone();
        let client = self.id_salt.clone();
        self.sheets.busy = Some(SheetBusy::Sync);
        self.sheets.clear_notices();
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
                        now: platform::now_secs(),
                        today: &platform::today(),
                        schedule: &schedule,
                        schedule_base: schedule_base.as_ref(),
                    };
                    raid_room_sheets::sync(&sheets, &book, &req)
                        .await
                        .map(|o| (o, Sent { sheet: sheets.id().to_string(), plan: local, schedule, had_base, joined, link }))
                })
                .await;
            this.update(cx, |this, cx| {
                this.sheets.busy = None;
                let mut done = false;
                match result {
                    Ok((raid_room_sheets::SyncOutcome::Done(r), sent)) => done = this.sheet_synced(*r, sent, cx),
                    Ok((raid_room_sheets::SyncOutcome::Conflicts(cs), _)) => {
                        this.sheets.confirm = Some(SheetConfirm::Conflicts(cs));
                    }
                    Ok((raid_room_sheets::SyncOutcome::ChoosePlan(ps), _)) => {
                        this.sheets.confirm = Some(SheetConfirm::ChoosePlan(ps));
                    }
                    Ok((raid_room_sheets::SyncOutcome::Busy(who), _)) => {
                        this.sheets.msg = Some(format!("ほかの人（{who}）が同期しています。少し待ってから、もう一度同期してください。"));
                    }
                    Err(e) => this.sheets.msg = Some(this.explain_sheet_error(&e)),
                }
                this.tell_sheet_result(done);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 同期の結果に気づけるようにする。シートのパネルを閉じていたら、下の帯とツールバーの印で知らせる（うまくいっただけなら何も出さない）
    pub(super) fn tell_sheet_result(&mut self, done: bool) {
        if self.selection == Selection::Sheets || (done && self.sheets.warnings.is_empty()) {
            return;
        }
        let Some(notice) = self.sheet_notice() else { return };
        self.sheets.unread = true;
        // 「保存に失敗」などが出ていたら、そちらを残す（同期の知らせはパネルで見られる）
        if !done || self.status.is_empty() {
            self.status = notice;
        }
    }

    /// 下の帯に出す、同期の知らせ。中身はパネルで読むので、長さの変わらない文にする
    fn sheet_notice(&self) -> Option<SharedString> {
        match self.sheets.warnings.len() {
            _ if self.sheets.confirm.is_some() => Some("同期の前に、選ぶものがあります".into()),
            0 => self.sheets.msg.clone().map(Into::into),
            n => Some(format!("同期の知らせが {n}件あります").into()),
        }
    }

    /// パネルを開いたら、赤い点と下の帯の知らせを消す（描画の最初に呼ぶ）
    pub(super) fn mark_sheet_read(&mut self) {
        if self.selection == Selection::Sheets
            && std::mem::take(&mut self.sheets.unread)
            && self.sheet_notice().as_ref() == Some(&self.status)
        {
            self.status = SharedString::default();
        }
    }

    /// 同期が終わった: 結果を取り込み、保存する。取り込めなければ false（理由は `SheetPanel::msg`）
    pub(super) fn sheet_synced(&mut self, r: raid_room_sheets::SyncReport, sent: Sent, cx: &mut Context<Self>) -> bool {
        self.sheets.clear_confirm();
        // 待つあいだに、つなぐ前（またはつないだあと）の内容へ戻していた: 今のプランは別のものなので、混ぜない
        if self.history.link() != sent.link {
            self.sheets.msg = Some("同期中に「元に戻す」をしたので、同期の結果は取り込みませんでした".into());
            return false;
        }
        // 打ちかけの名前や時刻などを、取り込みで入れ直して消さないように
        self.commit_inputs(cx);
        // 同期の最中にこのウィンドウで直したものは、同期の結果に足す（次の同期で書く）
        let (plan, mut notes) = match raid_room_sheets::rebase_plan(&self.skills, &sent.plan, &self.plan, &r.plan) {
            Ok(x) => x,
            Err(e) => {
                // 控えを変えていないので、もう一度同期すればそろう
                self.sheets.msg = Some(self.explain_sheet_error(&e));
                return false;
            }
        };
        // 同期の最中に直していなければ、知らせは同期のほうで済んでいる。初めてつないだときは、手元だけにあったものは「消された」のではない
        if sent.joined || self.plan.to_json() == sent.plan.to_json() {
            notes.clear();
        }
        let changed = plan.to_json() != self.plan.to_json();
        let saved = if !changed {
            self.persist(cx)
        } else if sent.had_base {
            // 「元に戻す」の記録にも、シートで直されたものを足す。
            // 同期の前の内容をそのまま戻すと、次の同期で、ほかの人の書いたものを消してしまう
            let skills = &self.skills;
            self.history.rebase(&plan, |old| raid_room_sheets::rebase_plan(skills, &sent.plan, old, &r.plan).ok().map(|x| x.0));
            self.plan = plan;
            self.names_stale();
            self.lanes.clear();
            self.persist(cx)
        } else if sent.joined {
            self.history.join(&plan, &self.sheet_link());
            self.plan = plan;
            self.names_stale();
            self.lanes.clear();
            self.persist(cx)
        } else {
            self.plan = plan;
            self.names_stale();
            self.lanes.clear();
            self.changed(cx)
        };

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
        // 控えのないとき（この PC で初めてこのシートのプランと同期した）は、シートの内容を取り込む
        if !sent.had_base && r.plan.to_json() != sent.plan.to_json() {
            msg.push("シートの内容にしました（前の内容は「元に戻す」で戻せます）。".into());
        }
        if self.meta.synced.as_ref().is_none_or(|s| s.spreadsheet_id != sent.sheet) {
            msg.push("メンバーにはスプレッドシートのリンクを送ってください（右のボタンでコピー）。".into());
        }

        // 控えは、プランを保存できたときだけ進める。控えだけが新しいと、ファイルの古いプランを読み直したときに、
        // シートで足されたものを「アプリで消した」と取り違えて、次の同期で消してしまう
        if saved {
            self.meta.sheet_plan = Some(r.plan_id);
            self.set_synced(sent.sheet.clone(), r.plan.to_json());
        }
        // 部屋（シート）の日程と名前
        let before = (self.room_id == raid_room_store::LOCAL_ROOM).then(|| self.room.schedule.clone());
        let (base, mine) = if self.room_id == sent.sheet {
            (sent.schedule, self.room.schedule.clone())
        } else {
            // この PC にもうある部屋なら、そのファイルの、まだ同期していない変更に足す。初めての部屋なら、今の日程を持っていく
            let now = std::mem::take(&mut self.room.schedule);
            match self.storage.read_room(&sent.sheet) {
                Some(room) => (room.synced_schedule.clone().unwrap_or_default(), room.schedule.clone()),
                None => (sent.schedule, now),
            }
        };
        // シートで名前が変わった人は、同期を待つあいだに答えた出欠と「自分」も、新しい名前にする
        let renames = if sent.had_base { sent.plan.renames_to(&r.plan) } else { Vec::new() };
        let (mut base, mut mine) = (base, mine);
        base.rename_members(&renames);
        mine.rename_members(&renames);
        self.days.history.rename_members(&sent.sheet, &renames);
        let (schedule, more) = raid_room_sheets::rebase_schedule(&base, &mine, &r.schedule);
        notes.extend(more);
        if self.room_id != sent.sheet {
            self.open_room(sent.sheet);
        }
        self.room = raid_room_store::Room { title: r.sheet_title, schedule, synced_schedule: Some(r.schedule) };
        self.save_room();
        let me = self.my_name().and_then(|me| renames.iter().find(|r| r.0 == me)).cloned();
        if let Some((old, new)) = me {
            self.rename_me(&old, &new);
        }
        if let Some(n) = before.map(|b| self.offer_left_behind(&b)).filter(|n| *n > 0) {
            msg.push(format!("つなぐ前の練習日 {n}件を、「日程」で足せます。"));
        }
        self.sheets.msg = Some(msg.join(""));
        let moved = self.rehome_drafts(cx);
        if moved > 0 {
            notes.push(format!("付ける先が消えた書きかけ {moved}件を、プラン全体のコメントの欄に移しました"));
        }
        self.sheets.warnings = Vec::new();
        for w in raid_room_sheets::notice_texts(&r.sheet_edits.warnings).into_iter().chain(r.notes).chain(notes) {
            // 同期の最中に直したものを合わせたときに、同じ知らせがもう一度出る
            if !self.sheets.warnings.contains(&w) {
                self.sheets.warnings.push(w);
            }
        }
        true
    }

    /// 今の、シートとのつながり
    pub(super) fn sheet_link(&self) -> history::Link {
        history::Link { sheet_plan: self.meta.sheet_plan.clone(), synced: self.meta.synced.clone() }
    }

    /// シートとのつながりを変える（シートのプランを取り込む前まで戻した・やり直した）。知らせる文を返す。
    /// 変えないと、取り込む前の別のプランが、次の同期で「アプリで直したもの」としてシートに書かれてしまう
    pub(super) fn set_sheet_link(&mut self, link: history::Link, cx: &mut Context<Self>) -> SharedString {
        self.commit_session_inputs(cx);
        let linked = link.synced.is_some();
        (self.meta.sheet_plan, self.meta.synced) = (link.sheet_plan, link.synced);
        self.storage.save_meta(&self.plan_id, &self.meta);
        let room = self.meta.synced.as_ref().map_or_else(|| raid_room_store::LOCAL_ROOM.to_string(), |s| s.spreadsheet_id.clone());
        if room != self.room_id {
            self.open_room(room);
        }
        self.sheets.forget();
        if linked {
            "シートとのつながりを戻しました".into()
        } else {
            "シートとのつながりを外しました。やり直すと戻ります".into()
        }
    }

    pub(super) fn set_synced(&mut self, spreadsheet_id: String, plan_json: String) {
        let s = raid_room_store::SyncedState { spreadsheet_id, plan_json };
        self.meta.synced = Some(s);
        self.storage.save_meta(&self.plan_id, &self.meta);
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
        let busy = self.sheets.busy;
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
        let mut panel = div().flex().flex_col().gap_3().child(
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
                                this.sheets.msg = Some("ログアウトしました".into());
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
                    .when_some(self.sheets.msg.clone(), |d, m| d.child(div().text_xs().child(m)));
            }
            AuthUi::LoggedIn(true) | AuthUi::NoLogin => {}
        }
        let _ = logged_in;
        let creating = busy == Some(SheetBusy::Create);
        let url_input =
            Input::new(&self.sheets.input).small().prefix(Icon::new(Ic::Link).size(px(13.0)).text_color(text_faint())).when(has_url, |i| {
                i.suffix(
                    div()
                        .flex()
                        .child(
                            Button::new("sheet-copy")
                                .xsmall()
                                .ghost()
                                .icon(Ic::Copy)
                                .tooltip("リンクをコピー（メンバーに送る用）")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(id) = this.sheet_id(cx) {
                                        let url = format!("https://docs.google.com/spreadsheets/d/{id}/edit");
                                        cx.write_to_clipboard(ClipboardItem::new_string(url));
                                        this.sheets.msg = Some("リンクをコピーしました".into());
                                        cx.notify();
                                    }
                                })),
                        )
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
                            if this.sheets.busy.is_none() {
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
                            if this.sheets.busy.is_none() {
                                this.sheet_sync(cx);
                            }
                        })),
                ),
            );
        }
        match self.sheets.confirm.clone() {
            Some(SheetConfirm::Conflicts(cs)) => panel = panel.child(self.render_conflicts(cs, cx)),
            Some(SheetConfirm::ChoosePlan(ps)) => panel = panel.child(self.render_choose_plan(ps, cx)),
            None => {}
        }
        if let Some(m) = self.sheets.msg.clone() {
            panel = panel.child(div().text_xs().child(m));
        }
        for w in self.sheets.warnings.clone() {
            // 1行目は起きたこと、2行目からはなくなったメモなどの中身
            let mut lines = w.lines().map(str::to_string);
            let text = div().flex_1().min_w_0().flex().flex_col().gap_0p5().child(lines.next().unwrap_or_default());
            panel = panel.child(
                div()
                    .flex()
                    .items_start()
                    .gap_1p5()
                    .text_xs()
                    .child(Icon::new(Ic::TriangleAlert).size(px(13.0)).mt_0p5().flex_none().text_color(warn()))
                    .child(text.children(lines.map(|l| div().text_color(text_dim()).child(l)))),
            );
        }
        panel
    }
}

impl PlannerView {
    /// ぶつかりを1つずつ選んでもらう（アプリの値 / シートの値）。全部選んだら、選んだ内容で同期する
    fn render_conflicts(&self, cs: Vec<raid_room_sheets::Conflict>, cx: &mut Context<Self>) -> impl IntoElement {
        let all_chosen = cs.iter().all(|c| self.sheets.choices.contains_key(&c.key));
        let mut list = div().flex().flex_col().gap_2();
        for (i, c) in cs.iter().enumerate() {
            let chosen = self.sheets.choices.get(&c.key).copied();
            let pick = |name: &'static str, label: String, choice: raid_room_sheets::Choice, cx: &mut Context<Self>| {
                let key = c.key.clone();
                Button::new(ElementId::Name(format!("{name}-{i}").into()))
                    .xsmall()
                    .label(label)
                    .when(chosen == Some(choice), |b| b.primary())
                    .when(chosen != Some(choice), |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sheets.choices.insert(key.clone(), choice);
                        cx.notify();
                    }))
            };
            list = list.child(
                div().flex().flex_col().gap_1().child(div().text_xs().text_color(text_main()).child(c.label.clone())).child(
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
                        this.sheets.clear_confirm();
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
                        this.sheets.confirm = None;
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
                        this.sheets.confirm = None;
                        this.sheet_sync_with(raid_room_sheets::PlanChoice::New(platform::random_token(8)), cx);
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
            raid_room_sheets::Error::Api(m) if is_access_error(m) && self.sheets.google.as_ref().is_some_and(|g| g.as_ref().is_ok_and(|g| g.user().is_some())) => {
                "このスプレッドシートを編集できません。シートの持ち主に、「共有」で「リンクを知っている全員」・「編集者」にしてもらうか、あなたの Google アカウントを編集者に追加してもらってください。\
                 （ログインのときに、スプレッドシートの許可のチェックを外した場合は、ログアウトしてログインし直してください）"
                    .into()
            }
            raid_room_sheets::Error::Api(m) if is_access_error(m) => {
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
