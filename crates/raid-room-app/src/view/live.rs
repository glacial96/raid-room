//! ライブログの「直前の回」: ボタンを押すと最新の戦闘を読み、攻撃ごとにだれの何が効いていたかを出す（docs/specs/live-review.md）。
//!
//! 何も保存しない。URL も結果も、アプリを閉じると消える。

use raid_room_core::{DeviationKind, MarkState, Member, PullCell, PullColumn, PullMark, PullRow, PullTable};
use raid_room_fflogs::{Latest, LatestPull, ReportRef};

use super::*;

const ICON: f32 = 24.0;

/// 直前の回の画面の状態
pub(super) struct LiveLog {
    pub(super) url: Entity<InputState>,
    /// 取っている処理（捨てると止まる）
    task: Option<Task<()>>,
    busy: bool,
    msg: Option<String>,
    /// 表示している回と、それを取ったレポートのコード
    shown: Option<(String, LatestPull)>,
    pub(super) table: PullTable,
    /// 開いている軽減表と比べられる（同じボス）
    pub(super) comparable: bool,
    scroll: ScrollHandle,
    _sub: Subscription,
}

impl LiveLog {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("ライブログの URL（https://ja.fflogs.com/reports/...）"));
        let sub = cx.subscribe_in(&url, window, |this, _, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.fetch_live(cx);
            }
        });
        Self {
            url,
            task: None,
            busy: false,
            msg: None,
            shown: None,
            table: PullTable::default(),
            comparable: false,
            scroll: ScrollHandle::new(),
            _sub: sub,
        }
    }
}

