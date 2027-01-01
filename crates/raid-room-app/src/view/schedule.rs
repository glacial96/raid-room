//! 部屋と、日程・出欠の画面（docs/specs/schedule.md）。
//!
//! 日程は部屋（スプレッドシート）に1つで、プランとは別に保存する（`raid_room_store::Room`）。
//! 出欠のセルはクリックで ○ → △ → × → 空。日付・時刻・メモの編集と、出欠をまとめて付けるのは `schedule_edit.rs`。

use raid_room_core::schedule::{day_label, parse_clock, parse_date, read_date, week_of};
use raid_room_core::{Attend, Schedule, Session, people_renames};

use super::calendar::Calendar;
use super::schedule_edit::{Field, Picked, Range, attend_color, unchanged};
use super::schedule_history::{Moved, ScheduleHistory};
use super::*;

/// 行がずれてから、この秒数のうちに押したものは、続けて押した分とみる
const REPEAT: f64 = 0.7;

/// 表の幅と高さ（日付と時刻・メンバー・人数）
const WHEN_W: f32 = 244.0;
pub(super) const COL_W: f32 = 52.0;
const COUNT_W: f32 = 64.0;
pub(super) const ROW_H: f32 = 36.0;

/// 日程の画面の状態（日程そのものは部屋のデータなので、`PlannerView::room` にある）
pub(super) struct Days {
    /// 選んでいる練習日の日付・開始・終了・メモ
    pub(super) inputs: [bound::BoundInput; 4],
    /// 元に戻す・やり直し
    pub(super) history: ScheduleHistory,
    /// 日付を選ぶカレンダー
    pub(super) calendar: Calendar,
    /// これまでに直した回数（足す練習日の ID に付ける）
    edits: u32,
    /// 押したら表の行がずれたところ（カレンダーで足した、帯に答えた）時刻。続けて押した分が、下に来た別の行に当たっても数えない
    pub(super) shifted: Option<f64>,
    /// 直している練習日（ID）と欄
    pub(super) editing: Option<(String, Field)>,
    /// いま押しているのは、重ねて出したものを閉じるためか（下にあるマスの答えは変えない）
    pub(super) closed_popup: bool,
    /// いま押しているのは、直している欄の中か（一覧の外でも閉じない）
    pub(super) in_field: bool,
    /// 時刻の一覧の、出している位置
    pub(super) times: ScrollHandle,
    /// まとめて選んでいる出欠
    pub(super) range: Option<Range>,
    /// 出欠をドラッグで選んでいる途中か
    pub(super) dragging: bool,
    /// 過ぎた練習日をすべて出すか
    show_past: bool,
    _subs: [Subscription; 4],
}

impl Days {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let inputs = ["2027/1/8", "21:00", "未定", "メモ"].map(|ph| cx.new(|cx| InputState::new(window, cx).placeholder(ph)));
        // Enter か、ほかを押したら確定。Enter で確定できたら欄から離れる（続けて押した Ctrl+Z が、欄の中ではなく日程に効くように）
        let _subs = inputs.each_ref().map(|i| {
            cx.subscribe_in(i, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    this.commit_session_inputs(cx);
                    if !this.days.inputs.iter().any(|b| b.is_focused(window, cx) && b.refusal(cx).is_some()) {
                        this.close_field(window, cx);
                    }
                }
                InputEvent::Blur => this.commit_session_inputs(cx),
                _ => {}
            })
        });
        Self {
            inputs: inputs.map(bound::BoundInput::new),
            history: ScheduleHistory::default(),
            calendar: Calendar::new(window, cx),
            edits: 0,
            shifted: None,
            editing: None,
            closed_popup: false,
            in_field: false,
            times: ScrollHandle::new(),
            range: None,
            dragging: false,
            show_past: false,
            _subs,
        }
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.inputs.iter().any(|b| b.is_focused(window, cx)) || self.calendar.is_focused(window, cx)
    }

    /// 表の行がずれた。続けて押した分を数えないように覚える
    pub(super) fn rows_shifted(&mut self) {
        self.shifted = Some(platform::now_secs());
    }

    /// 行がずれる前から続けて押している分か
    pub(super) fn is_leftover_click(&mut self, ev: &ClickEvent) -> bool {
        let leftover = self.shifted.is_some_and(|t| ev.click_count() > 1 || (platform::now_secs() - t).abs() < REPEAT);
        self.shifted = leftover.then(platform::now_secs);
        leftover
    }

    /// 日程が入れ替わったので、入力欄を入れ直す
    pub(super) fn inputs_stale(&mut self) {
        self.inputs.iter_mut().for_each(bound::BoundInput::mark_stale);
    }
}

