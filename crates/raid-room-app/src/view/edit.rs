//! データの更新と編集の操作（再計算、保存、元に戻す、移動・削除、名前の確定、メンバーの表示）

use super::*;

impl PlannerView {
    // ─── データ更新 ───

    pub(super) fn refresh(&mut self) {
        // プランを入れ替えた・元に戻したなどでパッチが変わっていれば、そのパッチの定義にする
        self.pick_book();
        // 読み込み・元に戻すなどでプランを入れ替えても、ID の末尾の文字列は付けておく
        if self.plan.id_salt != self.id_salt {
            self.plan.id_salt = self.id_salt.clone();
        }
        self.conflicts = conflicts(&self.plan, &self.book).into_iter().map(|c| (c.placement_id, c.available_at)).collect();
        // いないメンバーの非表示の印は捨てる（中身を置き換えたとき、同じ ID の新しいメンバーが隠れないように）
        let ids: Vec<String> = self.plan.members.iter().map(|m| m.id.clone()).collect();
        self.meta.hidden_members.retain(|h| ids.contains(h));
        if self.meta.hidden_members.len() >= ids.len() {
            self.meta.hidden_members.clear();
        }
        self.hp = self
            .plan
            .events
            .iter()
            .filter_map(|e| raid_room_core::worst_survival(&self.plan, &self.book, e).map(|s| (e.id.clone(), s)))
            .collect();
        // HP の判定を出さないときは、倒れる見込みの攻撃も「軽減が足りない攻撃」に数える（今までどおり）
        self.lethal = if self.ui.show_hp {
            self.plan.events.iter().filter(|e| self.hp.get(&e.id).is_some_and(|s| s.lethal())).map(|e| e.id.clone()).collect()
        } else {
            Vec::new()
        };
        self.shortfalls = raid_room_core::shortfalls(&self.plan, &self.book)
            .into_iter()
            .filter(|e| !self.lethal.contains(&e.id))
            .map(|e| e.id.clone())
            .collect();
        self.refresh_review();
        self.refresh_live();
        let t_min = self.plan.events.iter().map(|e| e.time).fold(0.0f32, f32::min);
        self.t0 = (t_min - 10.0).min(-10.0);
        let mut lanes = HashMap::new();
        for m in &self.plan.members {
            let order: Vec<&Skill> = self.book.for_member(m);
            let mut used: Vec<String> = order
                .iter()
                .filter(|s| !self.ui.mit_only || matches!(s.kind, Kind::Mit | Kind::Barrier | Kind::Invuln))
                .filter(|s| self.plan.placements.iter().any(|p| p.member_id == m.id && p.skill_id == s.id))
                .map(|s| s.id.clone())
                .collect();
            // ドラッグ中などでレーンが消えないよう、既存レーンは保持
            if let Some(prev) = self.lanes.get(&m.id) {
                for id in prev {
                    if !used.contains(id) && self.drag.is_some() {
                        used.push(id.clone());
                    }
                }
            }
            lanes.insert(m.id.clone(), used);
        }
        self.lanes = lanes;
        // ドラッグ中は割り当てを固定して、チップが列を飛び回らないようにする
        if self.compact() && self.drag.is_none() {
            self.pack();
        }
    }

