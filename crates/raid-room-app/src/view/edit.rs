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
        // いないメンバーの非表示の印は捨てる（中身を置き換えたとき、同じ ID の新しいメンバーが隠れないように）
        let ids: Vec<String> = self.plan.members.iter().map(|m| m.id.clone()).collect();
        self.meta.hidden_members.retain(|h| ids.contains(h));
        if self.meta.hidden_members.len() >= ids.len() {
            self.meta.hidden_members.clear();
        }
        self.board.refresh(&self.plan, &self.book, &self.ui, self.drag.is_some(), None);
        self.refresh_review();
        self.refresh_live();
    }

    /// 変更を元に戻す記録に積んで、保存する。保存できたら true
    pub(super) fn changed(&mut self, cx: &mut Context<Self>) -> bool {
        self.history.record(&self.plan);
        self.persist(cx)
    }

    /// 画面の計算をやり直して保存する。保存できたら true
    pub(super) fn persist(&mut self, cx: &mut Context<Self>) -> bool {
        // 消えた配置・攻撃・メンバーを選択したままにしない（存在しないものへのコメントを作らないように）
        self.drop_stale_selection();
        self.refresh();
        if self.plan_id.is_empty() {
            return true; // 開いているプランがない（初めの画面）
        }
        let mut saved = false;
        // ほかのウィンドウが同じプランを直していたら、合わせるまで保存しない（黙って上書きしない。`disk.rs`）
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
        self.unsaved = !saved;
        self.close_told = false;
        cx.notify();
        saved
    }

    /// Ctrl+Z: 見えている画面のものだけを戻す（日程の画面で、見えない軽減表を変えないように）
    pub(super) fn undo_here(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Plan => self.undo(cx),
            Mode::Schedule => self.undo_schedule(cx),
            Mode::Start | Mode::Review | Mode::Log => {}
        }
    }

    pub(super) fn redo_here(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Plan => self.redo(cx),
            Mode::Schedule => self.redo_schedule(cx),
            Mode::Start | Mode::Review | Mode::Log => {}
        }
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let step = self.history.undo(&self.plan);
        if step.is_some() {
            // 戻したのに「差し替えました」が残らないように
            self.import_msg = None;
        }
        self.go_to(step, cx);
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        let step = self.history.redo(&self.plan);
        self.go_to(step, cx);
    }

    /// 元に戻す・やり直しの先のプランにする
    fn go_to(&mut self, moved: Option<history::Moved>, cx: &mut Context<Self>) {
        let Some(history::Moved { plan, blocked }) = moved else { return };
        self.plan = plan;
        self.board.lanes.clear();
        self.names_stale();
        if self.persist(cx) {
            self.status = if blocked { history::KEPT.into() } else { SharedString::default() };
        }
    }

    pub(super) fn snap(&self, t: f32) -> f32 {
        let near = self.plan.events.iter().map(|e| e.time).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()));
        match near {
            Some(e) if (e - t).abs() <= 1.0 => e,
            _ => t.round(),
        }
    }

    pub(super) fn save_ui(&mut self, cx: &mut Context<Self>) {
        self.storage.save_ui_settings(&self.ui);
        self.board.lanes.clear();
        self.refresh();
        self.set_h_off(self.shown_board().h_off);
        cx.notify();
    }

    pub(super) fn set_dark(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.dark = dark;
        theme::set_dark(dark);
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        theme::apply_component_colors(cx);
        self.save_ui(cx);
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
        self.refresh_live();
        self.set_h_off(self.shown_board().h_off);
        cx.notify();
    }

    /// 右パネルを出すか。何も選んでいなくて、知らせることもないときは畳んで時間軸を広げる
    pub(super) fn side_visible(&self) -> bool {
        // スキルを置く案内は、攻撃があってスキルがまだないときだけ（攻撃もなければ、攻撃の列に案内が出る）
        // 軽減表のほかの画面では、選んだものがあるときだけ
        if self.mode != Mode::Plan {
            return self.selection != Selection::None;
        }
        self.selection != Selection::None
            || !self.board.conflicts.is_empty()
            // このアプリにないパッチのプラン（概要に警告を出す）
            || self.skills.for_plan(&self.plan).is_none()
            || (self.plan.placements.is_empty() && !self.plan.events.is_empty())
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
            | Selection::NewSessions
            | Selection::Session(_)
            | Selection::LogEvent(_)
            | Selection::LogUse(_) => CommentTarget::Plan,
        }
    }

    pub(super) fn move_selected(&mut self, delta: f32, cx: &mut Context<Self>) {
        // 時刻の欄に打ちかけがあれば、それを確定してから動かす
        if !self.commit_time(cx) {
            return;
        }
        self.move_by(&self.selection.clone(), delta, cx);
    }

    /// 攻撃・スキルの時刻を動かす
    pub(super) fn move_by(&mut self, what: &Selection, delta: f32, cx: &mut Context<Self>) {
        match what.clone() {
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
        // 部屋にいる人の名前にしたのは、その人との交代（交代のボタンと同じ）。前の人の出欠はそのまま
        let person = self.swap_choices().into_iter().find(|p| p.name == name);
        let swap = person.is_some();
        if let Some(p) = person.filter(|_| self.plan_is_in_room() && self.plan.members.iter().all(|m| m.name != name)) {
            self.replace_member(&id, &p, cx);
            return;
        }
        if let Some(m) = self.plan.members.iter_mut().find(|m| m.id == id) {
            // 日程の出欠は名前で結ぶので、部屋の出欠の名前も変える（docs/specs/schedule.md の R4）。
            // 部屋にいるあいだに「自分だけ」の軽減表を直しても、部屋のことは変えない
            let old = std::mem::replace(&mut m.name, name.clone());
            if self.plan_is_in_room() && !swap {
                self.rename_in_schedule(&old, &name);
                self.rename_me(&old, &name);
            }
            self.changed(cx);
            // この軽減表だけの代わりの人のつもりで書くと、本人の名前と出欠が変わったことに気づけない
            if self.plan_is_in_room() && !swap && self.room.people.iter().any(|p| p.name == old) {
                self.status = format!("部屋のメンバー「{old}」の名前を「{name}」に変えました（元に戻すで戻せます）").into();
            }
        }
    }

    /// ジョブを未定に戻す（ロールだけの枠か、空き枠にする）
    pub(super) fn set_member_slot_role(&mut self, member_id: &str, role: Option<raid_room_core::SlotRole>, cx: &mut Context<Self>) {
        let removed = self.plan.set_member_slot_role(&self.book, member_id, role);
        self.board.lanes.clear();
        self.changed(cx);
        if removed > 0 {
            self.status = format!("ジョブを未定にしたので、置けなくなったスキルを {removed} 件消しました（元に戻すで戻せます）").into();
        }
    }

    /// 枠に入る人を、部屋のほかのメンバーに替える（ジョブもその人のふだんのもの）。使えなくなったスキルを消したら知らせる
    pub(super) fn replace_member(&mut self, member_id: &str, person: &raid_room_core::Person, cx: &mut Context<Self>) {
        self.commit_inputs(cx);
        let seat = person.seat();
        self.plan.change_person(member_id, &seat.name);
        self.names_stale();
        if seat.job.is_empty() {
            self.set_member_slot_role(member_id, seat.slot_role, cx);
        } else {
            self.set_member_job(member_id, &seat.job, cx);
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
        self.board.lanes.clear();
        self.changed(cx);
    }

    /// 枠を消す（割り当てとメモも消える。元に戻すで戻せる）
    pub(super) fn remove_member(&mut self, member_id: &str, cx: &mut Context<Self>) {
        let n = self.plan.placements.iter().filter(|p| p.member_id == member_id).count();
        let aimed = self.plan.placements.iter().filter(|p| p.member_id != member_id && p.target.as_deref() == Some(member_id)).count();
        let before = self.plan.clone();
        if !self.plan.remove_member(member_id) {
            return;
        }
        let retake = self.retake_note(&before);
        self.meta.hidden_members.retain(|h| h != member_id);
        self.selection = Selection::None;
        self.board.lanes.clear();
        self.changed(cx);
        let gone = (n > 0).then(|| format!("割り当て {n} 件も消えました"));
        let turned = (aimed > 0).then(|| format!("この枠に向けたスキル {aimed} 件は対象が外れました"));
        let more: Vec<String> = gone.into_iter().chain(turned).chain(retake).collect();
        if !more.is_empty() {
            self.status = format!("枠を消しました（{}。元に戻すで戻せます）", more.join("。")).into();
        }
    }

    pub(super) fn set_member_job(&mut self, member_id: &str, job: &str, cx: &mut Context<Self>) {
        let before = self.plan.clone();
        let removed = self.plan.set_member_job(&self.book, member_id, job);
        let retake = self.retake_note(&before);
        self.board.lanes.clear();
        self.changed(cx);
        let gone = (removed > 0).then(|| format!("使えなくなったスキルを {removed} 件消しました"));
        let more: Vec<String> = gone.into_iter().chain(retake).collect();
        if !more.is_empty() {
            self.status = format!("ジョブを変えたので、{}（元に戻すで戻せます）", more.join("。")).into();
        }
    }

    /// 枠やジョブを変えたために、T強を受ける人が変わったことの知らせ
    fn retake_note(&self, before: &Plan) -> Option<String> {
        let n = self.plan.takers_moved(before).len();
        (n > 0).then(|| format!("T強 {n} 件の受ける人が変わりました"))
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
        self.sync_time_input(window, cx);
        self.sync_session_inputs(window, cx);
        self.sync_comment_draft(window, cx);
        if !self.room_name.is_bound_to(&self.room_id.clone()) {
            self.commit_room_name(cx);
            let (id, name) = (self.room_id.clone(), self.room_title().to_string());
            self.room_name.bind(id, name, window, cx);
        }
        if !self.plan_title.is_bound_to(&self.plan_id.clone()) {
            self.commit_plan_title(cx);
            let (id, title) = (self.plan_id.clone(), self.plan.title.clone());
            self.plan_title.bind(id, title, window, cx);
        }
    }

    /// 選んでいたものがもうなければ、選択を外す（同期・元に戻す・読み直しで、ほかの人やほかのウィンドウが消したとき）
    pub(super) fn drop_stale_selection(&mut self) {
        let here = match &self.selection {
            Selection::Slot { member_id: id, .. } | Selection::Member(id) => self.plan.member(id).is_some(),
            Selection::Placement(id) => self.plan.placement(id).is_some(),
            Selection::Event(id) => self.plan.event(id).is_some(),
            Selection::Session(id) => self.room.schedule.get(id).is_some(),
            Selection::LogEvent(id) => self.shown_log().is_some_and(|l| l.view.plan.event(id).is_some()),
            Selection::LogUse(id) => self.shown_log().is_some_and(|l| l.view.plan.placement(id).is_some()),
            _ => true,
        };
        if !here {
            self.selection = Selection::None;
        }
    }

    /// プラン側が入れ替わった（元に戻す・やり直し・読み込み）ので、名前の入力欄を入れ直す
    pub(super) fn names_stale(&mut self) {
        self.event_move_group = None;
        self.event_name.mark_stale();
        self.time_input.mark_stale();
        self.member_name.mark_stale();
        self.plan_title.mark_stale();
        self.days.inputs_stale();
    }
}
