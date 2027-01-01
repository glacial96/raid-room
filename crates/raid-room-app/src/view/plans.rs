//! 軽減表（プラン）の管理（切り替え・新規・複製・削除・名前の変更・部屋に出す）。一覧は左の列（[`super::sidebar`]）。

use super::*;

impl PlannerView {
    /// 取り込みや同期の途中は、プランを切り替えない（結果が別のプランに入ってしまうので）
    pub(super) fn busy_with_plan(&mut self, cx: &mut Context<Self>) -> bool {
        let busy = self.importing || self.sheets.busy.is_some();
        if busy {
            self.status = "取り込み・同期が終わるまで、軽減表と部屋は切り替えられません".into();
            cx.notify();
        }
        busy
    }

    /// ほかのプランへ移る。今のプランに保存していない編集があれば、保存してから。移れなければ false
    pub(super) fn open_plan(&mut self, id: String, plan: Plan, cx: &mut Context<Self>) -> bool {
        self.commit_inputs(cx);
        match self.save_before_leaving() {
            Ok(note) => {
                // 保存の失敗は `open_plan_file` が下の帯に出す。前のプランの知らせがあれば、並べる
                let saved = self.open_plan_file(id, plan, cx);
                if !self.mode.has_plan() {
                    self.mode = Mode::Plan;
                }
                if let Some(note) = note {
                    self.status = [Some(note), saved.err()].into_iter().flatten().collect::<Vec<_>>().join(" / ").into();
                }
                true
            }
            Err(e) => {
                self.status = format!("今の軽減表を保存できないので、移りませんでした: {e}").into();
                cx.notify();
                false
            }
        }
    }

    /// `plan` を `id` のファイルとして開き、保存する。保存できなければ、知らせを出して Err
    pub(super) fn open_plan_file(&mut self, id: String, plan: Plan, cx: &mut Context<Self>) -> Result<(), String> {
        self.history.switch((&self.plan_id, &self.plan), (&id, &plan));
        self.plan_id = id;
        self.meta = self.storage.load_meta(&self.plan_id);
        // 「自分だけ」のプランは、部屋にいるまま開く
        if self.meta.room_id() != raid_room_store::LOCAL_ROOM && self.meta.room_id() != self.room_id {
            self.open_room(self.meta.room_id().to_string());
        }
        self.plan = plan;
        self.selection = Selection::None;
        self.names_stale();
        self.confirm_delete = None;
        self.review_log = None;
        self.import_ask = None;
        // 前のプランについての知らせを残さない
        self.import_msg = None;
        self.status = SharedString::default();
        self.board.lanes.clear();
        self.board.h_off = 0.0;
        self.refresh();
        self.ui.current_plan = self.plan_id.clone();
        self.disk_changed = false;
        self.storage.save_ui_settings(&self.ui);
        let saved = self.storage.save_plan_file(&self.plan_id, &self.plan).map_err(|e| format!("保存に失敗: {e}"));
        if let Err(e) = &saved {
            self.status = e.clone().into();
        }
        self.unsaved = saved.is_err();
        // 書けなくても、`plan` は今のファイルの内容から作ったものなので、次に合わせるときの元になる
        self.disk_text = self.storage.plan_file_text(&self.plan_id);
        self.refresh_plan_list();
        cx.notify();
        saved
    }

    /// 左の列に出す一覧を読み直す
    pub(super) fn refresh_plan_list(&mut self) {
        self.plan_list = self.storage.list_plans();
    }

    /// 左の列に並べる順の軽減表（`private` なら「自分だけ」、そうでなければ今いる部屋のもの）
    pub(super) fn plans_shown(&self, private: bool) -> Vec<&raid_room_store::PlanEntry> {
        let local = raid_room_store::LOCAL_ROOM;
        if private || self.room_id == local {
            raid_room_store::plans_in(&self.plan_list, local, &self.ui.private_order)
        } else {
            raid_room_store::plans_in(&self.plan_list, &self.room_id, &self.room.order)
        }
    }

    /// 軽減表 `id` を、左の列の `to` 番目（0 から。多すぎれば最後）に動かす。部屋の順は、次の同期でみんなに届く
    pub(super) fn move_plan(&mut self, id: &str, private: bool, to: usize, cx: &mut Context<Self>) {
        let mut ids: Vec<String> = self.plans_shown(private).iter().map(|p| p.id.clone()).collect();
        let Some(from) = ids.iter().position(|x| x == id) else { return };
        let to = to.min(ids.len() - 1);
        if from == to {
            return;
        }
        let id = ids.remove(from);
        ids.insert(to, id);
        if private || self.room_sheet().is_none() {
            self.ui.private_order = ids;
            self.save_ui(cx);
        } else {
            (self.room.order, self.room.order_changed) = (ids, true);
            self.save_room();
        }
        cx.notify();
    }