impl PlannerView {
    /// 部屋に入る前の、これからの練習日で、部屋にまだないもの。足すか聞く
    pub(super) fn left_behind(&self) -> Vec<Session> {
        self.room.left_behind.upcoming_not_in(&self.room.schedule, &platform::today())
    }

    /// 残っていた練習日を、出欠ごと今の部屋に足す（`add` でなければ、聞くのをやめるだけ）
    fn settle_left_behind(&mut self, add: bool, cx: &mut Context<Self>) {
        self.days.rows_shifted();
        self.status = SharedString::default(); // 「足せます」の案内が残らないように
        let sessions = self.left_behind();
        self.room.left_behind = Schedule::default();
        self.save_room();
        if add {
            let kept: Vec<String> = self.edit_schedule(cx, |schedule, salt| {
                let copied = sessions.iter().map(|s| (s, schedule.add_copy(s, salt)));
                copied.filter(|(_, names)| !names.is_empty()).map(|(s, names)| format!("{} {}", s.label(), names.join("・"))).collect()
            });
            if !kept.is_empty() {
                self.status = format!("この部屋でもう答えているので、変えていません: {}", kept.join("、")).into();
            }
        }
        cx.notify();
    }

    fn render_left_behind(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let left = Some(self.left_behind()).filter(|l| !l.is_empty())?;
        let days: Vec<String> = left.iter().map(Session::label).collect();
        Some(
            div()
                .id("left-behind")
                .test_support()
                .flex()
                .items_center()
                .gap_2()
                .m_3()
                .p_3()
                .rounded_md()
                .bg(warn().opacity(0.14))
                .text_sm()
                .child(div().flex_1().min_w_0().child(format!("部屋に入る前の練習日を、この部屋にも追加しますか？ {}", days.join("、"))))
                .child(
                    Button::new("left-behind-add")
                        .small()
                        .primary()
                        .label("追加する")
                        .on_click(cx.listener(|this, _, _, cx| this.settle_left_behind(true, cx))),
                )
                .child(
                    Button::new("left-behind-skip")
                        .small()
                        .ghost()
                        .label("追加しない")
                        .on_click(cx.listener(|this, _, _, cx| this.settle_left_behind(false, cx))),
                ),
        )
    }

