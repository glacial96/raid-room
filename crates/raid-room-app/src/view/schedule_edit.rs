//! 日程の表の上での編集（docs/specs/schedule.md の 3）。
//!
//! 日付・時刻・メモは、押した欄がその場で入力欄になる。日付にはカレンダー、時刻には一覧を下に重ねて出す。
//! 出欠は、ドラッグか名前のクリックでまとめて選び、○ / △ / × を1回で付ける。

use std::ops::RangeInclusive;

use raid_room_core::schedule::{clock_choices, clock_minutes, clock_span, day_label};
use raid_room_core::{Attend, Session};

use super::schedule::{COL_W, Days, ROW_H};
use super::*;

/// 練習日の欄。番号は `Days::inputs` の順
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Field {
    Date,
    Start,
    End,
    Memo,
}

/// 出欠の1マス（練習日の ID と、名前）。同期で行が動いてもずれないように、番号では持たない
type Spot = (String, String);

/// まとめて選んでいる出欠（角の2マス）
pub(super) struct Range {
    from: Spot,
    to: Spot,
    /// 名前を押して選んだ（○ / △ / × は、離れた最後の行ではなく名前の下に出す）
    by_name: bool,
}

/// まとめて選んでいる出欠の、表の上での位置
pub(super) struct Picked {
    pub(super) rows: RangeInclusive<usize>,
    pub(super) cols: RangeInclusive<usize>,
    /// ○ / △ / × を下に出す列
    pub(super) bar: Option<usize>,
}

impl Picked {
    /// その行の分。○ / △ / × は、いちばん下の行にだけ出す
    pub(super) fn at_row(&self, row: usize) -> Picked {
        Picked { rows: self.rows.clone(), cols: self.cols.clone(), bar: self.bar.filter(|_| row == *self.rows.end()) }
    }
}

pub(super) fn attend_color(status: Attend) -> Hsla {
    match status {
        Attend::Yes => good(),
        Attend::Maybe => warn(),
        Attend::No => danger(),
    }
}

impl Days {
    /// 時刻の一覧を、今の時刻（なければ 21:00）が見えるところから出す
    pub(super) fn scroll_times(&mut self, now: &str, start: Option<&str>) {
        let now = clock_minutes(now).or(start.is_none().then_some(21 * 60));
        let before = |c: &String| now.is_some_and(|n| clock_minutes(c).is_some_and(|m| m < n));
        // 今の時刻の、2つ前の行から見せる（一覧の先頭は「未定」）
        let at = clock_choices(start).iter().filter(|c| before(c)).count();
        self.times = ScrollHandle::new();
        self.times.scroll_to_top_of_item(at.saturating_sub(1));
    }
}

/// 表の上に重ねて出すもの。画面からはみ出すときは、収まるところまでずらす
fn overlay(content: impl IntoElement) -> impl IntoElement {
    deferred(anchored().snap_to_window_with_margin(px(8.0)).child(content)).with_priority(1)
}

/// 欄（大きさ `cell`）のすぐ下に重ねて出すもの。下に入らなければ上に出し、直している行を隠さない。
/// 欄の左上に置いて使う
fn beside(cell: Size<Pixels>, content: impl IntoElement) -> impl IntoElement {
    let at = anchored()
        .position_mode(AnchoredPositionMode::Local)
        .attach(Bounds::new(Point::default(), cell), Anchor::BottomLeft)
        .anchor(Anchor::TopLeft)
        .offset(point(px(0.0), px(4.0)))
        .snap_to_window_with_margin(px(8.0));
    deferred(at.child(content)).with_priority(1)
}

/// 入れられない内容だったので、変えていないことの知らせ
pub(super) fn unchanged(why: &str) -> SharedString {
    format!("変えていません: {why}").into()
}

fn card() -> Div {
    div().bg(panel()).border_1().border_color(grid_major()).rounded_lg().shadow_lg().occlude()
}

impl PlannerView {
    /// 直している練習日（ID）と欄
    pub(super) fn editing_field(&self) -> Option<(&str, Field)> {
        let (id, field) = self.days.editing.as_ref()?;
        (self.mode == Mode::Schedule && self.selection == Selection::Session(id.clone())).then_some((id.as_str(), *field))
    }