    /// 開いているプランが、今いる部屋のものか（部屋に入っていないときは、「自分だけ」のもの）
    pub(super) fn plan_is_in_room(&self) -> bool {
        self.meta.room_id() == self.room_id
    }

    pub(super) fn switch_plan(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.plan_id {
            if !self.mode.has_plan() {
                self.set_mode(Mode::Plan, window, cx);
            }
            return;
        }
        if self.busy_with_plan(cx) {
            return;
        }
        match self.storage.load_plan(&id) {
            Ok(plan) => {
                self.open_plan(id, plan, cx);
            }
            Err(e) => {
                self.status = format!("軽減表を読み込めませんでした: {e}").into();
                cx.notify();
            }
        }
    }

    /// `plan` を、今いる部屋（`private` なら「自分だけ」）に足して開く
    pub(super) fn add_plan(&mut self, plan: Plan, private: bool, cx: &mut Context<Self>) -> bool {
        let id = self.storage.new_plan_id(platform::now_secs());
        self.storage.save_meta(&id, &if private { private_meta() } else { self.room_meta() });
        let opened = self.open_plan(id.clone(), plan, cx);
        if !opened {
            self.storage.delete_plan_file(&id);
        } else if !private {
            self.drop_untouched(&id, cx);
        }
        opened
    }

    /// 今いる部屋に足すプランの付属情報
    fn room_meta(&self) -> raid_room_store::PlanMeta {
        let shared = self.room_id != raid_room_store::LOCAL_ROOM;
        raid_room_store::PlanMeta {
            room: Some(self.room_id.clone()),
            // シートの中の ID は、先に決めておく。同期の途中で終わっても、次の同期で二重に足さないように
            sheet_plan: shared.then(|| platform::random_token(8)),
            ..Default::default()
        }
    }

    /// 新しい空のプラン（攻撃なし、`size` 人の枠。ジョブは未定でロールだけ。あとで見出しから決める）
    pub(super) fn new_plan(&mut self, size: usize, cx: &mut Context<Self>) -> bool {
        if self.busy_with_plan(cx) {
            return false;
        }
        // 新しいプランは最新のパッチの定義で作る
        let plan = raid_room_core::blank_plan(size, &self.skills.latest().game_version);
        self.add_plan(plan, false, cx)
    }

    /// サンプルを新しいプランとして開く（見本なので、部屋には出さない）
    pub(super) fn open_sample(&mut self, cx: &mut Context<Self>) {
        if !self.busy_with_plan(cx) {
            self.add_plan(raid_room_store::sample_plan(), true, cx);
        }
    }

    /// 軽減表 `id`（開いていなくてもよい）の付属情報
    fn meta_of(&self, id: &str) -> raid_room_store::PlanMeta {
        if id == self.plan_id { self.meta.clone() } else { self.storage.load_meta(id) }
    }

