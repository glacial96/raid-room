//! プランの管理（一覧・切り替え・新規・複製・削除・名前の変更）。ツールバーのタイトルから開く。

use super::*;

impl PlannerView {
    /// プランを開く（今のプランは変更のたびに保存済み）。元に戻す履歴と選択は、プランごとにリセットする
    /// 取り込みや同期の途中は、プランを切り替えない（結果が別のプランに入ってしまうので）
    fn busy_with_plan(&mut self, cx: &mut Context<Self>) -> bool {
        let busy = self.importing || self.sheets.busy.is_some();
        if busy {
            self.status = "取り込み・同期が終わるまで、プランは切り替えられません".into();
            cx.notify();
        }
        busy
    }

    /// ほかのプランへ移る。今のプランに保存していない編集があれば、保存してから
    pub(super) fn open_plan(&mut self, id: String, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_inputs(cx);
        match self.save_before_leaving() {
            Ok(note) => {
                // 保存の失敗は `open_plan_file` が下の帯に出す。前のプランの知らせがあれば、並べる
                let saved = self.open_plan_file(id, plan, window, cx);
                if let Some(note) = note {
                    self.status = [Some(note), saved.err()].into_iter().flatten().collect::<Vec<_>>().join(" / ").into();
                }
            }
            Err(e) => {
                self.status = format!("今のプランを保存できないので、移りませんでした: {e}").into();
                cx.notify();
            }
        }
    }

    /// `plan` を `id` のファイルとして開き、保存する。保存できなければ、知らせを出して Err
    pub(super) fn open_plan_file(&mut self, id: String, plan: Plan, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.history.switch((&self.plan_id, &self.plan), (&id, &plan));
        self.plan_id = id;
        self.meta = self.storage.load_meta(&self.plan_id);
        // プランの部屋（つないでいるシート）の日程
        let room_id =
            self.meta.synced.as_ref().map(|s| s.spreadsheet_id.clone()).unwrap_or_else(|| raid_room_store::LOCAL_ROOM.to_string());
        self.open_room(room_id);
        self.plan = plan;
        self.selection = Selection::None;
        self.names_stale();
        self.confirm_delete = None;
        self.review_log = None;
        self.import_ask = None;
        // 前のプランについての知らせを残さない
        self.import_msg = None;
        self.status = SharedString::default();
        self.sheets.forget();
        let url = self.meta.sheet_url.clone();
        self.sheets.input.update(cx, |s, cx| s.set_value(url, window, cx));
        self.lanes.clear();
        self.h_off = 0.0;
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

    pub(super) fn refresh_plan_list(&mut self) {
        self.plan_list = self.storage.list_plans();
    }

    fn switch_plan(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.plan_id || self.busy_with_plan(cx) {
            return;
        }
        match self.storage.load_plan(&id) {
            Ok(plan) => self.open_plan(id, plan, window, cx),
            Err(e) => {
                self.status = format!("プランを読み込めませんでした: {e}").into();
                cx.notify();
            }
        }
    }

    /// 新しい空のプラン（攻撃なし、`size` 人の枠。ジョブは未定でロールだけ。あとで見出しから決める）
    pub(super) fn new_plan(&mut self, size: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) {
            return;
        }
        // 新しいプランは最新のパッチの定義で作る
        let mut plan =
            Plan { title: "新しいプラン".into(), game_version: self.skills.latest().game_version.clone(), ..Default::default() };
        for (name, role) in raid_room_core::party_template(size) {
            plan.add_member(name, Some(role));
        }
        self.open_plan(self.storage.new_plan_id(platform::now_secs()), plan, window, cx);
    }

