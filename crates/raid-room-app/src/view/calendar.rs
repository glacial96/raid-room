//! 日付を選ぶカレンダー（docs/specs/schedule.md の 3）。
//!
//! 練習日をまとめて足すときと、練習日の日付を直すときに使う。どちらも表の上に重ねて出す。

use std::collections::BTreeSet;

use raid_room_core::Session;
use raid_room_core::schedule::{add_days, month_days, parse_clock, parse_date, shift_month};

use super::schedule_edit::unchanged;
use super::*;

const WEEKDAYS: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];
const DAY_H: f32 = 34.0;

pub(super) struct Calendar {
    /// 出している月
    month: (i32, u32),
    /// 足す日として選んだ日。足すか選び直すまで残す（途中でほかを見ても、選び直さずに済むように）
    pub(super) picked: BTreeSet<String>,
    /// 選んだ日を足す部屋（別の部屋に持ち越さない）
    room: String,
    /// 足す練習日の開始・終了
    pub(super) clock: [Entity<InputState>; 2],
    /// 足す日をドラッグで選んでいる途中
    drag: Option<DayDrag>,
    /// 時刻の一覧を出している欄（0 開始、1 終了）
    clock_open: Option<usize>,
    _subs: [Subscription; 2],
}

/// 押した日から今の日までを、まとめて選ぶ（選んであった日から始めたら外す）
struct DayDrag {
    from: String,
    to: String,
    remove: bool,
    /// 押す前に選んでいた日
    base: BTreeSet<String>,
}

/// カレンダーを何に使っているか
#[derive(Clone, Copy, PartialEq)]
enum Use {
    /// 足す日を選ぶ（いくつでも。過ぎた日は選べない）
    Add,
    /// 練習日の日付を直す（1日）
    Move,
}

impl Calendar {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let clock = ["開始", "終了"].map(|ph| cx.new(|cx| InputState::new(window, cx).placeholder(ph)));
        let _subs = clock.each_ref().map(|i| {
            cx.subscribe_in(i, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.close_clock(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
        });
        // 月は、開くときに `show` で決める
        Self { month: (2027, 1), picked: BTreeSet::new(), room: String::new(), clock, drag: None, clock_open: None, _subs }
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.clock.iter().any(|i| i.focus_handle(cx).is_focused(window))
    }

    /// その日のある月を出す
    pub(super) fn show(&mut self, date: &str) {
        if let Some((y, m, _)) = parse_date(date) {
            self.month = (y, m);
        }
    }

    /// 書いてある開始・終了。空なら空、読めなければ None
    fn read_clock(&self, i: usize, cx: &App) -> Option<String> {
        let text = self.clock[i].read(cx).value().trim().to_string();
        if text.is_empty() { Some(text) } else { parse_clock(&text) }
    }
}

impl PlannerView {
    /// 時刻の欄を押した: 一覧を出す
    fn open_clock(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.days.calendar.clock_open != Some(i) {
            let (value, start) = self.clock_list(i, cx);
            self.days.scroll_times(&value, start.as_deref());
            self.days.calendar.clock_open = Some(i);
            cx.notify();
        }
    }

    /// 時刻の欄から離れて、一覧を閉じる
    fn close_clock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.days.calendar.clock_open = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// 足す練習日の、開始・終了の今の値と、終了なら開始の時刻
    fn clock_list(&self, i: usize, cx: &App) -> (String, Option<String>) {
        let c = &self.days.calendar;
        let start = || c.read_clock(0, cx).filter(|s| !s.is_empty());
        (c.read_clock(i, cx).unwrap_or_default(), if i == 1 { start() } else { None })
    }

    /// 足す日をドラッグで選ぶ。`day` は、今マウスのある日
    fn drag_days(&mut self, day: &str, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let c = &mut self.days.calendar;
        if ev.pressed_button != Some(MouseButton::Left) {
            c.drag = None;
        }
        let Some(drag) = c.drag.as_mut().filter(|d| d.to != day) else { return };
        drag.to = day.to_string();
        let (a, b) = if drag.from.as_str() < day { (drag.from.as_str(), day) } else { (day, drag.from.as_str()) };
        let today = platform::today();
        let taken = |d: &str| self.room.schedule.sessions.iter().any(|s| s.date == d);
        // 通り過ぎただけの、もう練習日のある日は選ばない（押した日は、昼と夜の2回などのために選べる）
        let span: BTreeSet<String> = std::iter::successors(Some(a.to_string()), |d| add_days(d, 1))
            .take_while(|d| d.as_str() <= b)
            .filter(|d| *d == drag.from || (*d >= today && !taken(d)))
            .collect();
        c.picked = if drag.remove { &drag.base - &span } else { &drag.base | &span };
        cx.notify();
    }