    /// 部屋を保存する。ほかのウィンドウが先に書いていたら、その変更も足してから書く
    pub(super) fn save_room(&mut self) {
        if let Some(disk) = self.storage.read_room(&self.room_id)
            && disk != self.room_seen
        {
            // 出欠は名前で結んでいるので、3つとも、合わせたあとの部屋の人の名前にそろえてから合わせる
            let (before, there) = (self.room.members().to_vec(), disk.members().to_vec());
            let seen = self.room_seen.members().to_vec();
            let (now, mixed) = raid_room_sheets::rebase_people(&seen, &before, &there);
            // このウィンドウで同期したばかりならこちら、そうでなければファイルのほうが新しい
            if self.room.people == self.room_seen.people {
                self.room.people.clone_from(&disk.people);
            }
            self.room.set_members(now.clone());
            if now != before {
                self.members.stale();
            }
            let mine = people_renames(&before, &now);
            let (mut from, mut theirs) = (self.room_seen.schedule.clone(), disk.schedule.clone());
            from.rename_members(&people_renames(&seen, &now));
            theirs.rename_members(&people_renames(&there, &now));
            self.room.schedule.rename_members(&mine);
            let was = self.room.schedule.clone();
            let (schedule, mut notes) = raid_room_sheets::rebase_schedule(&from, &self.room.schedule, &theirs);
            self.room.schedule = schedule;
            notes.extend(mixed);
            self.days.history.rename_members(&self.room_id, &mine);
            self.rename_me(&mine);
            self.days.history.synced(&self.room_id, &was, &self.room.schedule);
            // 右のパネルの欄に前の内容を残さない（書き足したときに、ほかのウィンドウの分を古い文で上書きしないように）
            self.days.inputs_stale();
            // 軽減表の順は、このウィンドウで並べ替えたばかりでなければ、ほかのウィンドウで変わったほう
            let sorted = |r: &raid_room_store::Room| (r.order.clone(), r.order_changed);
            let mine = sorted(&self.room) != sorted(&self.room_seen) && self.room.order_changed;
            if !mine && sorted(&disk) != sorted(&self.room_seen) {
                (self.room.order, self.room.order_changed) = (disk.order, disk.order_changed);
            }
            // 控えと名前は、このウィンドウで同期したばかりならこちら、そうでなければファイルのほうが新しい
            if self.room.synced_schedule == self.room_seen.synced_schedule {
                self.room.synced_schedule = disk.synced_schedule;
                self.room.title = disk.title;
            }
            // このウィンドウで変えていなければ、ほかのウィンドウで付け直した名前
            if self.room.new_title == self.room_seen.new_title {
                self.room.new_title = disk.new_title;
            }
            // 消した軽減表は、両方のウィンドウの分を残す
            let mut removed = disk.removed;
            removed.retain(|r| self.room.removed.contains(r) || !self.room_seen.removed.contains(r));
            removed.extend(self.room.removed.iter().filter(|r| !self.room_seen.removed.contains(r)).cloned());
            self.room.removed = removed;
            if self.room.left_behind == self.room_seen.left_behind {
                self.room.left_behind = disk.left_behind;
            }
            if !notes.is_empty() {
                self.status = notes.join(" / ").into();
            }
        }
        match self.storage.save_room(&self.room_id, &self.room) {
            Ok(()) => {
                self.room_seen = self.room.clone();
                self.room_unsaved = false;
            }
            // ファイルは前のままなので、`room_seen` も変えない（次に保存するとき、前の中身をほかの人の変更と取り違えないように）
            Err(e) => {
                self.room_unsaved = true;
                self.close_told = false;
                self.status = format!("日程とメンバーを保存できませんでした: {e}").into();
            }
        }
        self.days.history.drop_done(&self.room_id, &self.room.schedule);
    }

