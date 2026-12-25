//! 練習のログを、読むだけの軽減表として見る画面2つ（docs/specs/live-review.md）。
//!
//! - 軽減表の「振り返り」: 開いている軽減表の予定とのずれを重ねる。ワイプのたびに最新の回を取る
//! - 「ログから軽減を見る」: どのパーティのログでも、入っていた軽減を出す。軽減表とは比べない
//!
//! 表は軽減表と同じもの（`board.rs` の `Table`）が描く。それぞれに URL と読んだ回を持つ
//! （ほかのパーティのログを見ても、部屋の振り返りに混ざらないように）。
//!
//! 何も保存しない。URL も読んだ回も、アプリを閉じると消える。

use raid_room_core::{Member, Pull, PullView};
use raid_room_fflogs::{Fight, Listed, ReportRef};

use super::sidebar::Menu;
use super::*;

/// ログの画面1つの状態
pub(super) struct LiveLog {
    pub(super) url: Entity<InputState>,
    /// 取っている処理（捨てると止まる）
    task: Option<Task<()>>,
    busy: bool,
    msg: Option<String>,
    /// 軽減表の「振り返り」（予定と比べる）か
    against_plan: bool,
    /// 読んだレポートと、名前を伏せて読んだか
    report: Option<(ReportRef, bool)>,
    /// そのレポートの戦闘（新しい順）
    fights: Vec<Fight>,
    /// 読んだ回（見比べて行き来しても、FF Logs に問い合わせ直さない）
    pulls: HashMap<u64, Pull>,
    /// 表に出している回
    shown: Option<u64>,
    /// 出している回を軽減表の形にしたものと、そのパッチの定義
    pub(super) view: PullView,
    book: SkillBook,
    pub(super) board: Board,
    /// 表に出さないメンバーと、「自分」（ログのメンバーの ID）
    hidden: Vec<String>,
    me: Option<String>,
    _sub: Subscription,
}

impl LiveLog {
    pub(super) fn new(against_plan: bool, book: SkillBook, window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("FF Logs の URL（https://ja.fflogs.com/reports/...）"));
        let sub = cx.subscribe_in(&url, window, move |this, _, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.fetch_live(against_plan, cx);
            }
        });
        Self {
            url,
            task: None,
            busy: false,
            msg: None,
            against_plan,
            report: None,
            fights: Vec::new(),
            pulls: HashMap::new(),
            shown: None,
            view: PullView::default(),
            book,
            board: Board::new(),
            hidden: Vec::new(),
            me: None,
            _sub: sub,
        }
    }

    pub(super) fn table<'a>(&'a self, app: &'a PlannerView) -> Table<'a> {
        Table {
            app,
            plan: &self.view.plan,
            book: &self.book,
            board: &self.board,
            ui: &app.ui,
            hidden: &self.hidden,
            me: self.me.as_deref(),
            log: Some(&self.view),
        }
    }

    /// 表に出している回の、一覧での位置（0 がいちばん新しい）
    fn shown_index(&self) -> Option<usize> {
        self.fights.iter().position(|f| Some(f.id) == self.shown)
    }
}

impl PlannerView {
    /// 今の画面のログ（「振り返り」か「ログから軽減を見る」）
    fn live(&self) -> &LiveLog {
        self.live_of(self.mode != Mode::Log)
    }

    /// 今の画面が、ログを映した表なら、そのログ
    pub(super) fn shown_log(&self) -> Option<&LiveLog> {
        Some(self.live()).filter(|l| self.mode.shows_log() && l.shown.is_some())
    }

    fn live_of(&self, against_plan: bool) -> &LiveLog {
        if against_plan { &self.review } else { &self.log }
    }

    pub(super) fn live_mut(&mut self, against_plan: bool) -> &mut LiveLog {
        if against_plan { &mut self.review } else { &mut self.log }
    }

    /// 最新の回を出す（「ログから軽減を見る」で URL が戦闘を指していれば、その戦闘）。
    /// FF Logs の問い合わせには1時間の上限があるので、押したときだけ問い合わせる
    pub(super) fn fetch_live(&mut self, against_plan: bool, cx: &mut Context<Self>) {
        let mut report = match ReportRef::parse(&self.live_of(against_plan).url.read(cx).value()) {
            Ok(r) => r,
            Err(_) => {
                let live = self.live_mut(against_plan);
                (live.task, live.busy) = (None, false);
                live.msg = Some("FF Logs のレポートの URL を貼ってください".into());
                cx.notify();
                return;
            }
        };
        if against_plan {
            report.fight = None; // 練習しながら使うので、貼ったときの戦闘でなく、いつも最新の回
        }
        self.read_live(against_plan, report, cx);
    }