    /// 欄を押した: その場で直せるようにする
    fn open_field(&mut self, id: &str, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        self.close_field(window, cx);
        let Some(s) = self.room.schedule.get(id) else { return };
        match field {
            Field::Date => self.days.calendar.show(&s.date),
            Field::Start => self.days.scroll_times(&s.start, None),
            Field::End => self.days.scroll_times(&s.end, Some(s.start.as_str()).filter(|s| !s.is_empty())),
            Field::Memo => {}
        }
        self.selection = Selection::Session(id.to_string());
        self.days.range = None;
        self.days.editing = Some((id.to_string(), field));
        self.days.inputs[field as usize].input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// 直していた欄を確定して閉じる。入れられない内容は、変えずに下の帯で知らせる
    pub(super) fn close_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_session_inputs(cx);
        let Some((_, field)) = self.days.editing.take() else { return };
        let input = &mut self.days.inputs[field as usize];
        if let Some(why) = input.refusal(cx) {
            self.status = unchanged(&why);
            input.discard(cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Esc: 直しかけた内容を捨てて閉じる
    fn cancel_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.days.inputs.iter_mut().for_each(|b| b.discard(cx));
        self.close_field(window, cx);
    }

    /// 一覧で選んだ時刻にする
    fn pick_time(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, field)) = self.days.editing.clone() else { return };
        self.days.inputs[field as usize].discard(cx);
        self.close_field(window, cx);
        if let Some(why) = (field == Field::Start).then(|| self.clash(&id, None, Some(value))).flatten() {
            self.status = unchanged(&why);
            return;
        }
        self.edit_schedule(cx, |schedule, _| {
            if let Some(s) = schedule.get_mut(&id) {
                *(if field == Field::Start { &mut s.start } else { &mut s.end }) = value.to_string();
            }
            schedule.sort();
        });
    }