impl PlannerView {
    /// 最新の回を取る。FF Logs の問い合わせには1時間の上限があるので、押したときだけ問い合わせる
    pub(super) fn fetch_live(&mut self, cx: &mut Context<Self>) {
        self.live.task = None;
        self.live.busy = false;
        self.live.msg = None;
        cx.notify();
        let report = match ReportRef::parse(&self.live.url.read(cx).value()) {
            Ok(r) => r,
            Err(_) => {
                self.live.msg = Some("FF Logs のレポートの URL を貼ってください".into());
                return;
            }
        };
        let Some(auth) = self.fflogs_auth() else {
            // 接続の案内は、取り込みのパネルと同じもの
            self.ff_setup_open = true;
            self.selection = Selection::Import;
            return;
        };
        self.live.busy = true;
        let skills = self.skills.clone();
        let opts = raid_room_fflogs::Options { anonymize: self.ui.import_anonymize, include_casts: false };
        let known = self.live_known(&report);
        self.live.task = Some(cx.spawn(async move |this, cx| {
            let report2 = report.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = auth.client().await?;
                    raid_room_fflogs::latest_pull(&client, &report2, known, &skills, &opts).await
                })
                .await;
            this.update(cx, |this, cx| this.live_fetched(&report, result, cx)).ok();
        }));
    }

    /// このレポートの、もう表示している回
    fn live_known(&self, report: &ReportRef) -> Option<u64> {
        self.live.shown.as_ref().filter(|(code, _)| *code == report.code).map(|(_, p)| p.fight.id)
    }

    /// 取った結果を画面に出す
    pub(super) fn live_fetched(
        &mut self,
        report: &ReportRef,
        result: Result<Latest<LatestPull>, raid_room_fflogs::Error>,
        cx: &mut Context<Self>,
    ) {
        self.live.busy = false;
        self.live.msg = match result {
            Ok(Latest::New(p)) => {
                self.show_live(&report.code, p);
                None
            }
            Ok(Latest::Same) => Some("これが最新の回です".into()),
            Ok(Latest::None) => Some("終わった戦闘がまだありません".into()),
            Err(e) => Some(self.fflogs_failed(&e)),
        };
        cx.notify();
    }

    fn show_live(&mut self, code: &str, pull: LatestPull) {
        self.live.shown = Some((code.to_string(), pull));
        self.refresh_live();
        // 倒れたあたり（終わり）から見る
        self.live.scroll.scroll_to_bottom();
    }

    /// 表を作り直す。表はログだけで作り、比べられる軽減表を開いていれば、予定との違いを足す
    pub(super) fn refresh_live(&mut self) {
        let Some((_, p)) = &self.live.shown else { return };
        let log_book = self.skills.for_plan(&p.pull.plan).unwrap_or(&self.book);
        // サンプルは、初めて起動したときに開いている。使う人の予定ではないので比べない
        let comparable = !raid_room_store::is_sample(&self.plan) && raid_room_core::comparable(&self.plan, &p.pull);
        let planned = (comparable && self.ui.live_compare).then_some((&self.plan, &self.book));
        self.live.table = raid_room_core::pull_table(planned, &p.pull, log_book);
        self.live.comparable = comparable;
    }

    /// 表の行の攻撃を、軽減表で開く
    fn open_live_attack(&mut self, event: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.plan.event(event).map(|e| e.time) else { return };
        self.set_mode(Mode::Plan, window, cx);
        self.selection = Selection::Event(event.to_string());
        self.scroll_to_time(t);
        cx.notify();
    }

    // ─── 描画 ───

    /// ログの URL と取得（ツールバーの場所に出す）
    pub(super) fn render_live_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let live = &self.live;
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(Icon::new(Ic::Timer).size(px(16.0)).text_color(accent()))
            .child(div().flex_none().text_base().font_weight(FontWeight::BOLD).child("直前の回"))
            .child(
                div().w(px(420.0)).child(Input::new(&live.url).small().prefix(Icon::new(Ic::Link).size(px(13.0)).text_color(text_faint()))),
            )
            .child(
                Button::new("live-fetch")
                    .small()
                    .primary()
                    .icon(Ic::RefreshCw)
                    .label("最新の回を取得")
                    .loading(live.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.fetch_live(cx))),
            )
            .when_some(live.msg.clone(), |d, m| {
                let tip = m.clone();
                d.child(
                    div()
                        .id("live-msg")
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

    pub(super) fn render_live(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let live = &self.live;
        let page = div().flex_1().min_w_0().h_full().flex().flex_col().pt_2();
        let Some((_, pull)) = &live.shown else {
            return page.child(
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
                    .child(div().flex_1().min_w_0().child(
                        "ライブログの URL を貼り、ワイプしたら「最新の回を取得」を押すと、軽減の使われ方を出します（保存しません）",
                    )),
            );
        };
        let book = self.skills.for_plan(&pull.pull.plan).unwrap_or(&self.book);
        let table = &live.table;
        let mut list = div().flex().flex_col().pb_4();
        let mut phases = pull.pull.plan.phases.iter().filter(|p| p.start > 0.0).peekable();
        for (i, row) in table.rows.iter().enumerate() {
            while let Some(ph) = phases.next_if(|p| p.start <= row.time) {
                list = list.child(div().px_3().pt_2().text_xs().font_weight(FontWeight::BOLD).text_color(accent()).child(ph.name.clone()));
            }
            list = list.child(self.render_live_row(i, row, book, cx));
        }
        page.child(self.render_live_summary(pull, cx))
            .child(self.render_live_header(&pull.pull.plan, &table.columns))
            .when(table.rows.is_empty(), |d| {
                d.child(div().p_3().text_sm().text_color(text_dim()).child("この回には、全体攻撃・T強がありませんでした"))
            })
            .child(div().id("live-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&live.scroll).child(list))
    }

    /// 何回目・どこまで進んだか・印の見方
    fn render_live_summary(&self, p: &LatestPull, cx: &mut Context<Self>) -> impl IntoElement {
        let table = &self.live.table;
        let missing: Vec<&Member> = table.unmatched_members.iter().filter_map(|id| self.plan.member(id)).collect();
        let missing = (!missing.is_empty()).then(|| {
            let list = |f: &dyn Fn(&Member) -> String| missing.iter().map(|m| f(m)).collect::<Vec<_>>().join("、");
            (format!("ログにいない: {}", list(&|m| m.name.clone())), list(&|m| format!("{}（{}）", m.name, m.job_label())))
        });
        let mark = |color: Hsla, text: &'static str| {
            div().flex().items_center().gap_1().child(div().size(px(12.0)).rounded_sm().border_2().border_color(color)).child(text)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_3()
            .pb_2()
            .child(div().id("live-summary").test_support().flex_none().text_sm().font_weight(FontWeight::SEMIBOLD).child(p.fight.label()))
            // 狭いときは、ここを切って右のチェックを残す（全文はツールチップ）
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
                    // 比べるときは印の見方が増えるので、場所を空ける（アイコンのツールチップにも出る）
                    .when(!table.compared, |d| d.child("薄いアイコン: 継続中"))
                    .when(table.compared, |d| d.child(mark(danger(), "使わなかった")).child(mark(warn(), "ずれて効かなかった")))
                    // 比べられる軽減表を開いているときだけ出す（軽減表を使わない人には関係がない）
                    .when(self.live.comparable, |d| {
                        let tip = format!("軽減表「{}」の予定と比べる", self.plan.title);
                        d.child(
                            div()
                                .id("live-compare-wrap")
                                .test_support()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    checkbox::Checkbox::new("live-compare").label("予定と比べる").checked(self.ui.live_compare).on_click(
                                        cx.listener(|this, v: &bool, _, cx| {
                                            this.ui.live_compare = *v;
                                            this.save_ui(cx);
                                        }),
                                    ),
                                )
                                // 掛け持ちで、ほかの固定の軽減表を開いたままなのに気づけるように
                                .child(div().max_w(px(160.0)).truncate().text_color(text_faint()).child(self.plan.title.clone()))
                                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                        )
                    }),
            )
    }

    fn render_live_header(&self, log: &Plan, columns: &[PullColumn]) -> impl IntoElement {
        let mut row = live_row_base()
            .h(px(38.0))
            .border_b_1()
            .border_color(line())
            .child(div().w(px(live_left_w(self.live.table.compared))).flex_none());
        for c in columns {
            // 名前と色はプランのもの（結べなければログのもの）
            let member = c.plan_member.as_ref().and_then(|id| self.plan.member(id)).or_else(|| log.member(&c.log_member));
            row = row.child(div().flex_1().min_w_0().truncate().text_xs().font_weight(FontWeight::SEMIBOLD).when_some(member, |d, m| {
                d.text_color(member_color(m))
                    .child(div().truncate().child(m.name.clone()))
                    .child(div().truncate().font_weight(FontWeight::NORMAL).text_color(text_dim()).child(m.job_label()))
            }));
        }
        row
    }

    fn render_live_row(&self, i: usize, row: &PullRow, book: &SkillBook, cx: &mut Context<Self>) -> impl IntoElement {
        let compared = self.live.table.compared;
        let mut left = div().w(px(live_left_w(compared))).when(!compared, |d| d.pr_2()).flex_none().flex().items_center().gap_1p5().child(
            div().w(px(48.0)).flex_none().whitespace_nowrap().text_right().text_xs().text_color(text_dim()).child(format_time(row.time)),
        );
        left = match &row.attack {
            None => left.child(div().text_xs().text_color(text_faint()).child("どの全体攻撃・T強にも効かなかった使用")),
            Some(a) => {
                let pct = |v: f32| format!("{:.0}%", v * 100.0);
                let tank = a.event.tankbuster && !a.event.raidwide;
                // 画面の数字（%）で見て、予定より低いときだけ予定を添える
                let lower = a.planned.filter(|p| pct(*p) != pct(a.coverage) && *p > a.coverage);
                left.child(dmg_icon(a.event.damage_type, 12.0).text_color(type_color(a.event.damage_type)))
                    .when(tank, |d| d.child(div().flex_none().text_xs().text_color(danger()).child("T強")))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(a.event.name.clone()))
                    .when(a.barrier, |d| d.child(Icon::new(Ic::ShieldPlus).size(px(12.0)).text_color(accent())))
                    .child(
                        div()
                            .flex_none()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(coverage_color(a.coverage))
                            .child(pct(a.coverage)),
                    )
                    .when(compared, |d| {
                        d.child(
                            div()
                                .w(px(66.0))
                                .flex_none()
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(warn())
                                .when_some(lower, |d, p| d.child(format!("予定 {}", pct(p)))),
                        )
                    })
            }
        };
        let target = row.attack.as_ref().and_then(|a| a.plan_event.clone());
        live_row_base()
            .id(ElementId::Name(format!("live-row-{i}").into()))
            .test_support()
            .min_h(px(ICON + 8.0))
            .py_0p5()
            .border_b_1()
            .border_color(grid())
            .child(left)
            .children(row.cells.iter().enumerate().map(|(c, cell)| self.render_live_cell((i, c), cell, book)))
            .when_some(target, |d, id| {
                d.cursor_pointer()
                    .hover(|d| d.bg(surface_hover()))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_live_attack(&id, window, cx)))
            })
    }

    fn render_live_cell(&self, (r, c): (usize, usize), cell: &PullCell, book: &SkillBook) -> impl IntoElement {
        let mut out = div().flex_1().min_w_0().flex().flex_wrap().items_center().gap_0p5();
        for (k, m) in cell.marks.iter().enumerate() {
            let Some(skill) = book.get(&m.skill_id).or_else(|| self.book.get(&m.skill_id)) else { continue };
            let tip = format!("{}\n{}", skill.name, mark_text(m));
            let icon = div().id(ElementId::Name(format!("live-{r}-{c}-{k}").into())).flex_none().rounded_sm();
            let icon = match &m.state {
                MarkState::Used => icon.child(self.icon(skill, ICON)),
                MarkState::Active => icon.opacity(0.35).child(self.icon(skill, ICON)),
                MarkState::Missed(kind) => {
                    icon.border_2().border_color(missed_color(kind)).child(div().opacity(0.45).child(self.icon(skill, ICON - 4.0)))
                }
            };
            out = out.child(icon.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)));
        }
        out.when(cell.down, |d| d.child(Icon::new(Ic::Skull).size(px(14.0)).text_color(text_faint()))).when_some(cell.died, |d, t| {
            d.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_0p5()
                    .text_xs()
                    .text_color(danger())
                    .child(Icon::new(Ic::Skull).size(px(14.0)))
                    .child(format_time(t)),
            )
        })
    }
}