    pub(super) fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.commit_session_inputs(cx);
            (self.days.editing, self.days.range) = (None, None);
            if self.mode == Mode::Start {
                self.sheets.forget(); // 入ろうとしていた部屋についての知らせ
            }
            self.mode = mode;
            // 前の画面の欄を選んだままだと、欄が見えないのに Ctrl+Z などがそちらに取られる
            self.focus.focus(window, cx);
            // 選んでいたものは、それぞれの機能のもの
            self.selection = Selection::None;
            // ログの表は、見えているものだけを作り直している
            self.refresh_live();
        }
        cx.notify();
    }

    /// 日程を直して保存し、元に戻せるように覚える。人の操作で日程を変えるときは、必ずこれを通す
    pub(super) fn edit_schedule<R>(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Schedule, &str) -> R) -> R {
        let before = self.room.schedule.clone();
        // 足す練習日の ID は、消した日のものも含めて使い回さない。同じ ID だと、消した日と足した日の答えが混ざる
        self.days.edits += 1;
        let out = edit(&mut self.room.schedule, &format!("{}-{}", self.id_salt, self.days.edits));
        self.days.history.record(&self.room_id, before, &self.room.schedule);
        self.save_room();
        cx.notify();
        out
    }

    /// 日程の画面での「元に戻す」
    pub(super) fn undo_schedule(&mut self, cx: &mut Context<Self>) {
        self.commit_session_inputs(cx);
        let moved = self.days.history.undo(&self.room_id, &self.room.schedule);
        self.go_to_schedule(moved, cx);
    }

    pub(super) fn redo_schedule(&mut self, cx: &mut Context<Self>) {
        self.commit_session_inputs(cx);
        let moved = self.days.history.redo(&self.room_id, &self.room.schedule);
        self.go_to_schedule(moved, cx);
    }

    fn go_to_schedule(&mut self, moved: Option<Moved>, cx: &mut Context<Self>) {
        let Some(Moved { schedule, blocked }) = moved else { return };
        let before = std::mem::replace(&mut self.room.schedule, schedule);
        self.status = if blocked { history::KEPT.into() } else { SharedString::default() };
        self.save_room();
        self.days.inputs_stale();
        (self.days.editing, self.days.range) = (None, None);
        // 戻ってきた練習日が1つなら選ぶ
        let mut back = self.room.schedule.sessions.iter().filter(|s| before.get(&s.id).is_none());
        if let (Some(s), None) = (back.next(), back.next()) {
            self.selection = Selection::Session(s.id.clone());
        }
        cx.notify();
    }

    /// 日程の画面のツールバーに出す、元に戻す・やり直し。消した練習日が戻るときは、その日付も出す
    pub(super) fn schedule_undo_buttons(&self, cx: &mut Context<Self>) -> [Button; 2] {
        let (history, room) = (&self.days.history, &self.room_id);
        [
            icon_btn("undo", Ic::Undo2, "元に戻す（Ctrl+Z）")
                .disabled(!history.can_undo(room))
                .when_some(history.returning(room), |b, s| b.label(s.label()).tooltip("消した練習日を、出欠も一緒に戻す（Ctrl+Z）"))
                .on_click(cx.listener(|this, _, _, cx| this.undo_schedule(cx))),
            icon_btn("redo", Ic::Redo2, "やり直し（Ctrl+Shift+Z / Ctrl+Y）")
                .disabled(!history.can_redo(room))
                .on_click(cx.listener(|this, _, _, cx| this.redo_schedule(cx))),
        ]
    }

    /// 最後の1週間の練習日を、次の週に同じ曜日・時刻で足す（S6）
    pub(super) fn repeat_week(&mut self, cx: &mut Context<Self>) {
        self.commit_session_inputs(cx);
        let added = self.edit_schedule(cx, |s, salt| s.repeat_week(&platform::today(), salt));
        if !added.is_empty() {
            self.selection = Selection::None;
        }
    }

    /// 出欠を次の答えにする（なし → ○ → △ → × → なし）
    pub(super) fn cycle_reply(&mut self, session: &str, member: &str, cx: &mut Context<Self>) {
        let cur = self.room.schedule.get(session).and_then(|s| s.replies.get(member)).map(|r| r.status);
        self.edit_schedule(cx, |s, _| s.set_reply(session, member, Attend::cycle(cur)));
    }

    pub(super) fn delete_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.commit_session_inputs(cx);
        // 続けて押せば、上がってきた次の日も消える（1件ずつ元に戻せるので、止めない。作者の決定、2027-01-01）
        self.edit_schedule(cx, |s, _| s.remove(id));
        // 同期の欄は開いたままにする（閉じると表の幅が変わり、続けて押す場所がずれる）
        if self.selection != Selection::Sheets {
            self.selection = Selection::None;
        }
    }

    /// 練習日の入力欄を、選んでいる練習日に合わせる（描画の最初に呼ぶ）
    pub(super) fn sync_session_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Selection::Session(id) = self.selection.clone() else { return };
        if self.days.inputs.iter().all(|b| b.is_bound_to(&id)) {
            return;
        }
        self.commit_session_inputs(cx);
        let Some(s) = self.room.schedule.get(&id).cloned() else { return };
        // ほかの練習日に移ると、読めなかった知らせが欄ごと見えなくなるので、下の帯に出す
        if let Some(why) = self.days.inputs.iter().filter(|b| !b.is_bound_to(&id)).find_map(|b| b.refusal(cx)) {
            self.status = unchanged(&why);
        }
        let date = parse_date(&s.date).map(|(y, m, d)| format!("{y}/{m}/{d}")).unwrap_or(s.date.clone());
        for (b, v) in self.days.inputs.iter_mut().zip([date, s.start, s.end, s.memo]) {
            // 書いている途中の、ほかの欄は触らない
            if !b.is_bound_to(&id) {
                b.bind(id.clone(), v, window, cx);
            }
        }
    }

    /// 練習日の入力欄で打ち直した内容を確定する。読めない日付・時刻は確定せずに知らせる
    pub(super) fn commit_session_inputs(&mut self, cx: &mut Context<Self>) {
        let edits: Vec<(usize, String, String)> =
            self.days.inputs.iter().enumerate().filter_map(|(i, b)| b.edit_allow_empty(cx).map(|(id, v)| (i, id, v))).collect();
        if edits.is_empty() {
            return;
        }
        let today = platform::today();
        let mut read = Vec::new();
        for (i, id, value) in edits {
            if self.room.schedule.get(&id).is_none() {
                continue;
            }
            // 読めたら、日程に入れる値
            let (v, why) = match i {
                0 => (read_date(&value, &today), "1/8 の形で書いてください"),
                1 | 2 if !value.is_empty() => (parse_clock(&value), "21:00 の形で書いてください"),
                _ => (Some(value.clone()), ""),
            };
            let Some(v) = v else {
                let why = format!("「{value}」は読めません。{why}");
                self.days.inputs[i].refuse(value, why);
                continue;
            };
            let clash = match i {
                0 => self.clash(&id, Some(&v), None),
                1 => self.clash(&id, None, Some(&v)),
                _ => None,
            };
            if let Some(why) = clash {
                self.days.inputs[i].refuse(value, why);
                continue;
            }
            read.push((i, id, v));
            self.days.inputs[i].committed(value);
            if i == 0 {
                // 「1/15」と書いたら、どの年にしたかが見えるように入れ直す
                self.days.inputs[i].mark_stale();
            }
        }
        self.edit_schedule(cx, |schedule, _| {
            for (i, id, v) in read {
                let Some(s) = schedule.get_mut(&id) else { continue };
                *[&mut s.date, &mut s.start, &mut s.end, &mut s.memo][i] = v;
            }
            schedule.sort();
        });
    }

    /// 練習日の日付か開始をこう変えると、ほかの練習日と同じ日・同じ開始になるなら、その理由。
    /// 2行になると、どちらが本当の予定か分からず、出欠も割れる（足すときも、同じものは足さない）
    pub(super) fn clash(&self, id: &str, date: Option<&str>, start: Option<&str>) -> Option<String> {
        let schedule = &self.room.schedule;
        let s = schedule.get(id)?;
        let (date, start) = (date.unwrap_or(&s.date), start.unwrap_or(&s.start));
        let same = (date, start) == (s.date.as_str(), s.start.as_str());
        (!same && schedule.has(date, start)).then(|| format!("{} {start} の練習日は、もうあります", day_label(date)))
    }

    /// 日程の画面
    pub(super) fn render_schedule(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let today = platform::today();
        let (members, asked) = (self.schedule_members(), self.asked_members());
        let sessions = &self.room.schedule.sessions;
        let next_id = self.room.schedule.next(&today).map(|s| s.id.clone());
        let hidden_past = if self.days.show_past { 0 } else { self.room.schedule.folded(&today) };
        let picked = self.range_rect(&members);
        // 見出し: 日付と時刻 / メンバーの名前 / 人数 / メモ
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .px_3()
            .h(px(30.0))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_dim())
            .border_b_1()
            .border_color(line())
            .child(div().w(px(WHEN_W)).flex_none())
            .children(members.iter().enumerate().map(|(i, m)| self.render_member_head(m, i, cx)))
            .child(div().w(px(COUNT_W)).flex_none().flex().justify_center().child(Icon::new(Ic::Users).size(px(13.0))))
            .child(div().flex_1().pl_2().child("メモ"));
        let mut list = div().flex().flex_col();
        if hidden_past > 0 {
            list = list.child(
                div()
                    .id("schedule-past")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(text_faint())
                    .cursor_pointer()
                    .hover(|d| d.text_color(text_dim()))
                    .child(Icon::new(Ic::ChevronRight).size(px(12.0)))
                    .child(format!("過ぎた練習日 {hidden_past}件"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.days.show_past = true;
                        cx.notify();
                    })),
            );
        }
        // 毎日のように練習する固定は行が続くので、週の変わり目を空ける
        let dense = self.room.schedule.is_dense();
        let mut week = None;
        for (row, s) in sessions.iter().enumerate().skip(hidden_past) {
            let this_week = week_of(&s.date);
            if dense && week.is_some_and(|w| w != this_week) {
                list = list.child(div().h(px(10.0)).bg(panel()).border_b_1().border_color(line()));
            }
            week = Some(this_week);
            list = list.child(self.render_session_row(
                s,
                (&members, &asked),
                (next_id.as_deref() == Some(s.id.as_str()), s.date < today),
                picked.as_ref().filter(|p| p.rows.contains(&row)).map(|p| p.at_row(row)),
                cx,
            ));
        }
        let empty = sessions.is_empty();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(self.render_left_behind(cx))
            .when(empty, |d| {
                d.child(div().flex().items_center().gap_2().m_3().p_3().rounded_md().bg(surface()).text_sm().text_color(text_dim()).child(
                    div().flex_1().min_w_0().child(
                        "練習日はまだありません。追加して同期すると、スプレッドシートの「日程」タブで、メンバーが出欠を答えられます",
                    ),
                ))
            })
            .when(!empty, |d| d.child(header).child(div().id("schedule-list").min_h_0().overflow_y_scroll().child(list)))
            .child(self.render_add_row(cx))
            .when(members.is_empty(), |d| d.child(div().flex().px_1().child(self.add_members_button(cx))))
            // 押すたびに、下の要素より先に呼ばれる
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.press_begins()))
            // 出欠のドラッグは、表のどこで離しても終わる
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_range(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_range(cx)))
    }

    /// 「次の週にも足す」ボタン（ツールバーに出す）
    pub(super) fn repeat_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let repeat = icon_btn("schedule-repeat", Ic::Repeat, "最後の1週間の練習日を、次の週にも同じ曜日・時刻で追加する")
            .on_click(cx.listener(|this, _, _, cx| this.repeat_week(cx)));
        (!self.room.schedule.sessions.is_empty()).then_some(repeat)
    }

    /// 練習日の1行。`asked` は出欠を答えてもらう人、`picked` は、まとめて選んでいる出欠の列
    fn render_session_row(
        &self,
        s: &Session,
        (members, asked): (&[String], &[String]),
        (is_next, is_past): (bool, bool),
        picked: Option<Picked>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selection == Selection::Session(s.id.clone());
        let unanswered: Vec<String> = s.unanswered(asked).into_iter().cloned().collect();
        let group = SharedString::from(format!("row-{}", s.id));
        let mut row = div()
            .id(SharedString::from(format!("session-{}", s.id)))
            .test_support()
            .group(group.clone())
            .flex()
            .items_center()
            .px_3()
            .min_h(px(ROW_H))
            .border_b_1()
            .border_color(line())
            .hover(|d| d.bg(surface_hover().opacity(0.5)))
            .when(is_next, |d| d.bg(accent().opacity(0.10)))
            .when(selected, |d| d.bg(surface()))
            .when(is_past, |d| d.text_color(text_faint()))
            .child(
                div()
                    .w(px(WHEN_W))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(self.when_cell(s, Field::Date, is_next, cx))
                    .child(self.when_cell(s, Field::Start, false, cx))
                    .child(div().w(px(14.0)).flex_none().text_center().text_color(text_faint()).child("〜"))
                    .child(self.when_cell(s, Field::End, false, cx)),
            );
        for (i, m) in members.iter().enumerate() {
            row = row.child(self.render_reply(s, m, i, is_past, picked.as_ref(), cx));
        }
        // ○ の人数と、今日からの練習日なら答えていない人
        let yes = s.count(Attend::Yes);
        let all_yes = !asked.is_empty() && asked.iter().all(|m| s.replies.get(m).is_some_and(|r| r.status == Attend::Yes));
        let waiting_tip: SharedString = format!("まだ答えていない人: {}", unanswered.join("、")).into();
        let del = s.id.clone();
        row.child(
            div()
                .w(px(COUNT_W))
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                // 印のない日も人数の位置をそろえる（縦に見比べるため）
                .child(
                    div()
                        .w(px(30.0))
                        .flex_none()
                        .text_right()
                        .text_color(if all_yes { good() } else { text_dim() })
                        .child(format!("{yes}人")),
                )
                .when(!is_past && !unanswered.is_empty(), |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("unanswered-{}", s.id)))
                            .test_support()
                            .flex()
                            .items_center()
                            .text_color(warn())
                            .child(Icon::new(Ic::UserX).size(px(12.0)))
                            .child(unanswered.len().to_string())
                            .tooltip(move |window, cx| Tooltip::new(waiting_tip.clone()).build(window, cx)),
                    )
                }),
        )
        .child(self.memo_cell(s, cx))
        .child(
            div().flex_none().opacity(0.0).group_hover(group, |d| d.opacity(1.0)).child(
                Button::new(SharedString::from(format!("session-delete-{}", s.id)))
                    .xsmall()
                    .ghost()
                    .icon(Ic::Trash)
                    .tooltip("この練習日を消す")
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        // 帯やカレンダーを続けて押した分が当たっても消さない
                        if !this.days.is_leftover_click(ev) && !this.days.closed_popup {
                            this.delete_session(&del, cx);
                        }
                    })),
            ),
        )
    }

    /// 出欠の1マス。クリックで次の答え、ドラッグでまとめて選ぶ
    fn render_reply(
        &self,
        s: &Session,
        member: &str,
        col: usize,
        is_past: bool,
        picked: Option<&Picked>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let reply = s.replies.get(member);
        let (mark, color) = match reply.map(|r| r.status) {
            Some(st) => (st.mark(), attend_color(st)),
            None => ("", text_faint()),
        };
        // 印だけなら見れば分かるので、一言があるときだけ出す。まとめて選んでいる間は、○ / △ / × に重なるので出さない
        let tip = reply
            .filter(|r| !r.note.is_empty() && self.days.range.is_none())
            .map(|r| SharedString::from(format!("{member}: {}（{}）", r.status.label(), r.note)));
        let me = self.my_name() == Some(member);
        let on = picked.is_some_and(|p| p.cols.contains(&col));
        let spot = (s.id.clone(), member.to_string());
        let (down, over, up) = (spot.clone(), spot.clone(), spot);
        div()
            .id(SharedString::from(format!("reply-{}-{col}", s.id)))
            .test_support()
            .relative()
            .w(px(COL_W))
            .h(px(ROW_H - 1.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(me, |d| d.bg(accent().opacity(0.10)))
            .map(|d| if on { d.bg(accent().opacity(0.28)) } else { d.hover(|d| d.bg(surface_hover())) })
            .child(
                div()
                    .w(px(COL_W - 6.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_0p5()
                    .rounded_md()
                    // 自分の列。これからの練習日にまだ答えていなければ、枠を付けて気づけるように
                    .when(me && reply.is_none() && !is_past, |d| d.border_1().border_color(warn()))
                    .text_color(color)
                    .font_weight(FontWeight::BOLD)
                    .child(mark)
                    .when(reply.is_some_and(|r| !r.note.is_empty()), |d| {
                        d.child(Icon::new(Ic::MessageCircle).size(px(10.0)).text_color(text_dim()))
                    }),
            )
            .when(picked.is_some_and(|p| p.bar == Some(col)), |d| d.child(self.render_marks(cx)))
            .when_some(tip, |d, tip| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.start_range(down.clone(), cx)))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| this.extend_range(&over, ev, cx)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if !this.days.is_leftover_click(ev) && !this.days.closed_popup {
                    this.cycle_reply(&up.0, &up.1, cx);
                }
            }))
    }
}
