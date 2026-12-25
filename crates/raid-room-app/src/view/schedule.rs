//! 部屋と、日程・出欠の画面（docs/specs/schedule.md）。
//!
//! 左端の列で、軽減表と日程を切り替える。日程は部屋（スプレッドシート）に1つで、プランとは別に保存する（`raid_room_store::Room`）。
//! 出欠のセルはクリックで ○ → △ → × → 空。練習日の日付・時刻・メモは右のパネルで直す。

use raid_room_core::schedule::{parse_clock, parse_date, read_date, week_of};
use raid_room_core::{Attend, Schedule, Session};

use super::calendar::Calendar;
use super::schedule_history::{Moved, ScheduleHistory};
use super::*;

/// 過ぎた練習日を、畳まずに出す数
const RECENT_PAST: usize = 2;
/// 行がずれてから、この秒数のうちに押したものは、続けて押した分とみる
const REPEAT: f64 = 0.7;

/// シートとつなぐ前に「この PC」の部屋に出していた練習日で、つないだ部屋にはないもの。足すかどうかを聞く
/// （「この PC」の部屋からは消さない。まだつないでいない、ほかのプランの予定かもしれない）
#[derive(Default)]
struct LeftBehind {
    /// つないだ部屋
    room: String,
    sessions: Vec<Session>,
}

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
    left_behind: LeftBehind,
    /// 押したら表の行がずれたところ（練習日を消した、帯に答えた）時刻。続けて押した分が、下に来た別の行に当たっても数えない
    shifted: Option<f64>,
    /// 過ぎた練習日をすべて出すか
    show_past: bool,
    _subs: [Subscription; 4],
}