/// 左の列（時刻・攻撃・軽減率）の幅。比べるときは、予定の軽減率の分だけ広い
fn live_left_w(compared: bool) -> f32 {
    if compared { 376.0 } else { 348.0 }
}

fn live_row_base() -> Div {
    div().flex().flex_none().items_center().gap_1().px_3()
}

fn missed_color(kind: &DeviationKind) -> Hsla {
    match kind {
        DeviationKind::Early(_) | DeviationKind::Late(_) => warn(),
        DeviationKind::Down => text_faint(),
        DeviationKind::Missing | DeviationKind::Extra => danger(),
    }
}

/// 印のツールチップ
fn mark_text(m: &PullMark) -> String {
    let at = m.time.map(format_time).unwrap_or_default();
    match &m.state {
        MarkState::Used => format!("{at} に使用"),
        MarkState::Active => format!("{at} に使用（効果が続いている）"),
        MarkState::Missed(DeviationKind::Early(s)) => format!("{at} に使用。予定より {s:.1}秒早く、効いていなかった"),
        MarkState::Missed(DeviationKind::Late(s)) => format!("{at} に使用。予定より {s:.1}秒遅く、効いていなかった"),
        MarkState::Missed(DeviationKind::Down) => "予定していたが、倒れていて使えなかった".into(),
        MarkState::Missed(_) => "予定していたが、使われなかった".into(),
    }
}
