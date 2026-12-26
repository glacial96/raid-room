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
        self.confirm_delete = false;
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
        self.room_people = self.room.people.clone();
        for p in self.plan_list.iter().filter(|p| p.room == self.room_id && p.id != self.plan_id) {
            // 同期してから変えていない軽減表の人は、控えにいる
            if !self.room.people.is_empty() && !p.unsynced {
                continue;
            }
            if let Some(plan) = self.storage.load_plan_file(&p.id) {
                schedule::add_people(&plan, self.storage.load_meta(&p.id).synced.as_ref(), &mut self.room_people);
            }
            if self.room_id == raid_room_store::LOCAL_ROOM {
                break;
            }
        }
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
        let mut plan = raid_room_core::blank_plan(size, &self.skills.latest().game_version);
        if self.room_id != raid_room_store::LOCAL_ROOM {
            raid_room_core::seat_people(&mut plan, &self.room_roster());
        }
        self.add_plan(plan, false, cx)
    }

    /// サンプルを新しいプランとして開く（見本なので、部屋には出さない）
    pub(super) fn open_sample(&mut self, cx: &mut Context<Self>) {
        if !self.busy_with_plan(cx) {
            self.add_plan(raid_room_store::sample_plan(), true, cx);
        }
    }

    /// 今のプランを、同じ場所（部屋か「自分だけ」）に複製する
    pub(super) fn duplicate_plan(&mut self, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) {
            return;
        }
        // 打ちかけの名前を確定してから写す（コピーに古い名前が付かないように）
        self.commit_inputs(cx);
        let mut plan = self.plan.clone();
        plan.title = format!("{}（コピー）", plan.title);
        self.add_plan(plan, !self.plan_is_in_room(), cx);
    }

    /// 今のプランを部屋から外す準備。同期したことがあれば、次の同期でシートからも消す
    fn leave_room(&mut self) {
        let left = self.meta.sheet_plan.take().zip(self.meta.synced.take());
        if let Some((id, synced)) = left.filter(|(_, s)| s.spreadsheet_id == self.room_id) {
            self.room.removed.push(raid_room_store::RemovedPlan { id, plan_json: synced.plan_json });
            self.save_room();
        }
    }

    /// 今のプランを、部屋に出す・「自分だけ」に移す
    pub(super) fn share_plan(&mut self, share: bool, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) || share == self.plan_is_in_room() {
            return;
        }
        let hidden_members = std::mem::take(&mut self.meta.hidden_members);
        if share {
            let mut meta = raid_room_store::PlanMeta { hidden_members, ..self.room_meta() };
            // 外したことをまだ同期していなければ、外さなかったことにする（ほかの人の手元で、消えて別のものが増えないように）
            let left = self.meta.sheet_plan.take();
            if let Some(i) = self.room.removed.iter().position(|r| Some(&r.id) == left.as_ref()) {
                let r = self.room.removed.remove(i);
                self.save_room();
                let synced = raid_room_store::SyncedState { spreadsheet_id: self.room_id.clone(), plan_json: r.plan_json };
                (meta.sheet_plan, meta.synced) = (Some(r.id), Some(synced));
            }
            self.meta = meta;
        } else {
            let sheet_plan = self.meta.sheet_plan.clone();
            self.leave_room();
            self.meta = raid_room_store::PlanMeta { hidden_members, sheet_plan, ..private_meta() };
        }
        self.storage.save_meta(&self.plan_id, &self.meta);
        self.refresh_plan_list();
        cx.notify();
    }

    /// 今のプランを削除する（確認はメニューの中で出す）。別のプランを開く
    pub(super) fn delete_plan(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete = false;
        if self.busy_with_plan(cx) {
            return;
        }
        // 打ちかけの名前は、ファイルを消す前に確定しておく（消した後に保存されて、プランが復活しないように）
        self.commit_inputs(cx);
        let id = self.plan_id.clone();
        if self.plan_is_in_room() {
            self.leave_room();
        }
        self.storage.delete_plan_file(&id);
        self.history.forget(&id);
        // 消したプランの編集は、移る前に書き戻さない
        self.unsaved = false;
        self.refresh_plan_list();
        if !self.open_any_plan(cx) {
            self.close_plan();
        }
        self.status = "軽減表を削除しました".into();
        cx.notify();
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
            None => self.room_id != raid_room_store::LOCAL_ROOM && self.new_plan(8, cx),
        }
    }

    /// プランの名前の入力を確定する（Enter か、入力欄から離れたとき）。結び付いているのが今のプランのときだけ
    pub(super) fn commit_plan_title(&mut self, cx: &mut Context<Self>) {
        let Some((id, title)) = self.plan_title.edit(cx) else { return };
        if id != self.plan_id {
            return;
        }
        self.plan_title.committed(title.clone());
        self.plan.title = title;
        self.changed(cx);
        self.refresh_plan_list();
    }

    /// ツールバー左の、軽減表の名前。押すと、この軽減表の操作が開く
    pub(super) fn render_plan_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let confirm = self.confirm_delete;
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
                    this.confirm_delete = false;
                    cx.notify();
                })
            })
            .content(move |_, _, cx| {
                let menu = sidebar::Menu { view: view.clone(), popover: cx.entity() };
                type Act = fn(&mut PlannerView, &mut Context<PlannerView>);
                let item = |id: &'static str, icon: Ic, label: &'static str, tip: &'static str, act: Act| {
                    sidebar::menu_item(id, icon, label)
                        .when(!tip.is_empty(), |b| b.tooltip(tip))
                        .on_click(menu.act(move |this, _, cx| act(this, cx)))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .w(px(280.0))
                    .child(bound::menu_field(
                        view.clone(),
                        Input::new(&title_input).small().prefix(Icon::new(Ic::Pencil).size(px(12.0)).text_color(text_faint())),
                    ))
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
                    .child(item("plan-dup", Ic::Copy, "複製", "", |this, cx| this.duplicate_plan(cx)))
                    .when(has_room && !shared, |d| {
                        d.child(item(
                            "plan-share",
                            Ic::Users,
                            "部屋に出す",
                            "次の同期で、部屋のみんなに見えるようになります",
                            |this, cx| this.share_plan(true, cx),
                        ))
                    })
                    .when(shared, |d| {
                        let tip = "次の同期で、部屋から外れます";
                        d.child(item("plan-private", Ic::Lock, "自分だけにする", tip, |this, cx| this.share_plan(false, cx)))
                    })
                    .when(!confirm, |d| {
                        let ask = view.clone();
                        d.child(sidebar::menu_item("plan-delete", Ic::Trash, "削除").on_click(move |_, _, cx| {
                            ask.update(cx, |this, cx| {
                                this.confirm_delete = true;
                                cx.notify();
                            })
                        }))
                    })
                    .when(confirm, |d| {
                        let text = if shared {
                            "元に戻せません。次の同期で、部屋からも消えます。"
                        } else {
                            "元に戻せません。"
                        };
                        let no = view.clone();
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
                                        .child(
                                            Button::new("plan-delete-yes")
                                                .xsmall()
                                                .danger()
                                                .icon(Ic::Trash)
                                                .label("削除する")
                                                .on_click(menu.act(|this, _, cx| this.delete_plan(cx))),
                                        )
                                        .child(Button::new("plan-delete-no").xsmall().ghost().label("やめる").on_click(move |_, _, cx| {
                                            no.update(cx, |this, cx| {
                                                this.confirm_delete = false;
                                                cx.notify();
                                            })
                                        })),
                                ),
                        )
                    })
            })
    }
}

/// 「自分だけ」のプランの付属情報
pub(super) fn private_meta() -> raid_room_store::PlanMeta {
    raid_room_store::PlanMeta { room: Some(raid_room_store::LOCAL_ROOM.into()), ..Default::default() }
}