impl Days {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let inputs = ["2027/1/8", "21:00", "24:00", "メモ"].map(|ph| cx.new(|cx| InputState::new(window, cx).placeholder(ph)));
        // Enter か、ほかを押したら確定。Enter で確定できたら欄から離れる（続けて押した Ctrl+Z が、欄の中ではなく日程に効くように）
        let _subs = inputs.each_ref().map(|i| {
            cx.subscribe_in(i, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    this.commit_session_inputs(cx);
                    if !this.days.inputs.iter().any(|b| b.is_focused(window, cx) && b.refusal(cx).is_some()) {
                        this.focus.focus(window, cx);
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
            left_behind: LeftBehind::default(),
            shifted: None,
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
    fn is_leftover_click(&mut self, ev: &ClickEvent) -> bool {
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
    /// シートとつないで、部屋が「この PC」から変わった: 前の部屋の、これからの練習日が新しい部屋になければ、足すか聞く。その件数を返す
    pub(super) fn offer_left_behind(&mut self, before: &raid_room_core::Schedule) -> usize {
        let sessions = before.upcoming_not_in(&self.room.schedule, &platform::today());
        self.days.left_behind = LeftBehind { room: self.room_id.clone(), sessions };
        self.days.left_behind.sessions.len()
    }

    /// 残っていた練習日を、出欠ごと今の部屋に足す（`add` でなければ、聞くのをやめるだけ）
    fn settle_left_behind(&mut self, add: bool, cx: &mut Context<Self>) {
        self.days.rows_shifted();
        self.sheets.msg = None; // 「足せます」の案内が残らないように
        let sessions = std::mem::take(&mut self.days.left_behind.sessions);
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
        let left = Some(&self.days.left_behind).filter(|l| l.room == self.room_id && !l.sessions.is_empty())?;
        let days: Vec<String> = left.sessions.iter().map(Session::label).collect();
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
                .child(div().flex_1().min_w_0().child(format!("つなぐ前の練習日を、この部屋にも足しますか？ {}", days.join("、"))))
                .child(
                    Button::new("left-behind-add")
                        .small()
                        .primary()
                        .label("足す")
                        .on_click(cx.listener(|this, _, _, cx| this.settle_left_behind(true, cx))),
                )
                .child(
                    Button::new("left-behind-skip")
                        .small()
                        .ghost()
                        .label("足さない")
                        .on_click(cx.listener(|this, _, _, cx| this.settle_left_behind(false, cx))),
                ),
        )
    }

    /// 部屋の名前（スプレッドシートの名前。シートとつないでいなければ「この PC」）
    pub(super) fn room_title(&self) -> String {
        raid_room_store::room_display_title(&self.room_id, &self.room.title)
    }

    /// 部屋を保存する。ほかのウィンドウが先に書いていたら、その変更も足してから書く
    pub(super) fn save_room(&mut self) {
        if let Some(disk) = self.storage.read_room(&self.room_id)
            && disk != self.room_seen
        {
            let (schedule, notes) = raid_room_sheets::rebase_schedule(&self.room_seen.schedule, &self.room.schedule, &disk.schedule);
            self.room.schedule = schedule;
            // 右のパネルの欄に前の内容を残さない（書き足したときに、ほかのウィンドウの分を古い文で上書きしないように）
            self.days.inputs_stale();
            // 控えと名前は、このウィンドウで同期したばかりならこちら、そうでなければファイルのほうが新しい
            if self.room.synced_schedule == self.room_seen.synced_schedule {
                self.room.synced_schedule = disk.synced_schedule;
                self.room.title = disk.title;
            }
            if !notes.is_empty() {
                self.status = notes.join(" / ").into();
            }
        }
        self.storage.save_room(&self.room_id, &self.room);
        self.room_seen = self.room.clone();
        self.days.history.drop_done(&self.room_id, &self.room.schedule);
    }

    /// 部屋を開く（ファイルから読む）
    pub(super) fn open_room(&mut self, id: String) {
        self.room = self.storage.load_room(&id);
        self.room_seen = self.room.clone();
        self.room_id = id;
    }

    /// 出欠の列に出すメンバー: 開いているプランのメンバーと、答えにだけ出てくる名前（野良・助っ人）
    pub(super) fn schedule_members(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .plan
            .members
            .iter()
            .filter(|m| m.slot_role.is_some() || m.has_job())
            .map(|m| m.name.clone())
            .filter(|n| !n.is_empty())
            .collect();
        for s in &self.room.schedule.sessions {
            for n in s.replies.keys() {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
        }
        out
    }

    /// メンバーの名前を変えたら、部屋の出欠の名前も変える
    pub(super) fn rename_in_schedule(&mut self, old: &str, new: &str) {
        let renames = [(old.to_string(), new.to_string())];
        self.days.history.rename_members(&self.room_id, &renames);
        if self.room.schedule.rename_members(&renames) {
            self.save_room();
        }
    }

    pub(super) fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.commit_session_inputs(cx);
            self.mode = mode;
            // 前の画面の欄を選んだままだと、欄が見えないのに Ctrl+Z などがそちらに取られる
            self.focus.focus(window, cx);
            // 選んでいたものは、それぞれの機能のもの
            self.selection = Selection::None;
        }
        cx.notify();
    }

    /// 左端の機能の列
    pub(super) fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, icon: Ic, tip: &'static str, mode: Mode| {
            Button::new(id)
                .ghost()
                .icon(Icon::new(icon).size(px(18.0)))
                .tooltip(tip)
                .selected(self.mode == mode)
                .on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
        };
        // 次の練習日に答えていない人がいれば、日程のアイコンに人数を出す
        let today = platform::today();
        let members = self.schedule_members();
        let waiting = self.room.schedule.next(&today).map(|s| s.unanswered(&members).len()).unwrap_or(0);
        div()
            .w(px(48.0))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .py_2()
            .bg(panel())
            .border_r_1()
            .border_color(line())
            .child(item("mode-plan", Ic::Table2, "軽減表", Mode::Plan))
            .child(item("mode-live", Ic::Timer, "直前の回（FF Logs のライブログ）", Mode::Live))
            .child(div().relative().child(item("mode-schedule", Ic::CalendarDays, "日程と出欠", Mode::Schedule)).when(waiting > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .right(px(-2.0))
                        .px(px(3.0))
                        .rounded_full()
                        .bg(warn())
                        .text_size(px(9.0))
                        .text_color(on_bubble())
                        .child(waiting.to_string()),
                )
            }))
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
        self.edit_schedule(cx, |s, _| s.remove(id));
        self.days.rows_shifted();
        self.selection = Selection::None;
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
        if let Some(b) = self.days.inputs.iter().find(|b| !b.is_bound_to(&id) && b.refusal(cx).is_some()) {
            self.status = format!("「{}」は読めないので、変えていません", b.input.read(cx).value().trim()).into();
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
                self.days.inputs[i].refuse(value, why);
                continue;
            };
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