    /// 練習日を足すカレンダーを開く・閉じる。時刻は最後の練習日と同じにし、まだ足していない日のある月を出す
    pub(super) fn toggle_new_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_field(window, cx);
        self.days.range = None;
        (self.days.calendar.drag, self.days.calendar.clock_open) = (None, None);
        if self.selection != Selection::NewSessions {
            let today = platform::today();
            let c = &mut self.days.calendar;
            let same_room = c.room == self.room_id;
            c.room.clone_from(&self.room_id);
            c.picked.retain(|d| same_room && *d >= today);
            if let Some(first) = c.picked.first().cloned() {
                c.show(&first);
            } else {
                let last = self.room.schedule.sessions.last();
                let next = last.and_then(|s| add_days(&s.date, 1)).filter(|d| *d > today).unwrap_or(today);
                self.days.calendar.show(&next);
                let clock = last.map(|s| [s.start.clone(), s.end.clone()]).unwrap_or_else(|| ["21:00".into(), String::new()]);
                for (input, v) in self.days.calendar.clock.iter().zip(clock) {
                    input.update(cx, |s, cx| s.set_value(v, window, cx));
                }
            }
        }
        self.toggle_panel(Selection::NewSessions, cx);
    }

    /// 選んだ日をまとめて足す。1日だけなら、その練習日を選ぶ（メモなどを続けて書けるように）
    pub(super) fn add_sessions(&mut self, dates: &BTreeSet<String>, start: &str, end: &str, cx: &mut Context<Self>) {
        let added = self.edit_schedule(cx, |s, salt| s.add_all(dates, start, end, salt));
        self.selection = match added.as_slice() {
            [one] => Selection::Session(one.clone()),
            _ => {
                // パネルが閉じて、押したところに表が来る
                self.days.rows_shifted();
                Selection::None
            }
        };
    }