    /// 日付か時刻の1マス。直しているときは、入力欄とカレンダー（時刻は一覧）を重ねて出す
    pub(super) fn when_cell(&self, s: &Session, field: Field, bold: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (name, w, text) = match field {
            Field::Date => ("date", 106.0, day_label(&s.date)),
            Field::Start => ("start", 56.0, s.start.clone()),
            _ => ("end", 56.0, s.end.clone()),
        };
        // 開始は、決めていないことが分かるように出す。終了は、書かない固定も多いので空けておく
        let unset = text.is_empty() && field == Field::Start;
        let blank = text.is_empty() && !unset;
        let id = s.id.clone();
        let cell = div()
            .id(SharedString::from(format!("{name}-{}", s.id)))
            .test_support()
            .w(px(w))
            .h(px(WHEN_H))
            .flex_none()
            .flex()
            .items_center()
            .rounded_md()
            .text_sm();
        if self.editing_field() == Some((s.id.as_str(), field)) {
            let input = Input::new(&self.days.inputs[field as usize].input).small().px_1();
            return self
                .escapes(cell.relative(), cx)
                .capture_any_mouse_down(cx.listener(|this, _, _, _| this.days.in_field = true))
                .child(input)
                .child(div().absolute().top_0().left_0().child(beside(size(px(w), px(WHEN_H)), self.render_choices(s, field, cx))));
        }
        cell.cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .map(|d| if field == Field::Date { d.pl_1() } else { d.justify_center() })
            .when(bold, |d| d.font_weight(FontWeight::BOLD))
            .when(unset, |d| d.text_color(text_faint()))
            .child(if unset { "未定".to_string() } else { text })
            .when(blank, |d| d.tooltip(|window, cx| Tooltip::new("終了の時刻").build(window, cx)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if !this.days.is_leftover_click(ev) {
                    this.open_field(&id, field, window, cx);
                }
            }))
    }

    /// 直している欄に重ねて出す、カレンダーか時刻の一覧。外を押すと確定する
    fn render_choices(&self, s: &Session, field: Field, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let choices = if field == Field::Date {
            div().w(px(260.0)).child(self.render_date_calendar(s, cx)).into_any_element()
        } else {
            let (now, start) = if field == Field::Start { (&s.start, None) } else { (&s.end, Some(s.start.as_str())) };
            let start = start.filter(|s| !s.is_empty());
            self.render_times(now, start, cx, |this, value, window, cx| this.pick_time(value, window, cx)).into_any_element()
        };
        card()
            .id("session-editor")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if !std::mem::take(&mut this.days.in_field) {
                    this.close_field(window, cx);
                }
            }))
            // 確定できなかったら、書き直すまで理由を出す
            .when_some(self.days.inputs[field as usize].refusal(cx), |d, why| {
                let w = if field == Field::Date { 260.0 } else { TIMES_W };
                d.child(div().id("session-refused").test_support().max_w(px(w)).text_xs().text_color(danger()).child(why))
            })
            .child(choices)
    }

    /// Esc で、直しかけた内容を捨てて閉じる欄
    fn escapes<E: InteractiveElement>(&self, d: E, cx: &mut Context<Self>) -> E {
        d.on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                this.cancel_field(window, cx);
                cx.stop_propagation();
            }
        }))
    }

    /// 表のどこかを押した（下の要素より先に呼ばれる）
    pub(super) fn press_begins(&mut self) {
        let when = self.editing_field().is_some_and(|(_, field)| field != Field::Memo);
        self.days.closed_popup = when || self.days.range.is_some() || self.selection == Selection::NewSessions;
        self.days.in_field = false;
    }

    /// 30分きざみの時刻の一覧。`start` があれば終了の一覧で、長さも出す
    pub(super) fn render_times<P>(&self, now: &str, start: Option<&str>, cx: &Context<Self>, pick: P) -> impl IntoElement + use<P>
    where
        P: Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + Clone + 'static,
    {
        let choices = std::iter::once(String::new()).chain(clock_choices(start));
        div()
            .id("times")
            .w(px(TIMES_W))
            .h(px(236.0))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.days.times)
            .text_sm()
            .children(choices.map(|value| {
                let on = value == now;
                let label = if value.is_empty() { "未定".to_string() } else { value.clone() };
                let span = start.and_then(|s| clock_span(s, &value));
                let pick = pick.clone();
                div()
                    .id(SharedString::from(format!("time-{label}")))
                    .test_support()
                    .h(px(28.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(surface_hover()))
                    .when(on, |d| d.bg(accent().opacity(0.28)).font_weight(FontWeight::BOLD))
                    .child(label)
                    .when_some(span, |d, span| d.child(div().text_xs().text_color(text_dim()).child(span)))
                    .on_click(cx.listener(move |this, _, window, cx| pick(this, &value, window, cx)))
            }))
    }

    /// メモの1マス。その場で書ける
    pub(super) fn memo_cell(&self, s: &Session, cx: &mut Context<Self>) -> AnyElement {
        let cell = div().flex_1().min_w(px(80.0));
        if self.editing_field() == Some((s.id.as_str(), Field::Memo)) {
            let input = Input::new(&self.days.inputs[Field::Memo as usize].input).small();
            // 狭い窓でも書いた文が見えるように、書いている間は左へ広げて、人数や出欠に重ねる
            let wide = div()
                .id("memo-editor")
                .test_support()
                .absolute()
                .right_0()
                .top_0()
                .w_full()
                .min_w(px(320.0))
                .bg(panel())
                .rounded_md()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_field(window, cx)))
                .child(input);
            return self.escapes(cell.relative().h(px(24.0)), cx).child(wide).into_any_element();
        }
        let (id, memo) = (s.id.clone(), SharedString::from(s.memo.clone()));
        cell.id(SharedString::from(format!("memo-{id}")))
            .test_support()
            .h(px(28.0))
            .flex()
            .items_center()
            .px_2()
            .rounded_md()
            .text_xs()
            .text_color(text_dim())
            .cursor_text()
            .hover(|d| d.bg(surface_hover()))
            .child(div().min_w_0().truncate().child(memo.clone()))
            .when(!memo.is_empty(), |d| d.tooltip(move |window, cx| Tooltip::new(memo.clone()).build(window, cx)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if !this.days.is_leftover_click(ev) {
                    this.open_field(&id, Field::Memo, window, cx);
                }
            }))
            .into_any_element()
    }

    /// 表の下の「練習日を追加する」と、重ねて出すカレンダー
    pub(super) fn render_add_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.selection == Selection::NewSessions;
        div()
            .relative()
            .flex_none()
            .flex()
            .px_1()
            .py_1()
            .child(
                Button::new("schedule-add")
                    .small()
                    .ghost()
                    .icon(Ic::Plus)
                    .label("練習日を追加する")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_new_sessions(window, cx))),
            )
            .when(open, |d| {
                let calendar = card()
                    .p_3()
                    .child(self.render_new_sessions(cx))
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| this.toggle_new_sessions(window, cx)))
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "escape" {
                            this.toggle_new_sessions(window, cx);
                            cx.stop_propagation();
                        }
                    }));
                d.child(div().absolute().top_1().left_3().child(overlay(calendar)))
            })
    }

    // ─── 出欠をまとめて付ける ───

    /// 名前の見出し。押すと、その人のこれからの日をまとめて選ぶ
    pub(super) fn render_member_head(&self, member: &str, col: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let me = self.my_name() == Some(member);
        // 外した人と助っ人（答えだけがある）は、部屋のメンバーと見分けられるように薄くする
        let guest = self.room.members().iter().all(|p| p.name != member);
        let on = self.days.range.as_ref().is_some_and(|r| r.by_name && r.from.1 == member);
        let name = member.to_string();
        div()
            .id(SharedString::from(format!("member-head-{col}")))
            .test_support()
            .relative()
            .w(px(COL_W))
            .h(px(24.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .when(me, |d| d.text_color(accent()).font_weight(FontWeight::BOLD))
            .child(div().overflow_hidden().whitespace_nowrap().when(guest, |d| d.opacity(0.55)).child(name.clone()))
            .when(!on, |d| {
                let who = if guest { "（部屋のメンバーではない人）" } else { "" };
                let tip = SharedString::from(format!("{name}{who}: これからの日をまとめて選ぶ"));
                d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.pick_member(&name, cx)))
            .when(on, |d| d.child(self.render_marks(cx)))
    }

    fn pick_member(&mut self, member: &str, cx: &mut Context<Self>) {
        let today = platform::today();
        let sessions = &self.room.schedule.sessions;
        let (Some(first), Some(last)) = (sessions.iter().find(|s| s.date >= today), sessions.last()) else { return };
        let spot = |s: &Session| (s.id.clone(), member.to_string());
        self.days.range = Some(Range { from: spot(first), to: spot(last), by_name: true });
        cx.notify();
    }

    /// 出欠のマスを押した
    pub(super) fn start_range(&mut self, spot: Spot, cx: &mut Context<Self>) {
        self.days.range = Some(Range { from: spot.clone(), to: spot, by_name: false });
        self.days.dragging = true;
        cx.notify();
    }

    /// 押したまま、マスの上に来た
    pub(super) fn extend_range(&mut self, spot: &Spot, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.days.dragging {
            return;
        }
        // 窓の外で離していた
        if ev.pressed_button != Some(MouseButton::Left) {
            return self.end_range(cx);
        }
        if let Some(r) = self.days.range.as_mut().filter(|r| r.to != *spot) {
            r.to = spot.clone();
            cx.notify();
        }
    }

    /// 離した。1マスだけなら、まとめて選んだことにしない（クリックとして次の答えになる）
    pub(super) fn end_range(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.days.dragging) {
            return;
        }
        if self.days.range.as_ref().is_some_and(|r| r.from == r.to) {
            self.days.range = None;
        }
        cx.notify();
    }

    /// まとめて選んでいる出欠の位置。同期で練習日や人がなくなっていたら None
    pub(super) fn range_rect(&self, members: &[String]) -> Option<Picked> {
        let r = self.days.range.as_ref()?;
        let row = |s: &Spot| self.room.schedule.sessions.iter().position(|x| x.id == s.0);
        let col = |s: &Spot| members.iter().position(|m| *m == s.1);
        let (a, b, c, d) = (row(&r.from)?, row(&r.to)?, col(&r.from)?, col(&r.to)?);
        let bar = (!self.days.dragging && !r.by_name).then_some(c.min(d));
        Some(Picked { rows: a.min(b)..=a.max(b), cols: c.min(d)..=c.max(d), bar })
    }

    /// 選んでいる出欠をすべて同じ答えにする（None なら消す）。元に戻すのは1回
    fn mark_range(&mut self, status: Option<Attend>, cx: &mut Context<Self>) {
        let members = self.schedule_members();
        let Some(p) = self.range_rect(&members) else { return };
        self.days.range = None;
        let ids: Vec<String> = self.room.schedule.sessions[p.rows].iter().map(|s| s.id.clone()).collect();
        self.edit_schedule(cx, |schedule, _| {
            for id in &ids {
                for m in &members[p.cols.clone()] {
                    schedule.set_reply(id, m, status);
                }
            }
        });
    }

    /// 選んだ出欠の下に出す ○ / △ / × / 消す
    pub(super) fn render_marks(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mark = |id: &'static str, text: &'static str, tip: &'static str, color: Hsla, status: Option<Attend>| {
            div()
                .id(id)
                .test_support()
                .w(px(38.0))
                .h(px(32.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(surface_hover()))
                .text_color(color)
                .when(status.is_some(), |d| d.text_base().font_weight(FontWeight::BOLD))
                .child(text)
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.mark_range(status, cx);
                }))
        };
        let answers = [("mark-yes", Attend::Yes), ("mark-maybe", Attend::Maybe), ("mark-no", Attend::No)];
        let bar = card()
            .flex()
            .gap_0p5()
            .p_1()
            .text_xs()
            .children(answers.map(|(id, a)| mark(id, a.mark(), a.label(), attend_color(a), Some(a))))
            .child(mark("mark-clear", "消す", "答えを消す", text_dim(), None))
            // 下のマスを押したことにしない
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.days.range = None;
                cx.notify();
            }));
        div().absolute().top_0().left_0().child(beside(size(px(COL_W), px(ROW_H)), bar))
    }
}

/// 日付・時刻の欄の高さと、時刻の一覧の幅
const WHEN_H: f32 = 28.0;
const TIMES_W: f32 = 132.0;