    /// 圧縮表示: 時間が重ならない配置を同じレーンに詰める（効果時間とチップの高さで判定）
    pub(super) fn pack(&mut self) {
        let chip_sec = self.chip_h() / self.pps;
        let gap_sec = 3.0 / self.pps;
        let label_sec = 14.0 / self.pps;
        self.packed.clear();
        self.packed_lanes.clear();
        for m in &self.plan.members {
            let visible = self.lanes.get(&m.id).cloned().unwrap_or_default();
            let mut items: Vec<(f32, f32, &str)> = self
                .plan
                .placements
                .iter()
                .filter(|p| p.member_id == m.id && visible.contains(&p.skill_id))
                .filter_map(|p| {
                    let skill = self.book.get(&p.skill_id)?;
                    let mut end = p.time + skill.duration.max(chip_sec) + gap_sec;
                    if self.conflicts.contains_key(&p.id) {
                        end = end.max(p.time + chip_sec + label_sec + gap_sec);
                    }
                    Some((p.time, end, p.id.as_str()))
                })
                .collect();
            items.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut lane_end: Vec<f32> = Vec::new();
            for (start, end, id) in items {
                let lane = match lane_end.iter().position(|e| *e <= start) {
                    Some(i) => i,
                    None => {
                        lane_end.push(f32::MIN);
                        lane_end.len() - 1
                    }
                };
                lane_end[lane] = end;
                self.packed.insert(id.to_string(), lane);
            }
            self.packed_lanes.insert(m.id.clone(), lane_end.len());
        }
    }

    /// 変更を元に戻す記録に積んで、保存する。保存できたら true
    pub(super) fn changed(&mut self, cx: &mut Context<Self>) -> bool {
        // 変更前の状態を履歴に積む
        let prev = std::mem::replace(&mut self.committed, self.plan.clone());
        if prev.to_json() != self.plan.to_json() {
            self.undo_stack.push(prev);
            if self.undo_stack.len() > 200 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
        self.persist(cx)
    }

    /// 画面の計算をやり直して保存する。保存できたら true
    pub(super) fn persist(&mut self, cx: &mut Context<Self>) -> bool {
        // 消えた配置・攻撃・メンバーを選択したままにしない（存在しないものへのコメントを作らないように）
        let gone = match &self.selection {
            Selection::Placement(id) => self.plan.placement(id).is_none(),
            Selection::Event(id) => self.plan.event(id).is_none(),
            Selection::Member(id) => self.plan.member(id).is_none(),
            _ => false,
        };
        if gone {
            self.selection = Selection::None;
        }
        self.refresh();
        let mut saved = false;
        // ほかのウィンドウが同じプランを直していたら、読み直すまで保存しない（黙って上書きしない）
        if !self.disk_changed {
            match self.storage.save_plan_checked(&self.plan_id, &self.plan, self.disk_text.as_deref()) {
                Ok(text) => {
                    self.disk_text = Some(text);
                    self.status = SharedString::default();
                    saved = true;
                }
                Err(raid_room_store::SaveError::ChangedElsewhere) => self.disk_changed = true,
                Err(raid_room_store::SaveError::Io(e)) => self.status = format!("保存に失敗: {e}").into(),
            }
        }
        cx.notify();
        saved
    }

    /// ファイルがほかのウィンドウで直されていないかを見る。直されていたら知らせを出す
    pub(super) fn check_disk(&mut self) -> bool {
        self.disk_changed |=
            raid_room_store::changed_elsewhere(self.disk_text.as_deref(), self.storage.plan_file_text(&self.plan_id).as_deref());
        self.disk_changed
    }

    /// ほかのウィンドウで直されたプランを読み直す。このウィンドウの、保存していない編集は、読んだものに足す
    pub(super) fn reload_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_event_name(cx);
        self.commit_member_name(cx);
        self.commit_plan_title(cx);
        match self.storage.load_plan(&self.plan_id) {
            Ok(disk) => {
                let base = self.disk_text.as_deref().and_then(|t| Plan::from_json(t).ok());
                let (plan, notes) = base
                    .and_then(|b| raid_room_sheets::rebase_plan(&self.skills, &b, &self.plan, &disk).ok())
                    .unwrap_or((disk, Vec::new()));
                let id = self.plan_id.clone();
                self.open_plan(id, plan, window, cx);
                self.status = [vec!["ほかのウィンドウで直された内容を読み直しました".to_string()], notes].concat().join("。").into();
            }
            Err(e) => {
                self.status = format!("プランを読み込めませんでした: {e}").into();
                cx.notify();
            }
        }
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(prev) = self.undo_stack.pop() else { return };
        self.redo_stack.push(std::mem::replace(&mut self.plan, prev));
        self.committed = self.plan.clone();
        self.lanes.clear();
        self.names_stale();
        self.persist(cx);
        self.status = SharedString::default();
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.redo_stack.pop() else { return };
        self.undo_stack.push(std::mem::replace(&mut self.plan, next));
        self.committed = self.plan.clone();
        self.lanes.clear();
        self.names_stale();
        self.persist(cx);
        self.status = SharedString::default();
    }