    /// 軽減表 `id` を、同じ場所（部屋か「自分だけ」）に複製して開く
    pub(super) fn duplicate_plan(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) {
            return;
        }
        // 打ちかけの名前を確定してから写す（コピーに古い名前が付かないように）
        self.commit_inputs(cx);
        let plan = if id == self.plan_id { Ok(self.plan.clone()) } else { self.storage.load_plan(id) };
        match plan {
            Ok(mut plan) => {
                plan.title = format!("{}（コピー）", plan.title);
                self.add_plan(plan, self.meta_of(id).room_id() != self.room_id, cx);
            }
            Err(e) => {
                self.status = format!("軽減表を読み込めませんでした: {e}").into();
                cx.notify();
            }
        }
    }

    /// プランを部屋から外す準備。同期したことがあれば、次の同期でシートからも消す
    fn leave_room(&mut self, meta: &mut raid_room_store::PlanMeta) {
        let left = meta.sheet_plan.take().zip(meta.synced.take());
        if let Some((id, synced)) = left.filter(|(_, s)| s.spreadsheet_id == self.room_id) {
            self.room.removed.push(raid_room_store::RemovedPlan { id, plan_json: synced.plan_json });
            self.save_room();
        }
    }

    /// 軽減表 `id` を、部屋に出す・「自分だけ」に移す
    pub(super) fn share_plan(&mut self, id: &str, share: bool, cx: &mut Context<Self>) {
        let mut old = self.meta_of(id);
        if self.busy_with_plan(cx) || share == (old.room_id() == self.room_id) {
            return;
        }
        let hidden_members = std::mem::take(&mut old.hidden_members);
        let meta = if share {
            let mut meta = raid_room_store::PlanMeta { hidden_members, ..self.room_meta() };
            // 外したことをまだ同期していなければ、外さなかったことにする（ほかの人の手元で、消えて別のものが増えないように）
            if let Some(i) = self.room.removed.iter().position(|r| Some(&r.id) == old.sheet_plan.as_ref()) {
                let r = self.room.removed.remove(i);
                self.save_room();
                let synced = raid_room_store::SyncedState { spreadsheet_id: self.room_id.clone(), plan_json: r.plan_json };
                (meta.sheet_plan, meta.synced) = (Some(r.id), Some(synced));
            }
            meta
        } else {
            let sheet_plan = old.sheet_plan.clone();
            self.leave_room(&mut old);
            raid_room_store::PlanMeta { hidden_members, sheet_plan, ..private_meta() }
        };
        self.storage.save_meta(id, &meta);
        if id == self.plan_id {
            self.meta = meta;
            self.persist(cx);
        }
        if share {
            self.drop_untouched(id, cx);
        }
        self.refresh_plan_list();
        cx.notify();
    }

    /// 軽減表 `id` を削除する（確認はメニューの中で出す）。開いているものなら、別のプランを開く
    pub(super) fn delete_plan(&mut self, id: &str, cx: &mut Context<Self>) {
        self.confirm_delete = None;
        self.row_menu = None;
        if self.busy_with_plan(cx) {
            return;
        }
        // 打ちかけの名前は、ファイルを消す前に確定しておく（消した後に保存されて、プランが復活しないように）
        self.commit_inputs(cx);
        self.remove_plan(id);
        if id == self.plan_id {
            self.leave_deleted(cx);
        }
        self.status = "軽減表を削除しました".into();
        cx.notify();
    }

    /// 軽減表 `id` のファイルを消す。部屋のものなら、次の同期で部屋からも消す
    fn remove_plan(&mut self, id: &str) {
        let mut meta = self.meta_of(id);
        if meta.room_id() == self.room_id {
            self.leave_room(&mut meta);
        }
        self.storage.delete_plan_file(id);
        self.history.forget(id);
        self.refresh_plan_list();
    }

    /// 開いていた軽減表を消したあと、別のものを開く
    fn leave_deleted(&mut self, cx: &mut Context<Self>) {
        // 消したプランの編集は、移る前に書き戻さない
        self.unsaved = false;
        if !self.open_any_plan(cx) {
            self.close_plan();
        }
    }

    /// 軽減表 `id` が、アプリが作った空のもののままか。開いているものは、画面とファイル（ほかのウィンドウが直したかもしれない）の両方を見る
    pub(super) fn is_untouched(&self, id: &str, cx: &App) -> bool {
        let version = &self.skills.latest().game_version;
        self.storage.load_plan(id).is_ok_and(|p| p.is_untouched(version))
            && (id != self.plan_id || self.plan.is_untouched(version))
            && !self.has_draft(id, cx)
    }

    /// 部屋に軽減表 `added` が入ったので、アプリが作ったまま手つかずの空の軽減表を消す
    fn drop_untouched(&mut self, added: &str, cx: &App) {
        // 同期の途中に消すと、その結果と食い違う。次に追加したときに消す
        if self.sheets.busy.is_some() || self.room_id == raid_room_store::LOCAL_ROOM {
            return;
        }
        let ids: Vec<String> = self.plan_list.iter().filter(|p| p.room == self.room_id && p.id != added).map(|p| p.id.clone()).collect();
        for id in ids {
            if id != self.plan_id && self.storage.load_meta(&id).auto && self.is_untouched(&id, cx) {
                self.remove_plan(&id);
            }
        }
    }

    /// ほかの人が部屋から消した手つかずの空の軽減表を、「自分だけ」に残さずに消す。見ている画面は変えない
    pub(super) fn forget_untouched(&mut self, ids: &[String], cx: &mut Context<Self>) {
        for id in ids {
            self.storage.delete_plan_file(id);
            self.history.forget(id);
        }
        self.refresh_plan_list();
        if ids.contains(&self.plan_id) {
            let (mode, selection) = (self.mode, self.selection.clone());
            self.leave_deleted(cx);
            if mode != Mode::Plan || selection == Selection::Sheets {
                (self.mode, self.selection) = (mode, selection);
            }
        }
    }

    /// 開いているプランがない状態にする（部屋に入っていなくて、「自分だけ」のプランもない）
    fn close_plan(&mut self) {
        (self.plan_id, self.plan, self.meta) = (String::new(), Plan::default(), Default::default());
        self.disk_text = None;
        self.disk_changed = false;
        self.names_stale();
        self.selection = Selection::None;
        self.refresh();
        self.mode = Mode::Start;
    }

    /// 部屋のプランのうち、最後に触ったものを開く。部屋に1つもなければ作る（日程も、軽減表と一緒に同期するため）。
    /// 部屋に入っていなくて、「自分だけ」のプランもなければ false
    pub(super) fn open_any_plan(&mut self, cx: &mut Context<Self>) -> bool {
        let last = self.plan_list.iter().filter(|p| p.room == self.room_id);
        match last.map(|p| p.id.clone()).find_map(|id| self.storage.load_plan_file(&id).map(|p| (id, p))) {
            Some((id, plan)) => self.open_plan(id, plan, cx),
            None if self.room_id == raid_room_store::LOCAL_ROOM || !self.new_plan(8, cx) => false,
            None => {
                self.meta.auto = true;
                self.storage.save_meta(&self.plan_id, &self.meta);
                true
            }
        }
    }

    /// 開いていない軽減表の名前を変える。消したあとなら何もしない
    fn rename_closed_plan(&mut self, id: &str, title: String, cx: &mut Context<Self>) {
        let was = self.storage.plan_file_text(id);
        let Ok(mut plan) = self.storage.load_plan(id) else { return };
        let before = plan.clone();
        plan.title = title;
        match self.storage.save_plan_checked(id, &plan, was.as_deref()) {
            Ok(_) => self.history.changed_closed(id, before, &plan),
            Err(raid_room_store::SaveError::Io(e)) => self.status = format!("名前を保存できませんでした: {e}").into(),
            // 読んだ直後に、ほかのウィンドウが直した
            Err(raid_room_store::SaveError::ChangedElsewhere) => {
                self.status = "ほかのウィンドウで直されたので、名前を変えませんでした。もう一度変えてください".into()
            }
        }
        self.refresh_plan_list();
        cx.notify();
    }

    /// プランの名前の入力を確定する（Enter か、入力欄から離れたとき）
    pub(super) fn commit_plan_title(&mut self, cx: &mut Context<Self>) {
        let Some((id, title)) = self.plan_title.edit(cx) else { return };
        self.plan_title.committed(title.clone());
        if id != self.plan_id {
            self.rename_closed_plan(&id, title, cx);
            return;
        }
        self.plan.title = title;
        self.changed(cx);
        self.refresh_plan_list();
    }

    /// 軽減表 `id` の削除の確認を出していれば、その文
    pub(super) fn delete_warning(&self, id: &str) -> Option<&'static str> {
        self.confirm_delete.as_deref().filter(|c| *c == id)?;
        let room = self.plans_shown(false);
        let shared = self.room_id != raid_room_store::LOCAL_ROOM && room.iter().any(|p| p.id == id);
        Some(match shared {
            // 消しても同じ名前のものが出るので、消えなかったように見える
            true if room.len() == 1 => "元に戻せません。部屋の最後の1つなので、代わりに空の軽減表を作ります。",
            true => "元に戻せません。次の同期で、部屋からも消えます。",
            false => "元に戻せません。",
        })
    }

    /// ツールバー左の、軽減表の名前。押すと、この軽減表の操作が開く
    pub(super) fn render_plan_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let id = self.plan_id.clone();
        let confirm = self.delete_warning(&id);
        let title_input = self.plan_title.input.clone();
        let patch = self.plan_patch();
        let can_change_patch = self.skills.for_plan(&self.plan).is_some() && self.skills.versions().len() > 1;
        let has_room = self.room_id != raid_room_store::LOCAL_ROOM;
        let shared = has_room && self.plan_is_in_room();
        let menu = view.clone();
        Popover::new("plan-menu")
            .anchor(Anchor::TopLeft)
            .trigger(
                Button::new("plan-menu-btn")
                    .ghost()
                    .max_w(px(320.0))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(self.plan.title.clone()))
                    .dropdown_caret(true)
                    .tooltip("この軽減表の名前・複製・削除"),
            )
            .on_open_change(move |_, _, cx| {
                menu.update(cx, |this, cx| {
                    this.confirm_delete = None;
                    cx.notify();
                })
            })
            .content(move |_, _, cx| {
                let menu = sidebar::Menu { view: view.clone(), popover: cx.entity() };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .w(px(280.0))
                    .child(title_field(view.clone(), &title_input))
                    // スキル定義のパッチ（変えるのは右パネルで、一覧を見てから）
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(text_dim())
                            .child(Icon::new(Ic::Tag).size(px(12.0)))
                            .child(div().flex_1().child(format!("パッチ {patch}")))
                            .when(can_change_patch, |d| {
                                let v = view.clone();
                                d.child(
                                    Button::new("plan-patch").xsmall().ghost().icon(Ic::ArrowRightLeft).tooltip("パッチを変える").on_click(
                                        move |_, _, cx| {
                                            v.update(cx, |this, cx| {
                                                this.patch_target = None;
                                                this.selection = Selection::Patch;
                                                cx.notify();
                                            })
                                        },
                                    ),
                                )
                            }),
                    )
                    .child(div().h(px(1.0)).bg(line()))
                    .child(plan_actions(&menu, &id, has_room, shared, confirm))
            })
    }
}