    /// サンプルを新しいプランとして開く（今のプランは残す）
    pub(super) fn open_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) {
            return;
        }
        self.open_plan(self.storage.new_plan_id(platform::now_secs()), raid_room_store::sample_plan(), window, cx);
    }

    /// 今のプランを複製する（スプレッドシートとの結び付きは引き継がない）
    pub(super) fn duplicate_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) {
            return;
        }
        // 打ちかけの名前を確定してから写す（コピーに古い名前が付かないように）
        self.commit_inputs(cx);
        let mut plan = self.plan.clone();
        plan.title = format!("{}（コピー）", plan.title);
        self.open_plan(self.storage.new_plan_id(platform::now_secs()), plan, window, cx);
    }

    /// プランを削除する（一覧の行の「削除する」から。確認は行の中で出す）。今のプランなら別のプランを開く
    pub(super) fn delete_plan(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_delete = None;
        if self.busy_with_plan(cx) {
            return;
        }
        // 打ちかけの名前は、ファイルを消す前に確定しておく（消した後に保存されて、プランが復活しないように）
        self.commit_inputs(cx);
        self.storage.delete_plan_file(&id);
        self.history.forget(&id);
        if id != self.plan_id {
            self.refresh_plan_list();
            cx.notify();
            return;
        }
        // 消したプランの編集は、移る前に書き戻さない
        self.unsaved = false;
        let next = self.storage.list_plans().into_iter().find(|p| p.id != id);
        match next.and_then(|p| self.storage.load_plan_file(&p.id).map(|plan| (p.id, plan))) {
            Some((id, plan)) => self.open_plan(id, plan, window, cx),
            None => self.new_plan(8, window, cx),
        }
        self.status = "プランを削除しました".into();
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

    /// ツールバー左のタイトル。押すとプランの一覧と操作が開く
    pub(super) fn render_plan_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let list = self.plan_list.clone();
        let current = self.plan_id.clone();
        let room_id = self.room_id.clone();
        let confirm_delete = self.confirm_delete.clone();
        let title_input = self.plan_title.input.clone();
        let patch = self.plan_patch();
        let can_change_patch = self.skills.for_plan(&self.plan).is_some() && self.skills.versions().len() > 1;
        Popover::new("plan-menu")
            .anchor(Anchor::TopLeft)
            .trigger(
                Button::new("plan-menu-btn")
                    .ghost()
                    // 部屋 › プラン（日程の画面では部屋だけ）
                    .label(if self.mode == Mode::Schedule {
                        self.room_title()
                    } else {
                        format!("{} › {}", self.room_title(), self.plan.title)
                    })
                    .dropdown_caret(true)
                    .tooltip("プランの切り替え・新規・複製・削除"),
            )
            .on_open_change({
                let v = view.clone();
                move |open, _, cx| {
                    if *open {
                        v.update(cx, |this, cx| {
                            this.refresh_plan_list();
                            this.confirm_delete = None;
                            cx.notify();
                        });
                    }
                }
            })
            .content(move |_, _, _| {
                let mut rows = div().flex().flex_col().gap_0p5();
                // 部屋が2つ以上あるときだけ、部屋ごとに見出しを付けて分ける（P3）
                let groups = raid_room_store::group_by_room(&list, &room_id);
                let show_rooms = groups.len() > 1;
                for (room_title, plans) in groups {
                    if show_rooms {
                        rows = rows.child(div().px_2().pt_1().text_xs().text_color(text_dim()).child(room_title.to_string()));
                    }
                    for p in plans {
                        let is_cur = p.id == current;
                        // 削除の確認中の行は「『名前』を削除する / やめる」に置き換える（どれが消えるかをはっきりさせる）
                        if confirm_delete.as_deref() == Some(p.id.as_str()) {
                            let (v_yes, v_no, id) = (view.clone(), view.clone(), p.id.clone());
                            rows = rows.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .px_2()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(danger().opacity(0.12))
                                    .child(div().text_xs().child(format!("「{}」を削除します。元に戻せません。", p.title)))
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
                                                    .on_click(move |_, window, cx| {
                                                        v_yes.update(cx, |this, cx| this.delete_plan(id.clone(), window, cx))
                                                    }),
                                            )
                                            .child(Button::new("plan-delete-no").xsmall().ghost().label("やめる").on_click(
                                                move |_, _, cx| {
                                                    v_no.update(cx, |this, cx| {
                                                        this.confirm_delete = None;
                                                        cx.notify();
                                                    })
                                                },
                                            )),
                                    ),
                            );
                            continue;
                        }
                        let id = p.id.clone();
                        let v = view.clone();
                        let v_del = view.clone();
                        let del_id = p.id.clone();
                        rows = rows.child(
                            div()
                                .id(SharedString::from(format!("plan-{}", p.id)))
                                .test_support()
                                .flex()
                                .items_start()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|d| d.bg(surface_hover()))
                                .when(is_cur, |d| d.bg(surface()))
                                .child(
                                    Icon::new(if is_cur { Ic::CircleCheck } else { Ic::Circle })
                                        .size(px(13.0))
                                        .mt(px(3.0))
                                        .text_color(if is_cur { accent() } else { text_faint() }),
                                )
                                .child(div().flex_1().min_w_0().child(p.title.clone()))
                                .child(
                                    Button::new(SharedString::from(format!("plan-del-{}", p.id)))
                                        .xsmall()
                                        .ghost()
                                        .icon(Ic::Trash)
                                        .tooltip("このプランを削除")
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            v_del.update(cx, |this, cx| {
                                                this.confirm_delete = Some(del_id.clone());
                                                cx.notify();
                                            })
                                        }),
                                )
                                .on_click(move |_, window, cx| v.update(cx, |this, cx| this.switch_plan(id.clone(), window, cx))),
                        );
                    }
                }
                let (v1, v2) = (view.clone(), view.clone());
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_1()
                    .w(px(320.0))
                    .child(bound::commit_on_click_out(
                        view.clone(),
                        &title_input,
                        Input::new(&title_input).small().prefix(Icon::new(Ic::Pencil).size(px(12.0)).text_color(text_faint())),
                    ))
                    // スキル定義のパッチ（変えるのは右パネルで、一覧を見てから）
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1()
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
                    .child(div().id("plan-list").max_h(px(300.0)).overflow_y_scroll().child(rows))
                    .child(div().h(px(1.0)).bg(line()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("plan-new")
                                    .xsmall()
                                    .ghost()
                                    .icon(Ic::FilePlus)
                                    .label("新規 8人")
                                    .tooltip("攻撃なし、MT/ST/H1/H2/D1〜D4 の8枠（ジョブ未定）の新しいプラン")
                                    .on_click({
                                        let v = v1.clone();
                                        move |_, window, cx| v.update(cx, |this, cx| this.new_plan(8, window, cx))
                                    }),
                            )
                            .child(
                                Button::new("plan-new-4")
                                    .xsmall()
                                    .ghost()
                                    .icon(Ic::FilePlus)
                                    .label("4人")
                                    .tooltip("攻撃なし、MT/H1/D1/D2 の4枠（ジョブ未定）の新しいプラン。枠はあとで足す・消すができます")
                                    .on_click(move |_, window, cx| v1.update(cx, |this, cx| this.new_plan(4, window, cx))),
                            )
                            .child(
                                Button::new("plan-dup")
                                    .xsmall()
                                    .ghost()
                                    .icon(Ic::Copy)
                                    .label("複製")
                                    .tooltip("今のプランをコピーして新しいプランにする")
                                    .on_click(move |_, window, cx| v2.update(cx, |this, cx| this.duplicate_plan(window, cx))),
                            ),
                    )
            })
    }
}