    /// 一覧で選んだ回を出す
    fn pick_live(&mut self, against_plan: bool, id: u64, cx: &mut Context<Self>) {
        let Some((report, _)) = &self.live_of(against_plan).report else { return };
        let report = ReportRef { fight: Some(id), ..report.clone() };
        self.read_live(against_plan, report, cx);
    }

    /// `report` の戦闘（番号がなければ最新の回）を出す。もう読んだ回なら問い合わせない
    fn read_live(&mut self, against_plan: bool, report: ReportRef, cx: &mut Context<Self>) {
        cx.notify();
        let anonymize = self.ui.import_anonymize;
        let live = self.live_mut(against_plan);
        (live.task, live.busy, live.msg) = (None, false, None);
        let same = live.report.as_ref().is_some_and(|(r, a)| r.code == report.code && *a == anonymize);
        let known: Vec<u64> = live.pulls.keys().copied().filter(|_| same).collect();
        if let Some(id) = report.fight.filter(|id| known.contains(id)) {
            if live.shown == Some(id) {
                live.msg = Some("もう表示しています".into());
            } else {
                self.show_live(against_plan, id, true);
            }
            return;
        }
        let Some(auth) = self.fflogs_auth() else {
            // 接続の案内は、取り込みのパネルと同じもの
            self.ff_setup_open = true;
            self.selection = Selection::Import;
            return;
        };
        let skills = self.skills.clone();
        let opts = raid_room_fflogs::Options { anonymize, include_casts: false };
        let task = cx.spawn(async move |this, cx| {
            let asked = report.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = auth.client().await?;
                    raid_room_fflogs::listed_pull(&client, &asked, &known, &skills, &opts).await
                })
                .await;
            this.update(cx, |this, cx| this.live_fetched(against_plan, (report, anonymize), result, cx)).ok();
        });
        let live = self.live_mut(against_plan);
        (live.task, live.busy) = (Some(task), true);
    }

    /// 取った結果を画面に出す
    pub(super) fn live_fetched(
        &mut self,
        against_plan: bool,
        report: (ReportRef, bool),
        result: Result<Listed<Pull>, raid_room_fflogs::Error>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        self.live_mut(against_plan).busy = false;
        let Listed { fights, picked, log } = match result {
            Ok(l) => l,
            Err(e) => {
                let msg = self.fflogs_failed(&e);
                self.live_mut(against_plan).msg = Some(msg);
                return;
            }
        };
        let live = self.live_mut(against_plan);
        let Some(id) = picked else {
            live.msg = Some("終わった戦闘がまだありません".into());
            return;
        };
        // 別のレポートの回は、番号が同じでも別の戦闘
        if live.report.as_ref().is_none_or(|(r, anonymize)| r.code != report.0.code || *anonymize != report.1) {
            live.pulls.clear();
            live.shown = None;
        }
        let chosen = report.0.fight == Some(id);
        // 頼んだ戦闘を見ているつもりにならないように
        let instead =
            report.0.fight.filter(|_| !chosen).map(|n| format!("{n}番の戦闘は、ないか終わっていないので、最新の回を出しています"));
        live.report = Some(report);
        live.fights = fights;
        live.pulls.extend(log.map(|pull| (id, pull)));
        if live.shown == Some(id) {
            live.msg = instead.or_else(|| (!chosen).then(|| "これが最新の回です".into()));
        } else {
            live.msg = instead;
            self.show_live(against_plan, id, chosen);
        }
    }

    /// 読んだ回を表に出す。`chosen`（人が回を選んだ）なら、選んでいた攻撃を見比べられるように、同じ攻撃を同じ高さに出す
    fn show_live(&mut self, against_plan: bool, id: u64, chosen: bool) {
        let live = self.live_mut(against_plan);
        live.shown = Some(id);
        let before = std::mem::take(&mut live.view.plan);
        let old_y = |board: &Board, e: &str| before.event(e).map(|e| board.y_of(e.time));
        // 前の回で選んでいたものは、同じ ID でも別のもの
        let picked = match std::mem::replace(&mut self.selection, Selection::None) {
            Selection::LogEvent(e) if chosen && self.mode.shows_log() => old_y(&self.live_of(against_plan).board, &e).map(|y| (e, y)),
            Selection::LogEvent(_) | Selection::LogUse(_) => None,
            other => {
                self.selection = other;
                None
            }
        };
        self.refresh_log(against_plan);
        // はじめて出すときは、まだ描いていないので、軽減表の表の高さで見積もる
        let height = |b: &Board| f32::from(b.scroll.bounds().size.height);
        let view_h = [height(&self.live_of(against_plan).board), height(&self.board), 600.0].into_iter().find(|h| *h > 0.0).unwrap_or(0.0);
        let live = self.live_mut(against_plan);
        let same = picked.and_then(|(e, y)| raid_room_core::same_attack(&before, &e, &live.view.plan).map(|e| (e.id.clone(), e.time, y)));
        if let Some((event, t, y)) = same {
            let top = f32::from(live.board.scroll.offset().y) + y - live.board.y_of(t);
            live.board.scroll.set_offset(point(px(0.0), px(top.min(0.0))));
            self.selection = Selection::LogEvent(event);
        } else if against_plan {
            // 倒れたあたり（終わり）から見る
            let end = live.view.end;
            live.board.scroll_to_end(end, view_h);
        } else {
            live.board.scroll.set_offset(point(px(0.0), px(0.0)));
        }
    }

    /// 見えている画面がログなら、表を作り直す（軽減表や表示の設定が変わったとき、画面を開いたとき）
    pub(super) fn refresh_live(&mut self) {
        if self.mode.shows_log() {
            self.refresh_log(self.mode != Mode::Log);
        }
    }

    /// 「振り返り」で、開いている軽減表と同じボスなら、予定との違いを足す
    fn refresh_log(&mut self, against_plan: bool) {
        let live = self.live_of(against_plan);
        let Some(pull) = live.shown.and_then(|id| live.pulls.get(&id)) else { return };
        let book = self.skills.for_plan(&pull.plan).unwrap_or(&self.book).clone();
        let planned = (against_plan && raid_room_core::comparable(&self.plan, pull)).then_some((&self.plan, &self.book));
        let view = raid_room_core::pull_view(planned, pull, &book);
        // 自分の列と隠す列は、結び付いた軽減表のメンバーに合わせる
        let of = |plan_id: &str| view.members.iter().find(|(_, p)| p == plan_id).map(|(l, _)| l.clone());
        let me = self.my_member().and_then(|m| of(&m.id));
        let hidden: Vec<String> = self.meta.hidden_members.iter().filter_map(|id| of(id)).collect();
        let live = if against_plan { &mut self.review } else { &mut self.log };
        live.board.refresh(&view.plan, &book, &self.ui, false, Some(&view));
        (live.view, live.book, live.me, live.hidden) = (view, book, me, hidden);
    }

    // ─── 描画 ───

    /// ログの URL と取得（ツールバーの場所に出す）
    pub(super) fn render_live_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let live = self.live();
        let against_plan = live.against_plan;
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .when(!against_plan, |d| {
                d.child(Icon::new(Ic::Timer).size(px(16.0)).text_color(accent()))
                    .child(div().flex_none().text_base().font_weight(FontWeight::BOLD).child("ログから軽減を見る"))
            })
            .child(
                div()
                    .w(px(380.0))
                    .min_w(px(160.0))
                    .child(Input::new(&live.url).small().prefix(Icon::new(Ic::Link).size(px(13.0)).text_color(text_faint()))),
            )
            .child(
                Button::new("live-fetch")
                    .small()
                    .primary()
                    .icon(Ic::RefreshCw)
                    .label(if against_plan { "最新の回を取得" } else { "読み込む" })
                    .loading(live.busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.fetch_live(against_plan, cx))),
            )
            .when_some(live.msg.clone(), |d, m| {
                let tip = m.clone();
                d.child(
                    div()
                        .id("live-msg")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(warn())
                        .child(m)
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                )
            })
    }

    pub(super) fn render_live(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let page = div().flex_1().min_w_0().h_full().flex().flex_col();
        if self.shown_log().is_none() {
            return page
                .child(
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
                        .child(Icon::new(Ic::Timer).size(px(16.0)).flex_none().text_color(accent()))
                        .child(div().flex_1().min_w_0().child(if self.live().against_plan {
                            "練習のログを、この軽減表の予定と比べます"
                        } else {
                            "どのパーティのログでも、入っていた軽減が分かります"
                        })),
                )
                .into_any_element();
        }
        page.child(self.render_live_summary(cx))
            .child(div().flex_1().min_h_0().flex().child(self.table().render(window, cx)))
            .into_any_element()
    }

    /// どの回か（選び直せる）・足りない攻撃の数・印の見方
    fn render_live_summary(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let live = self.live();
        let view = &live.view;
        let missing: Vec<&Member> = view.unmatched_members.iter().filter_map(|id| self.plan.member(id)).collect();
        let missing = (!missing.is_empty()).then(|| {
            let list = |f: &dyn Fn(&Member) -> String| missing.iter().map(|m| f(m)).collect::<Vec<_>>().join("、");
            (format!("ログにいない: {}", list(&|m| m.name.clone())), list(&|m| format!("{}（{}）", m.name, m.job_label())))
        });
        let mark = |color: Hsla, dashed: bool, text: &'static str| {
            let swatch = div().size(px(12.0)).rounded_sm().border_2().border_color(color).when(dashed, |d| d.border_dashed());
            div().flex().items_center().gap_1().child(swatch).child(text)
        };
        let calm = !view.plan.events.iter().any(|e| e.raidwide || e.tankbuster);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_3()
            .pt_2()
            .child(self.render_fight_menu(cx))
            .child(div().flex().flex_none().gap_1().children(self.attack_alerts(cx)))
            // 狭いときは、ここを切って右の印の見方を残す（全文はツールチップ）
            .child(div().flex_1().min_w_0().when_some(missing, |d, (n, tip)| {
                d.child(
                    div()
                        .id("live-missing")
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(warn())
                        .child(Icon::new(Ic::TriangleAlert).size(px(12.0)).flex_none())
                        .child(div().min_w_0().truncate().child(n))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                )
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .text_xs()
                    .text_color(text_dim())
                    .when(calm, |d| d.child("この回には、全体攻撃・T強がありませんでした"))
                    .when(!view.slips.is_empty(), |d| {
                        d.child(mark(danger(), true, "使わなかった")).child(mark(warn(), false, "ずれて効かなかった"))
                    })
                    // 比べていないのに、予定どおりだったと取り違えないように
                    .when(live.against_plan && !view.compared, |d| {
                        d.child(
                            div()
                                .id("live-other-boss")
                                .test_support()
                                .text_color(warn())
                                .child("予定とは比べていません")
                                .tooltip(|window, cx| Tooltip::new("ボスか人が違うログか、比べられる攻撃がありません").build(window, cx)),
                        )
                    }),
            )
    }

    /// 出している回。押すとレポートの戦闘の一覧、左右で1つ前・次の回
    fn render_fight_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let live = self.live();
        let against_plan = live.against_plan;
        let at = live.shown_index();
        let fights = live.fights.clone();
        let shown = live.shown;
        // 予定と比べているなら、ボスの名前は軽減表と同じ
        let compared = live.view.compared;
        let label = at.map(|i| if compared { fights[i].short_label() } else { fights[i].label() }).unwrap_or_default();
        let step = |id: &'static str, icon: Ic, tip: &'static str, to: Option<usize>, cx: &mut Context<Self>| {
            let to = to.and_then(|i| fights.get(i)).map(|f| f.id);
            icon_btn(id, icon, tip).disabled(to.is_none() || live.busy).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(id) = to {
                    this.pick_live(against_plan, id, cx);
                }
            }))
        };
        let older = step("live-older", Ic::ChevronLeft, "1つ前の回", at.map(|i| i + 1), cx);
        let newer = step("live-newer", Ic::ChevronRight, "次の回", at.and_then(|i| i.checked_sub(1)), cx);
        let view = cx.entity();
        let menu = Popover::new("live-fights")
            .anchor(Anchor::TopLeft)
            .trigger(
                Button::new("live-fights-btn").small().ghost().tooltip("ほかの回を見る").child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(label))
                        .child(Icon::new(Ic::ChevronDown).size(px(13.0)).text_color(text_dim())),
                ),
            )
            .content(move |_, _, cx| {
                let menu = Menu { view: view.clone(), popover: cx.entity() };
                let mixed = fights.iter().any(|f| f.boss != fights[0].boss);
                let mut list =
                    div().id("live-fight-list").flex().flex_col().gap_0p5().min_w(px(230.0)).max_h(px(420.0)).overflow_y_scroll();
                let cell = |w: f32| div().w(px(w)).flex().justify_end().text_xs();
                let mut boss = "";
                for f in &fights {
                    // ボスが何種類もあるレポートだけ、見出しを付ける
                    if mixed && f.boss != boss {
                        list = list.child(div().pt_1().text_xs().font_weight(FontWeight::BOLD).text_color(accent()).child(f.boss.clone()));
                    }
                    boss = &f.boss;
                    let id = f.id;
                    let (icon, color) = if f.kill { (Ic::CircleCheck, good()) } else { (Ic::Skull, text_faint()) };
                    list = list.child(
                        div()
                            .id(ElementId::Name(format!("live-fight-{id}").into()))
                            .test_support()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1p5()
                            .px_1p5()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(surface_hover()))
                            .when(Some(id) == shown, |d| d.bg(surface()).font_weight(FontWeight::SEMIBOLD))
                            .child(Icon::new(icon).size(px(13.0)).text_color(color))
                            .child(cell(56.0).child(format!("{}回目", f.number)))
                            .child(cell(48.0).child(format_time(f.secs.floor())))
                            .child(cell(76.0).child(f.result()))
                            .on_click(menu.act(move |this, _, cx| this.pick_live(against_plan, id, cx))),
                    );
                }
                list
            });
        div().id("live-summary").test_support().flex().flex_none().items_center().child(older).child(menu).child(newer)
    }
}