/// 「自分だけ」のプランの付属情報
pub(super) fn private_meta() -> raid_room_store::PlanMeta {
    raid_room_store::PlanMeta { room: Some(raid_room_store::LOCAL_ROOM.into()), ..Default::default() }
}

/// 軽減表の名前の欄（上の帯の名前 ▾ と、左の列の「…」で使う）
pub(super) fn title_field(view: Entity<PlannerView>, input: &Entity<InputState>) -> Div {
    let pencil = Icon::new(Ic::Pencil).size(px(12.0)).text_color(text_faint());
    bound::menu_field(view, Input::new(input).small().prefix(pencil))
}

/// 軽減表 `id` の操作（複製・部屋に出す / 自分だけにする・削除）。上の帯の名前 ▾ と、左の列の「…」で同じものを出す。
/// `confirm` があれば、その文で削除の確認を出す
pub(super) fn plan_actions(menu: &sidebar::Menu, id: &str, has_room: bool, shared: bool, confirm: Option<&'static str>) -> Div {
    type Act = fn(&mut PlannerView, &str, &mut Context<PlannerView>);
    let act = |act: Act| {
        let id = id.to_string();
        menu.act(move |this, _, cx| act(this, &id, cx))
    };
    let item = |name: &'static str, icon: Ic, label: &'static str, tip: &'static str, f: Act| {
        sidebar::menu_item(name, icon, label).when(!tip.is_empty(), |b| b.tooltip(tip)).on_click(act(f))
    };
    let ask = |to: Option<String>| {
        let view = menu.view.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.confirm_delete = to.clone();
                cx.notify();
            })
        }
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(item("plan-dup", Ic::Copy, "複製", "", |this, id, cx| this.duplicate_plan(id, cx)))
        .when(has_room && !shared, |d| {
            let tip = "次の同期で、部屋のみんなに見えるようになります";
            d.child(item("plan-share", Ic::Users, "部屋に出す", tip, |this, id, cx| this.share_plan(id, true, cx)))
        })
        .when(shared, |d| {
            let tip = "次の同期で、部屋から外れます";
            d.child(item("plan-private", Ic::Lock, "自分だけにする", tip, |this, id, cx| this.share_plan(id, false, cx)))
        })
        .when(confirm.is_none(), |d| d.child(sidebar::menu_item("plan-delete", Ic::Trash, "削除").on_click(ask(Some(id.to_string())))))
        .when_some(confirm, |d, text| {
            let yes = Button::new("plan-delete-yes").xsmall().danger().icon(Ic::Trash).label("削除する");
            let no = Button::new("plan-delete-no").xsmall().ghost().label("やめる");
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .bg(danger().opacity(0.12))
                    .child(div().text_xs().child(text))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(yes.on_click(act(|this, id, cx| this.delete_plan(id, cx))))
                            .child(no.on_click(ask(None))),
                    ),
            )
        })
}