    /// 日程の画面
    pub(super) fn render_schedule(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let today = platform::today();
        let members = self.schedule_members();
        let sessions = &self.room.schedule.sessions;
        let next_id = self.room.schedule.next(&today).map(|s| s.id.clone());
        let past: Vec<&Session> = sessions.iter().filter(|s| s.date < today).collect();
        let hidden_past = if self.days.show_past { 0 } else { past.len().saturating_sub(RECENT_PAST) };
        let col_w = 52.0;
        let date_w = 196.0;
        let count_w = 64.0;
        // 見出し: 日付 / メンバーの名前 / 人数
        let header = div()
            .flex()
            .items_center()
            .px_3()
            .h(px(30.0))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_dim())
            .border_b_1()
            .border_color(line())
            .child(div().w(px(date_w)).flex_none())
            .child(div().flex_1().min_w_0())
            .children(members.iter().map(|m| {
                div()
                    .w(px(col_w))
                    .flex_none()
                    .text_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(self.my_name() == Some(m.as_str()), |d| d.text_color(accent()).font_weight(FontWeight::BOLD))
                    .child(m.clone())
            }))
            .child(div().w(px(count_w)).flex_none().flex().justify_center().child(Icon::new(Ic::Users).size(px(13.0))));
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
        for s in sessions.iter().skip(hidden_past) {
            let this_week = week_of(&s.date);
            if dense && week.is_some_and(|w| w != this_week) {
                list = list.child(div().h(px(10.0)).bg(panel()).border_b_1().border_color(line()));
            }
            week = Some(this_week);
            list = list.child(self.render_session_row(
                s,
                &members,
                next_id.as_deref() == Some(s.id.as_str()),
                s.date < today,
                (date_w, col_w, count_w),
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(40.0))
                    .child(Icon::new(Ic::CalendarDays).size(px(16.0)).text_color(accent()))
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("日程"))
                    .child(div().flex_1())
                    .when(!sessions.is_empty(), |d| {
                        d.child(
                            Button::new("schedule-repeat")
                                .small()
                                .ghost()
                                .icon(Ic::Repeat)
                                .tooltip("最後の1週間の練習日を、次の週にも同じ曜日・時刻で足す")
                                .on_click(cx.listener(|this, _, _, cx| this.repeat_week(cx))),
                        )
                    })
                    .child(
                        Button::new("schedule-add")
                            .small()
                            .ghost()
                            .icon(Ic::CalendarPlus)
                            .tooltip("練習日を足す")
                            .selected(self.selection == Selection::NewSessions)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_new_sessions(window, cx))),
                    ),
            )
            .children(self.render_left_behind(cx))
            .when(empty, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .m_3()
                        .p_3()
                        .rounded_md()
                        .bg(surface())
                        .text_sm()
                        .text_color(text_dim())
                        .child(div().flex_1().min_w_0().child(
                            "練習日はまだありません。足して同期すると、スプレッドシートの「日程」タブで、メンバーが出欠を答えられます",
                        ))
                        .when(self.selection != Selection::NewSessions, |d| {
                            d.child(
                                Button::new("schedule-first")
                                    .small()
                                    .primary()
                                    .icon(Ic::CalendarPlus)
                                    .label("練習日を足す")
                                    .on_click(cx.listener(|this, _, window, cx| this.toggle_new_sessions(window, cx))),
                            )
                        }),
                )
            })
            .when(!empty, |d| d.child(header).child(div().id("schedule-list").flex_1().overflow_y_scroll().child(list)))
    }

    /// 練習日の1行
    fn render_session_row(
        &self,
        s: &Session,
        members: &[String],
        is_next: bool,
        is_past: bool,
        w: (f32, f32, f32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (date_w, col_w, count_w) = w;
        let selected = self.selection == Selection::Session(s.id.clone());
        let sid = s.id.clone();
        let unanswered: Vec<String> = s.unanswered(members).into_iter().cloned().collect();
        let mut row = div()
            .id(SharedString::from(format!("session-{}", s.id)))
            .test_support()
            .flex()
            .items_center()
            .px_3()
            .min_h(px(36.0))
            .border_b_1()
            .border_color(line())
            .cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .when(is_next, |d| d.bg(accent().opacity(0.10)))
            .when(selected, |d| d.bg(surface()))
            .when(is_past, |d| d.text_color(text_faint()))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if this.days.is_leftover_click(ev) {
                    return;
                }
                this.selection = Selection::Session(sid.clone());
                cx.notify();
            }))
            .child(div().w(px(date_w)).flex_none().text_sm().when(is_next, |d| d.font_weight(FontWeight::BOLD)).child(s.label()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(text_dim())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(s.memo.clone()),
            );
        for (i, m) in members.iter().enumerate() {
            let reply = s.replies.get(m);
            let (mark, color) = match reply.map(|r| r.status) {
                Some(Attend::Yes) => (Attend::Yes.mark(), good()),
                Some(Attend::Maybe) => (Attend::Maybe.mark(), warn()),
                Some(Attend::No) => (Attend::No.mark(), danger()),
                None => ("", text_faint()),
            };
            let tip: SharedString = match reply {
                Some(r) if !r.note.is_empty() => format!("{m}: {}（{}）。押すと次の答えに", r.status.label(), r.note).into(),
                Some(r) => format!("{m}: {}。押すと次の答えに", r.status.label()).into(),
                None => format!("{m}: まだ答えていません。押すと ○ 参加").into(),
            };
            let me = self.my_name() == Some(m.as_str());
            let (sid, name) = (s.id.clone(), m.clone());
            row = row.child(
                div()
                    .id(SharedString::from(format!("reply-{}-{i}", s.id)))
                    .test_support()
                    .w(px(col_w))
                    .h(px(28.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_0p5()
                    .rounded_md()
                    // 自分の列。これからの練習日にまだ答えていなければ、枠を付けて気づけるように
                    .when(me, |d| d.bg(accent().opacity(0.10)))
                    .when(me && reply.is_none() && !is_past, |d| d.border_1().border_color(warn()))
                    .hover(|d| d.bg(surface_hover()))
                    .text_color(color)
                    .font_weight(FontWeight::BOLD)
                    .child(mark)
                    .when(reply.is_some_and(|r| !r.note.is_empty()), |d| {
                        d.child(Icon::new(Ic::MessageCircle).size(px(10.0)).text_color(text_dim()))
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if this.days.is_leftover_click(ev) {
                            return;
                        }
                        this.cycle_reply(&sid, &name, cx);
                    })),
            );
        }
        // ○ の人数と、次の練習日なら答えていない人
        let yes = s.count(Attend::Yes);
        let waiting_tip: SharedString = format!("まだ答えていない人: {}", unanswered.join("、")).into();
        row.child(
            div()
                .w(px(count_w))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .text_xs()
                .child(
                    div()
                        .text_color(if yes >= members.len() && !members.is_empty() { good() } else { text_dim() })
                        .child(format!("{yes}/{}", members.len())),
                )
                .when(is_next && !unanswered.is_empty(), |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("unanswered-{}", s.id)))
                            .flex()
                            .items_center()
                            .text_color(warn())
                            .child(Icon::new(Ic::UserX).size(px(12.0)))
                            .child(unanswered.len().to_string())
                            .tooltip(move |window, cx| Tooltip::new(waiting_tip.clone()).build(window, cx)),
                    )
                }),
        )
    }

    /// 選んだ練習日の、日付・時刻・メモと一言（右のパネル）
    pub(super) fn render_session_panel(&self, id: &str, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let s = self.room.schedule.get(id)?;
        let field = |icon: Ic, tip: &'static str, i: usize| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id(SharedString::from(format!("session-field-{i}")))
                        .child(Icon::new(icon).size(px(14.0)).text_color(text_dim()))
                        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx)),
                )
                .child(self.bound_field(&self.days.inputs[i], cx).flex_1())
        };
        let notes: Vec<(String, String)> = s
            .replies
            .iter()
            .filter(|(_, r)| !r.note.is_empty())
            .map(|(m, r)| (m.clone(), format!("{} {}", r.status.mark(), r.note)))
            .collect();
        // 読めなかった欄は、書き直すまで理由を出す
        let refused = |fields: std::ops::Range<usize>| {
            let why: Vec<String> = self.days.inputs[fields].iter().filter_map(|b| b.refusal(cx)).collect();
            (!why.is_empty())
                .then(|| div().id("session-refused").test_support().flex().flex_col().text_xs().text_color(danger()).children(why))
        };
        let del = id.to_string();
        Some(
            div()
                .id("session-panel")
                .test_support()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Icon::new(Ic::CalendarDays).size(px(16.0)).text_color(accent()))
                        .child(div().flex_1().text_base().font_weight(FontWeight::BOLD).child(s.label())),
                )
                .child(
                    // ほかの欄と左端をそろえる
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl(px(22.0))
                        .child(self.bound_field(&self.days.inputs[0], cx).flex_1())
                        .child(self.date_button(id, cx)),
                )
                .children(refused(0..1))
                .children(self.render_date_calendar(s, cx))
                .child(div().flex().gap_2().child(div().flex_1().child(field(Ic::Clock, "開始", 1))).child(div().flex_1().child(field(
                    Ic::Timer,
                    "終了",
                    2,
                ))))
                .children(refused(1..3))
                .child(field(Ic::StickyNote, "メモ", 3))
                .when(!notes.is_empty(), |d| {
                    d.child(div().h(px(1.0)).bg(line())).children(notes.into_iter().map(|(m, n)| {
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .text_xs()
                            .child(div().w(px(40.0)).flex_none().font_weight(FontWeight::SEMIBOLD).child(m))
                            .child(div().flex_1().min_w_0().child(n))
                    }))
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(text_faint())
                        .child("一言（「△ 30分遅れ」など）は、スプレッドシートの「日程」タブで、印のあとに書けます"),
                )
                // 上に置くと、「練習日を足す」を2度押ししたときに当たって消える
                .child(
                    div().flex().justify_end().child(
                        Button::new("session-delete")
                            .xsmall()
                            .ghost()
                            .icon(Ic::Trash)
                            .tooltip("この練習日を消す")
                            .on_click(cx.listener(move |this, _, _, cx| this.delete_session(&del, cx))),
                    ),
                ),
        )
    }
}