    fn add_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let c = &self.days.calendar;
        let (Some(start), Some(end)) = (c.read_clock(0, cx), c.read_clock(1, cx)) else { return };
        // 時刻の欄がなくなったあとも、Ctrl+Z が届くように
        self.focus.focus(window, cx);
        let dates = std::mem::take(&mut self.days.calendar.picked);
        self.add_sessions(&dates, &start, &end, cx);
    }

    /// まとめて選ぶ（曜日・毎日）。もう全部選んでいれば外す。過ぎた日と、もう練習日がある日は選ばない
    fn pick_all(&mut self, weekday: Option<usize>, cx: &mut Context<Self>) {
        let days = self.open_days(weekday);
        let picked = &mut self.days.calendar.picked;
        if days.iter().all(|d| picked.contains(d)) {
            picked.retain(|d| !days.contains(d));
        } else {
            picked.extend(days);
        }
        cx.notify();
    }

    /// 出している月の、まだ練習日のないこれからの日（曜日を決めたら、その曜日だけ）
    fn open_days(&self, weekday: Option<usize>) -> Vec<String> {
        let (y, m) = self.days.calendar.month;
        let (lead, days) = month_days(y, m);
        let today = platform::today();
        let taken: HashSet<&str> = self.room.schedule.sessions.iter().map(|s| s.date.as_str()).collect();
        let on = |i: usize| weekday.is_none_or(|w| (lead + i) % 7 == w);
        days.into_iter().enumerate().filter(|(i, d)| on(*i) && *d >= today && !taken.contains(d.as_str())).map(|(_, d)| d).collect()
    }

    fn click_day(&mut self, day: &str, how: Use, cx: &mut Context<Self>) {
        match how {
            Use::Add => {
                let picked = &mut self.days.calendar.picked;
                let base = picked.clone();
                let remove = picked.remove(day);
                if !remove {
                    picked.insert(day.to_string());
                }
                self.days.calendar.drag = Some(DayDrag { from: day.into(), to: day.into(), remove, base });
            }
            Use::Move => {
                let Some((id, _)) = self.days.editing.take() else { return };
                // 書きかけの日付は、いま選んだ日に変わる。書きかけの時刻やメモは先に入れる
                self.days.inputs[0].discard(cx);
                self.commit_session_inputs(cx);
                if let Some(why) = self.clash(&id, Some(day), None) {
                    self.status = unchanged(&why);
                    return cx.notify();
                }
                self.edit_schedule(cx, |schedule, _| {
                    if let Some(s) = schedule.get_mut(&id) {
                        s.date = day.to_string();
                    }
                    schedule.sort();
                });
            }
        }
        cx.notify();
    }

    /// 練習日の日付を選ぶカレンダー
    pub(super) fn render_date_calendar(&self, s: &Session, cx: &Context<Self>) -> impl IntoElement + use<> {
        self.render_month(Use::Move, &|d| d == s.date, cx)
    }

    /// 練習日を足すカレンダー（表の下の「練習日を追加する」に重ねて出す）
    pub(super) fn render_new_sessions(&self, cx: &Context<Self>) -> impl IntoElement {
        let c = &self.days.calendar;
        let clock = [0, 1].map(|i| c.read_clock(i, cx));
        let unread = clock.iter().any(Option::is_none);
        let start = clock[0].clone().unwrap_or_default();
        let same = c.picked.iter().filter(|d| self.room.schedule.has(d, &start)).count();
        let n = c.picked.len() - same;
        // 「1日を足す」だと、日付（ついたち）に読める
        let (y, m) = c.month;
        let month = format!("{y:04}-{m:02}-");
        let label = match c.picked.iter().filter(|d| !d.starts_with(&month) && !self.room.schedule.has(d, &start)).count() {
            _ if n == 0 => "練習日を追加する".to_string(),
            0 => format!("{n}件を追加する"),
            others => format!("{n}件を追加する（ほかの月の{others}件も）"),
        };
        let field = |i: usize| {
            div()
                .id(SharedString::from(format!("clock-{i}")))
                .test_support()
                .flex_1()
                .child(Input::new(&c.clock[i]).small())
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.open_clock(i, cx)))
        };
        let times = c.clock_open.map(|i| {
            let (now, start) = self.clock_list(i, cx);
            self.render_times(&now, start.as_deref(), cx, move |this, value, window, cx| {
                this.days.calendar.clock[i].update(cx, |s, cx| s.set_value(value, window, cx));
                this.close_clock(window, cx);
            })
        });
        let main = div()
            .w(px(280.0))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .child(self.render_month(Use::Add, &|d| c.picked.contains(d), cx))
                    // 日を選びはじめたら、時刻の一覧は閉じる
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            if this.days.calendar.clock_open.is_some() {
                                this.close_clock(window, cx);
                            }
                        }),
                    )
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.days.calendar.drag = None)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(Ic::Clock).size(px(14.0)).text_color(text_dim()))
                    .child(field(0))
                    .child(div().text_color(text_dim()).child("〜"))
                    .child(field(1)),
            )
            .when(unread, |d| d.child(div().text_xs().text_color(danger()).child("時刻は 21:00 の形で書いてください")))
            .when(!unread && same > 0, |d| {
                d.child(div().text_xs().text_color(text_dim()).child(format!("同じ時刻の練習日がある{same}件は追加しません")))
            })
            .child(
                Button::new("new-sessions-add")
                    .primary()
                    .w_full()
                    .label(label)
                    .disabled(n == 0 || unread)
                    .on_click(cx.listener(|this, _, window, cx| this.add_picked(window, cx))),
            );
        div().id("new-sessions").test_support().flex().items_end().gap_2().child(main).children(times)
    }

    /// 1か月のカレンダー。練習日のある日に点を付ける
    fn render_month(&self, how: Use, picked: &dyn Fn(&str) -> bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (y, m) = self.days.calendar.month;
        let (lead, days) = month_days(y, m);
        let today = platform::today();
        let turn = |id: &'static str, icon: Ic, tip: &'static str, n: i32| {
            icon_btn(id, icon, tip).on_click(cx.listener(move |this, _, _, cx| {
                let c = &mut this.days.calendar;
                c.month = shift_month(c.month, n);
                cx.notify();
            }))
        };
        let head = div()
            .flex()
            .items_center()
            .gap_1()
            .child(turn("month-back", Ic::ChevronLeft, "前の月", -1))
            .child(div().w(px(104.0)).whitespace_nowrap().text_center().font_weight(FontWeight::SEMIBOLD).child(format!("{y}年{m}月")))
            .child(turn("month-next", Ic::ChevronRight, "次の月", 1))
            .child(div().flex_1())
            .when(how == Use::Add, |d| {
                d.child(
                    Button::new("pick-every-day")
                        .small()
                        .label("毎日")
                        .tooltip("この月の空いている日をすべて選ぶ・外す")
                        .disabled(self.open_days(None).is_empty())
                        .on_click(cx.listener(|this, _, _, cx| this.pick_all(None, cx))),
                )
            });
        let day_color = |w: usize| match w {
            0 => danger(),
            6 => accent(),
            _ => text_main(),
        };
        let weekdays = div().flex().gap_0p5().children(WEEKDAYS.iter().enumerate().map(|(w, name)| {
            let cell = div()
                .id(SharedString::from(format!("weekday-{w}")))
                .test_support()
                .flex_1()
                .h(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_xs()
                .text_color(day_color(w))
                .child(*name);
            if how == Use::Move || self.open_days(Some(w)).is_empty() {
                return cell;
            }
            let tip = SharedString::from(format!("この月の{name}曜をすべて選ぶ・外す"));
            cell.bg(surface())
                .cursor_pointer()
                .hover(|d| d.bg(surface_hover()))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_all(Some(w), cx)))
        }));
        // 選んだ日の上の文字。ダークの青は明るいので、濃い色にする
        let on_picked = if theme::is_dark() { bg() } else { on_bubble() };
        let cell = |i: usize, date: &String| {
            let on = picked(date);
            let closed = how == Use::Add && *date < today;
            let there: Vec<String> = self.room.schedule.sessions.iter().filter(|s| s.date == *date).map(Session::label).collect();
            let color = if on { on_picked } else { day_color((lead + i) % 7) };
            let day = date.clone();
            div()
                .id(SharedString::from(format!("day-{date}")))
                .test_support()
                .flex_1()
                .h(px(DAY_H))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_color(if closed { text_faint() } else { color })
                .when(on, |d| d.bg(accent()).font_weight(FontWeight::BOLD))
                .when(*date == today, |d| d.border_1().border_color(accent()))
                .child((i + 1).to_string())
                .when(!there.is_empty(), |d| {
                    let dot = if on { on_picked } else { good() };
                    let tip = SharedString::from(format!("練習日: {}", there.join("、")));
                    d.child(div().absolute().bottom(px(3.0)).size(px(5.0)).rounded_full().bg(dot))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .when(!closed, |d| {
                    let d = d.cursor_pointer().when(!on, |d| d.hover(|d| d.bg(surface_hover())));
                    let over = day.clone();
                    match how {
                        Use::Add => d
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.click_day(&day, how, cx)))
                            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| this.drag_days(&over, ev, cx))),
                        Use::Move => d.on_click(cx.listener(move |this, _, _, cx| this.click_day(&day, how, cx))),
                    }
                })
                .into_any_element()
        };
        let blank = || div().flex_1().h(px(DAY_H)).into_any_element();
        let mut cells: Vec<AnyElement> = (0..lead).map(|_| blank()).collect();
        cells.extend(days.iter().enumerate().map(|(i, d)| cell(i, d)));
        // どの月も6週ぶんの高さにする（月をめくっても、下のボタンが動かないように）
        cells.resize_with(42, blank);
        let mut weeks = Vec::new();
        while !cells.is_empty() {
            weeks.push(div().flex().gap_0p5().children(cells.drain(..7).collect::<Vec<_>>()));
        }
        div().flex().flex_col().gap_1().child(head).child(weekdays).child(div().flex().flex_col().gap_0p5().children(weeks))
    }
}