    pub(super) fn snap(&self, t: f32) -> f32 {
        let near = self.plan.events.iter().map(|e| e.time).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()));
        match near {
            Some(e) if (e - t).abs() <= 1.0 => e,
            _ => t.round(),
        }
    }

    pub(super) fn y_of(&self, t: f32) -> f32 {
        (t - self.t0) * self.pps
    }

    pub(super) fn time_at_window_y(&self, y: Pixels) -> f32 {
        let b = self.body_bounds.get();
        (f32::from(y) - f32::from(b.origin.y)) / self.pps + self.t0
    }

    pub(super) fn lane_count(&self, member_id: &str) -> usize {
        if self.compact() {
            return self.packed_lanes.get(member_id).copied().unwrap_or(0).max(2);
        }
        self.lanes.get(member_id).map_or(0, |l| l.len()).max(MIN_LANES) + 1
    }

    pub(super) fn lane_w(&self) -> f32 {
        if self.ui.fit_all {
            // 「全員」: 表示中のメンバーが画面の幅に収まるよう、列を少しだけ（22〜30px）縮める
            let members = self.visible_members();
            let lanes: usize = members.iter().map(|m| self.lane_count(&m.id)).sum();
            let fixed = members.len() as f32 * (self.memo_w() + COL_PAD * 2.0);
            let avail = f32::from(self.body_bounds.get().size.width) - LEFT_W - fixed;
            if lanes > 0 && avail > 0.0 {
                return (avail / lanes as f32).clamp(22.0, LANE_W_ICON);
            }
            return LANE_W_ICON;
        }
        if self.icon_only() { LANE_W_ICON } else { LANE_W_NAME }
    }

    /// チップの高さ（圧縮の詰め方もこれで決める）。「全員」も通常のアイコン表示と同じ大きさ。
    /// 列幅には左右されない（列幅は詰め方で決まるので、ここが列幅で変わると詰め方と列幅が互いに揺れる）
    pub(super) fn chip_h(&self) -> f32 {
        if self.icon_only() { 24.0 } else { 20.0 }
    }

    /// メンバー列のメモ欄に本文を出すか（隠したとき・「全員」のときはコメントのアイコンだけ）
    pub(super) fn memo_text(&self) -> bool {
        self.ui.show_notes && !self.ui.fit_all
    }

    /// メンバー列の右端にあるメモ欄の幅
    pub(super) fn memo_w(&self) -> f32 {
        if self.memo_text() { 132.0 } else { 18.0 }
    }

    pub(super) fn column_width(&self, member_id: &str) -> f32 {
        self.lane_count(member_id) as f32 * self.lane_w() + self.memo_w() + COL_PAD * 2.0
    }

    pub(super) fn save_ui(&mut self, cx: &mut Context<Self>) {
        self.storage.save_ui_settings(&self.ui);
        self.lanes.clear();
        self.refresh();
        self.set_h_off(self.h_off);
        cx.notify();
    }

    pub(super) fn set_dark(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.dark = dark;
        theme::set_dark(dark);
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        theme::apply_component_colors(cx);
        self.save_ui(cx);
    }

    /// 圧縮表示か（「全員」のときは常に圧縮）
    pub(super) fn compact(&self) -> bool {
        self.ui.compact || self.ui.fit_all
    }

    /// アイコンのみの表示か（「全員」のときは常にアイコンのみ）
    pub(super) fn icon_only(&self) -> bool {
        self.ui.icon_only || self.ui.fit_all
    }

    /// 時間軸に出すメンバー（表示メニューで隠した人を除く）
    pub(super) fn visible_members(&self) -> Vec<&raid_room_core::Member> {
        self.plan.members.iter().filter(|m| !self.meta.hidden_members.contains(&m.id)).collect()
    }

    /// メンバーの表示・非表示を切り替える（全員は隠せない）
    pub(super) fn toggle_member_visible(&mut self, member_id: &str, cx: &mut Context<Self>) {
        let hidden = &mut self.meta.hidden_members;
        if let Some(i) = hidden.iter().position(|h| h == member_id) {
            hidden.remove(i);
        } else if self.plan.members.len() > hidden.len() + 1 {
            hidden.push(member_id.to_string());
        }
        self.storage.save_meta(&self.plan_id, &self.meta);
        self.set_h_off(self.h_off);
        cx.notify();
    }

    /// 右パネルを出すか。何も選んでいなくて、知らせることもないときは畳んで時間軸を広げる
    pub(super) fn side_visible(&self) -> bool {
        // スキルを置く案内は、攻撃があってスキルがまだないときだけ（攻撃もなければ、攻撃の列に案内が出る）
        // 日程・直前の回の画面では、選んだものがあるときだけ
        if self.mode != Mode::Plan {
            return self.selection != Selection::None;
        }
        self.selection != Selection::None
            || !self.conflicts.is_empty()
            // このアプリにないパッチのプラン（概要に警告を出す）
            || self.skills.for_plan(&self.plan).is_none()
            // ほかのウィンドウで同じプランが直された（概要に読み直すボタンを出す）
            || self.disk_changed
            || (self.plan.placements.is_empty() && !self.plan.events.is_empty())
    }

    pub(super) fn members_width(&self) -> f32 {
        self.visible_members().iter().map(|m| self.column_width(&m.id)).sum::<f32>()
    }

    pub(super) fn viewport_members_width(&self) -> f32 {
        (f32::from(self.body_bounds.get().size.width) - LEFT_W).max(1.0)
    }

    pub(super) fn max_h_off(&self) -> f32 {
        (self.members_width() - self.viewport_members_width()).max(0.0)
    }

    pub(super) fn set_h_off(&mut self, v: f32) {
        self.h_off = v.clamp(0.0, self.max_h_off());
    }

    /// 時刻の表示（通し時間 + フェーズ内時間）
    pub(super) fn time_label(&self, t: f32) -> (String, Option<String>) {
        let rel = self.plan.phase_at(t).filter(|ph| ph.start > 0.0).map(|ph| format!("{} {}", ph.name, format_time(t - ph.start)));
        (format_time(t), rel)
    }

    pub(super) fn tanks(&self) -> Vec<(String, String)> {
        self.plan.members.iter().filter(|m| m.is_tank()).map(|m| (m.id.clone(), m.name.clone())).collect()
    }

    /// 今選んでいるものについたコメントの対象
    pub(super) fn comment_target(&self) -> CommentTarget {
        match &self.selection {
            Selection::Placement(id) => CommentTarget::Placement(id.clone()),
            Selection::Event(id) => CommentTarget::Event(id.clone()),
            Selection::Slot { member_id, time } => CommentTarget::Member { member: member_id.clone(), time: *time },
            Selection::None
            | Selection::Notes
            | Selection::Member(_)
            | Selection::Import
            | Selection::Sheets
            | Selection::Patch
            | Selection::Mine
            | Selection::Session(_) => CommentTarget::Plan,
        }
    }

    /// 返信・編集の相手が、今表示しているコメントのものでなければ（選び直した・消えたなど）新しいコメントに戻す
    pub(super) fn effective_comment_mode(&self) -> CommentMode {
        let target = self.comment_target();
        let ok = |id: &str| self.plan.comments.iter().any(|c| c.id == id && c.target == target);
        match &self.comment_mode {
            CommentMode::Reply(id) | CommentMode::Edit(id) if !ok(id) => CommentMode::New,
            m => m.clone(),
        }
    }

    pub(super) fn set_comment_mode(&mut self, mode: CommentMode, window: &mut Window, cx: &mut Context<Self>) {
        let text = match &mode {
            CommentMode::Edit(id) => self.plan.comments.iter().find(|c| &c.id == id).map(|c| c.body.clone()).unwrap_or_default(),
            _ if matches!(self.effective_comment_mode(), CommentMode::Edit(_)) => String::new(),
            _ => self.comment_input.read(cx).value().to_string(),
        };
        let placeholder = mode.placeholder();
        self.comment_mode = mode;
        self.comment_input.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// コメント欄の入力を、選んでいるものに合わせて入れ替える（描画の最初と、送る前に呼ぶ）。
    /// 書きかけは対象ごとに取っておく。別の攻撃や別のプランに付かないように、また、戻ってきたら続きを書けるように
    pub(super) fn sync_comment_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = (self.plan_id.clone(), self.comment_target());
        if self.comment_for == now {
            return;
        }
        let body = self.comment_input.read(cx).value().to_string();
        let left = std::mem::replace(&mut self.comment_for, now.clone());
        let mode = std::mem::replace(&mut self.comment_mode, CommentMode::New);
        if !body.trim().is_empty() {
            self.comment_drafts.push((left, mode, body));
        }
        let draft = self.comment_drafts.iter().position(|d| d.0 == now).map(|i| self.comment_drafts.remove(i));
        let (mode, body) = draft.map_or((CommentMode::New, String::new()), |(_, m, b)| (m, b));
        let placeholder = mode.placeholder();
        self.comment_mode = mode;
        self.comment_input.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(body, window, cx);
        });
    }

    pub(super) fn submit_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_comment_draft(window, cx);
        let body = self.comment_input.read(cx).value().trim().to_string();
        let mode = self.effective_comment_mode();
        // 書き直していたコメントから選び直した: 入力欄に残った古い本文を新しいコメントにしない
        if matches!(self.comment_mode, CommentMode::Edit(_)) && mode == CommentMode::New {
            self.set_comment_mode(CommentMode::New, window, cx);
            return;
        }
        if body.is_empty() && !matches!(mode, CommentMode::Edit(_)) {
            return;
        }
        let author = self.author.clone();
        match &mode {
            CommentMode::New => {
                let target = self.comment_target();
                self.plan.add_comment(target, &author, &body);
            }
            CommentMode::Reply(id) => {
                self.plan.add_reply(id, &author, &body);
            }
            // 空にして確定したら、書き直しをやめる（消すのはごみ箱のボタンで）
            CommentMode::Edit(id) => {
                if !body.is_empty()
                    && let Some(c) = self.plan.comments.iter_mut().find(|c| &c.id == id)
                {
                    c.body = body;
                }
            }
        }
        self.set_comment_mode(CommentMode::New, window, cx);
        self.comment_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.changed(cx);
    }

    pub(super) fn delete_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        self.plan.remove_comment(id);
        self.changed(cx);
    }

    /// 画面上の y 位置の時刻を動かさずにズームする
    pub(super) fn zoom_at(&mut self, factor: f32, window_y: Pixels) {
        let t = self.time_at_window_y(window_y);
        let new_pps = (self.pps * factor).clamp(2.0, 40.0);
        if new_pps == self.pps {
            return;
        }
        let b = self.body_bounds.get();
        let offset = f32::from(self.scroll.offset().y);
        let view_top = f32::from(b.origin.y) - offset;
        let mouse_rel = f32::from(window_y) - view_top;
        self.pps = new_pps;
        self.refresh();
        let y = ((t - self.t0) * new_pps - mouse_rel).max(0.0);
        self.scroll.set_offset(point(px(0.0), px(-y)));
    }

    pub(super) fn scroll_to_time(&mut self, t: f32) {
        let y = (self.y_of(t) - 200.0).max(0.0);
        self.scroll.set_offset(point(px(0.0), px(-y)));
    }

    pub(super) fn move_selected(&mut self, delta: f32, cx: &mut Context<Self>) {
        match self.selection.clone() {
            Selection::Placement(id) => {
                if let Some(p) = self.plan.placement_mut(&id) {
                    p.time = ((p.time + delta) * 10.0).round() / 10.0;
                }
                self.changed(cx);
            }
            Selection::Event(id) => {
                // 攻撃に合わせて置いたスキル（前後1秒にあって、いちばん近い攻撃がこの攻撃のもの）も一緒に動かす。
                // どれを動かすかは最初に動かしたときに決める（動かすたびに拾い直すと、隣の攻撃のスキルまで巻き込むので）
                let Some(old) = self.plan.event(&id).map(|e| e.time) else { return };
                let group = match &self.event_move_group {
                    Some((gid, ids)) if *gid == id => ids.clone(),
                    _ => {
                        let ids: Vec<String> = self
                            .plan
                            .placements
                            .iter()
                            .filter(|p| (p.time - old).abs() <= 1.05)
                            .filter(|p| {
                                let nearest =
                                    self.plan.events.iter().min_by(|a, b| (a.time - p.time).abs().total_cmp(&(b.time - p.time).abs()));
                                nearest.is_some_and(|e| e.id == id)
                            })
                            .map(|p| p.id.clone())
                            .collect();
                        self.event_move_group = Some((id.clone(), ids.clone()));
                        ids
                    }
                };
                let round = |t: f32| (t * 10.0).round() / 10.0;
                for p in self.plan.placements.iter_mut().filter(|p| group.contains(&p.id)) {
                    p.time = round(p.time + delta);
                }
                if let Some(e) = self.plan.event_mut(&id) {
                    e.time = round(e.time + delta);
                }
                self.plan.sort();
                self.changed(cx);
            }
            _ => {}
        }
    }

    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        match self.selection.clone() {
            Selection::Placement(id) => {
                self.plan.remove_placement(&id);
            }
            Selection::Event(id) => {
                self.plan.remove_event(&id);
            }
            _ => return,
        }
        self.selection = Selection::None;
        self.changed(cx);
    }

    /// 攻撃の名前の入力を確定する（Enter か、入力欄から離れたとき、別の攻撃を選んだとき）。
    /// 入力欄が結び付いている攻撃に書き込む（選択が別の攻撃に移った後でも取り違えない）
    pub(super) fn commit_event_name(&mut self, cx: &mut Context<Self>) {
        let Some((id, name)) = self.event_name.edit(cx) else { return };
        self.event_name.committed(name.clone());
        if let Some(e) = self.plan.event_mut(&id) {
            e.name = name;
            self.changed(cx);
        }
    }

    /// メンバーの名前の入力を確定する
    pub(super) fn commit_member_name(&mut self, cx: &mut Context<Self>) {
        let Some((id, name)) = self.member_name.edit(cx) else { return };
        self.member_name.committed(name.clone());
        if let Some(m) = self.plan.members.iter_mut().find(|m| m.id == id) {
            // 日程の出欠は名前で結ぶので、部屋の出欠の名前も変える（docs/specs/schedule.md の R4）
            let old = std::mem::replace(&mut m.name, name.clone());
            self.rename_in_schedule(&old, &name);
            self.rename_me(&old, &name);
            self.changed(cx);
        }
    }

    /// メンバーのジョブを変える。使えなくなったスキルを消したら、その件数を知らせる
    /// ジョブを未定に戻す（ロールだけの枠か、空き枠にする）
    pub(super) fn set_member_slot_role(&mut self, member_id: &str, role: Option<raid_room_core::SlotRole>, cx: &mut Context<Self>) {
        let removed = self.plan.set_member_slot_role(&self.book, member_id, role);
        self.lanes.clear();
        self.changed(cx);
        if removed > 0 {
            self.status = format!("ジョブを未定にしたので、置けなくなったスキルを {removed} 件消しました（元に戻すで戻せます）").into();
        }
    }

    /// 枠を足す（選んでいる枠のすぐ右に、空き枠を）。足した枠を選ぶ
    pub(super) fn add_member_after(&mut self, member_id: &str, cx: &mut Context<Self>) {
        let n = self.plan.members.len() + 1;
        let id = self.plan.add_member(&format!("枠{n}"), None);
        if let Some(i) = self.plan.members.iter().position(|m| m.id == member_id) {
            let m = self.plan.members.pop().expect("added");
            self.plan.members.insert(i + 1, m);
        }
        self.selection = Selection::Member(id);
        self.lanes.clear();
        self.changed(cx);
    }

    /// 枠を消す（割り当てとメモも消える。元に戻すで戻せる）
    pub(super) fn remove_member(&mut self, member_id: &str, cx: &mut Context<Self>) {
        let n = self.plan.placements.iter().filter(|p| p.member_id == member_id).count();
        if !self.plan.remove_member(member_id) {
            return;
        }
        self.meta.hidden_members.retain(|h| h != member_id);
        self.selection = Selection::None;
        self.lanes.clear();
        self.changed(cx);
        if n > 0 {
            self.status = format!("枠を消しました（割り当て {n} 件も消えました。元に戻すで戻せます）").into();
        }
    }

    pub(super) fn set_member_job(&mut self, member_id: &str, job: &str, cx: &mut Context<Self>) {
        let removed = self.plan.set_member_job(&self.book, member_id, job);
        self.lanes.clear();
        self.changed(cx);
        if removed > 0 {
            self.status = format!("ジョブを変えたので、使えなくなったスキルを {removed} 件消しました（元に戻すで戻せます）").into();
        }
    }

    /// 名前の入力欄を、選んでいるもの（攻撃・メンバー・プラン）に合わせる（描画の最初に呼ぶ）。
    /// 結び付け直す前に、打ちかけの内容を前の対象に確定する
    pub(super) fn sync_name_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 別のものを選んだら、攻撃と一緒に動かすスキルは決め直す
        if self.event_move_group.as_ref().is_some_and(|(gid, _)| self.selection != Selection::Event(gid.clone())) {
            self.event_move_group = None;
        }
        if let Selection::Event(id) = self.selection.clone()
            && !self.event_name.is_bound_to(&id)
        {
            self.commit_event_name(cx);
            let name = self.plan.event(&id).map(|e| e.name.clone()).unwrap_or_default();
            self.event_name.bind(id, name, window, cx);
        }
        if let Selection::Member(id) = self.selection.clone()
            && !self.member_name.is_bound_to(&id)
        {
            self.commit_member_name(cx);
            let name = self.plan.member(&id).map(|m| m.name.clone()).unwrap_or_default();
            self.member_name.bind(id, name, window, cx);
        }
        self.sync_session_inputs(window, cx);
        self.sync_comment_draft(window, cx);
        if !self.plan_title.is_bound_to(&self.plan_id.clone()) {
            self.commit_plan_title(cx);
            let (id, title) = (self.plan_id.clone(), self.plan.title.clone());
            self.plan_title.bind(id, title, window, cx);
        }
    }

    /// プラン側が入れ替わった（元に戻す・やり直し・読み込み）ので、名前の入力欄を入れ直す
    pub(super) fn names_stale(&mut self) {
        self.event_move_group = None;
        self.event_name.mark_stale();
        self.member_name.mark_stale();
        self.plan_title.mark_stale();
        for b in self.session_inputs.iter_mut() {
            b.mark_stale();
        }
    }
}
