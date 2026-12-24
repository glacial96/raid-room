//! 練習のログとの照合（1つの戦闘・1晩ぶん）と、その結果の表示。docs/specs/practice-review.md

use raid_room_fflogs::Fetched;

use super::import::{Ask, PickFor};
use super::*;

/// 照合の結果の1行
struct ReviewRow<'a> {
    id: String,
    icon: Ic,
    color: Hsla,
    time: f32,
    member: &'a raid_room_core::Member,
    skill: &'a Skill,
    /// 予定の軽減（予定にない使用なら None）
    placement: Option<String>,
    label: String,
    tip: String,
    /// 前の練習日の回数
    before: Option<&'a raid_room_core::PlacementCount>,
    /// 予定のほうを動かす案
    retime: Option<&'a raid_room_core::Retime>,
}

impl PlannerView {
    /// URL の戦闘と同じボスの、レポートの中の全部の戦闘と照合する（1晩の練習の振り返り）
    pub(super) fn start_night_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((url, auth)) = self.begin_log(window, cx) else { return };
        let book = self.skills.clone();
        let opts = raid_room_fflogs::Options { anonymize: self.ui.import_anonymize, include_casts: true };
        let plan_id = self.plan_id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { raid_room_fflogs::pulls_with(&auth.client().await?, &url, &book, &opts).await })
                .await;
            this.update_in(cx, |this, _, cx| {
                this.importing = false;
                this.review_log = None;
                match result {
                    // 読んでいる間に別のプランを開いたら、そのプランの結果にはしない
                    Ok(Fetched::Done(night)) if this.plan_id == plan_id => this.set_night_review(night, cx),
                    Ok(Fetched::Choose(choices)) => this.import_ask = Some(Ask::Fight { choices, then: PickFor::Night }),
                    Ok(Fetched::Done(_)) => {}
                    Err(e) => this.import_msg = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 1晩ぶんの照合の結果を出して、次の練習日と比べるために控えを残す
    pub(super) fn set_night_review(&mut self, night: raid_room_fflogs::Night, cx: &mut Context<Self>) {
        let label = format!("{}　{}回の戦闘", night.boss, night.pulls.len());
        self.set_review(label, night.pulls, true, cx);
        let mut days = self.storage.load_practice(&self.plan_id);
        let Some(log) = &mut self.review_log else { return };
        log.before = raid_room_core::previous_practice(&days, night.start_ms).cloned();
        let ReviewResult::Night(summary) = &log.result else { return };
        // 別のボスのレポートを照合したときは残さない（次の日に、関係のない回数と比べてしまう）
        let same_boss = log.pulls.iter().flat_map(|p| &p.plan.events).any(|e| self.plan.events.iter().any(|x| x.name == e.name));
        if same_boss && log.same_boss && !summary.counts.is_empty() {
            let day = raid_room_core::PracticeDay {
                report: night.report,
                start_ms: night.start_ms,
                pulls: summary.pulls,
                counts: summary.counts.clone(),
            };
            raid_room_core::record_practice(&mut days, day);
            self.storage.save_practice(&self.plan_id, &days);
        }
    }

    /// 照合するログ（`label` は画面に出す名前）を入れて、結果を出す（プランは変えない）。`night`: 1晩ぶんをまとめる
    pub(super) fn set_review(&mut self, label: String, pulls: Vec<raid_room_core::Pull>, night: bool, cx: &mut Context<Self>) {
        // ログとプランでパッチが違うと、スキルの ID が違って照合できないものがある
        let log_patch = pulls.first().and_then(|p| self.skills.for_plan(&p.plan)).map(|b| b.game_version.clone());
        let plan_patch = self.plan_patch();
        if let Some(lp) = log_patch.filter(|lp| *lp != plan_patch) {
            self.status = format!("ログはパッチ {lp}、プランはパッチ {plan_patch} です。パッチで変わったスキルは照合できません").into();
        }
        let result = if night { ReviewResult::Night(Default::default()) } else { ReviewResult::One(Default::default()) };
        self.review_log =
            Some(ReviewLog { label, pulls, result, before: None, retimes: Vec::new(), same_boss: true, anyway: false, pointed: None });
        self.refresh_review();
        cx.notify();
    }

    /// 照合の結果を、今のプランで計算し直す
    pub(super) fn refresh_review(&mut self) {
        let Some(log) = &mut self.review_log else { return };
        // 行の印は並びの番号なので、作り直したら外す（軽減表の枠は残す）
        if let Some((row, _)) = &mut log.pointed {
            row.clear();
        }
        // どれか1回でも合えば同じボス。どの回でも分からなければ（全体攻撃の前に終わったなど）、疑わない
        let same: Vec<bool> = log.pulls.iter().filter_map(|p| raid_room_core::same_boss(&self.plan, &p.plan)).collect();
        log.same_boss = same.is_empty() || same.contains(&true);
        log.result = match &log.result {
            ReviewResult::Night(_) => {
                let summary = raid_room_core::summarize_practice(&self.plan, &log.pulls);
                log.retimes = raid_room_core::suggest_times(&self.plan, &self.book, &summary.habits);
                ReviewResult::Night(summary)
            }
            ReviewResult::One(_) => {
                ReviewResult::One(log.pulls.first().map(|p| raid_room_core::compare_pull(&self.plan, p)).unwrap_or_default())
            }
        };
    }

    /// 照合できなかったメンバー（ログに同じジョブの人がいない）は、黙って飛ばさずに先に出す。だれも照合できなければ、その知らせを Err で返す
    pub(super) fn review_head(&self, unmatched: &[String]) -> Result<Div, AnyElement> {
        let head = div().flex().flex_col().gap_1();
        if unmatched.len() == self.plan.members.len() {
            return Err(head
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_sm()
                        .text_color(warn())
                        .child(Icon::new(Ic::TriangleAlert).size(px(15.0)))
                        .child("照合できませんでした（同じジョブのメンバーがログにいません）"),
                )
                .into_any_element());
        }
        if unmatched.is_empty() {
            return Ok(head);
        }
        let names: Vec<String> =
            unmatched.iter().filter_map(|id| self.plan.member(id)).map(|m| format!("{}（{}）", m.name, m.job_label())).collect();
        Ok(head.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(warn())
                .child(Icon::new(Ic::TriangleAlert).size(px(12.0)))
                .child(div().flex_1().min_w_0().child(format!("ログにいない: {}", names.join("、")))),
        ))
    }

    /// 照合の結果。どのログとの結果かを先に出す
    pub(super) fn render_review_log(&self, log: &ReviewLog, cx: &mut Context<Self>) -> AnyElement {
        let head = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().id("review-label").test_support().text_xs().font_weight(FontWeight::SEMIBOLD).child(log.label.clone()));
        if !log.same_boss && !log.anyway {
            // 違うボスのログと比べると、全部が「未使用」になってしまう
            return head
                .child(
                    div()
                        .id("review-other-boss")
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_color(warn())
                        .child(Icon::new(Ic::TriangleAlert).size(px(15.0)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child("このログの攻撃は、開いているプランの攻撃と合いません。違うボスのログかもしれません"),
                        ),
                )
                .child(div().flex().child(Button::new("review-anyway").xsmall().ghost().label("このまま照合の結果を見る").on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(log) = &mut this.review_log {
                            log.anyway = true;
                        }
                        cx.notify();
                    }),
                )))
                .into_any_element();
        }
        head.child(match &log.result {
            ReviewResult::One(r) => self.render_review(r, cx),
            ReviewResult::Night(s) => self.render_night(s, cx),
        })
        .into_any_element()
    }

    /// 一覧の行を押したとき: その人の列とその時刻まで動き、軽減表のその軽減に枠を付ける。
    /// 一覧を残したまま見られるよう、選択は変えない
    fn point_at(&mut self, row: String, member: &str, placement: Option<String>, t: f32, cx: &mut Context<Self>) {
        self.scroll_to_time(t);
        if self.meta.hidden_members.iter().any(|m| m == member) {
            let name = self.plan.member(member).map(|m| m.name.clone()).unwrap_or_default();
            self.status = format!("{name} の列は隠しています（右上の「表示」で出せます）").into();
        } else {
            self.scroll_to_member(member);
        }
        if let Some(log) = &mut self.review_log {
            log.pointed = Some((row, placement));
        }
        cx.notify();
    }

    /// 照合の結果の1行（印・時刻・だれが・何を・どうずれたか）
    fn review_row(&self, row: ReviewRow, cx: &mut Context<Self>) -> impl IntoElement {
        let ReviewRow { id, icon, color, time: t, member, skill, placement, label, tip, before, retime } = row;
        let pointed = self.review_log.as_ref().and_then(|l| l.pointed.as_ref()).is_some_and(|(row, _)| *row == id);
        let (row_id, member_id) = (id.clone(), member.id.clone());
        div()
            .id(ElementId::Name(id.into()))
            .test_support()
            .flex()
            .items_center()
            .gap_1p5()
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .when(pointed, |d| d.bg(surface_hover()))
            .child(Icon::new(icon).size(px(14.0)).text_color(color))
            .child(div().w(px(50.0)).flex_none().text_right().text_xs().child(format_time(t)))
            .child(
                div()
                    .w(px(48.0))
                    .flex_none()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(member_color(member))
                    .child(member.name.clone()),
            )
            .child(self.icon(skill, 20.0))
            .child(div().flex_1().min_w_0().text_xs().child(skill.name.clone()).when_some(before, |d, b| {
                d.child(div().whitespace_nowrap().text_color(text_faint()).child(format!("前回 {}/{}", b.off, b.reached)))
            }))
            .child(div().flex_none().flex().flex_col().items_end().child(div().text_xs().text_color(color).child(label)).when_some(
                retime.cloned(),
                |d, r| {
                    let tip = format!(
                        "予定を {} に動かします（{}回が予定どおりになり、受ける攻撃は変わりません）",
                        format_time(r.time),
                        r.on_time
                    );
                    d.child(
                        Button::new(SharedString::from(format!("retime-{}", r.placement_id)))
                            .xsmall()
                            .ghost()
                            .icon(Ic::Timer)
                            .label(format_time(r.time))
                            .tooltip(tip)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(p) = this.plan.placement_mut(&r.placement_id) {
                                    p.time = r.time;
                                }
                                this.changed(cx);
                            })),
                    )
                },
            ))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.point_at(row_id.clone(), &member_id, placement.clone(), t, cx)))
    }

    /// ずれがなかったとき
    pub(super) fn review_all_good(text: String) -> impl IntoElement {
        div().flex().items_center().gap_1p5().text_sm().text_color(good()).child(Icon::new(Ic::CircleCheck).size(px(16.0))).child(text)
    }

    /// 1つの戦闘との照合の結果
    pub(super) fn render_review(&self, review: &raid_room_core::Review, cx: &mut Context<Self>) -> AnyElement {
        use raid_room_core::DeviationKind;
        let mut head = match self.review_head(&review.unmatched_members) {
            Ok(h) => h,
            Err(e) => return e,
        };
        if let Some(u) = review.until {
            head = head.child(div().text_xs().text_color(text_faint()).child(format!("ログの終わり {} まで照合", format_time(u))));
        }
        if review.deviations.is_empty() {
            return head
                .child(Self::review_all_good(format!("すべて予定どおり（{}秒以内）", raid_room_core::ON_TIME_SEC)))
                .into_any_element();
        }
        let mut list = div().flex().flex_col().gap_0p5();
        for (i, d) in review.deviations.iter().enumerate() {
            let (Some(skill), Some(member)) = (self.book.get(&d.skill_id), self.plan.member(&d.member_id)) else { continue };
            let (icon, color, label, tip) = match d.kind {
                DeviationKind::Missing => (Ic::CircleX, danger(), "未使用".to_string(), "予定していたが、使われなかった"),
                DeviationKind::Early(s) => (Ic::Clock, warn(), format!("{s:.1}秒早い"), "予定より早く使った"),
                DeviationKind::Late(s) => (Ic::Clock, warn(), format!("{s:.1}秒遅い"), "予定より遅く使った"),
                DeviationKind::Extra => (Ic::Plus, text_dim(), "予定外".to_string(), "予定にない使用"),
                DeviationKind::Down => (Ic::Skull, text_dim(), "倒れていた".to_string(), "倒れていて使えなかった"),
            };
            let t = d.planned.or(d.actual).unwrap_or(0.0);
            list = list.child(self.review_row(
                ReviewRow {
                    id: format!("rev-{i}"),
                    icon,
                    color,
                    time: t,
                    member,
                    skill,
                    placement: d.placement_id.clone(),
                    label,
                    tip: tip.to_string(),
                    before: None,
                    retime: None,
                },
                cx,
            ));
        }
        head.child(list).into_any_element()
    }

    /// 1晩の練習をまとめた照合の結果。何度もずれた軽減を、ずれた回数の多い順に
    pub(super) fn render_night(&self, summary: &raid_room_core::PracticeSummary, cx: &mut Context<Self>) -> AnyElement {
        let head = match self.review_head(&summary.unmatched_members) {
            Ok(h) => h,
            Err(e) => return e,
        };
        let deepest = summary.deepest.map(|t| format!("（最長 {}）", format_time(t))).unwrap_or_default();
        let head = head
            .child(div().text_xs().text_color(text_faint()).child(format!("2回以上ずれた軽減。ずれた回数 / そこまで進んだ回数{deepest}")));
        let before = self.review_log.as_ref().and_then(|l| l.before.as_ref());
        let head = match before {
            Some(b) => head.child(self.render_since(b, summary, cx)),
            None => head,
        };
        if summary.habits.is_empty() {
            return head.child(Self::review_all_good("2回以上ずれた軽減はありません".into())).into_any_element();
        }
        let mut list = div().flex().flex_col().gap_0p5();
        for (i, h) in summary.habits.iter().enumerate() {
            let (Some(skill), Some(member)) = (self.book.get(&h.skill_id), self.plan.member(&h.member_id)) else { continue };
            // 半分以上でずれたものは赤、それ以外は黄色
            let color = if h.off() * 2 >= h.reached { danger() } else { warn() };
            let icon = if h.missing * 2 >= h.off() { Ic::CircleX } else { Ic::Clock };
            list = list.child(self.review_row(
                ReviewRow {
                    id: format!("habit-{i}"),
                    icon,
                    color,
                    time: h.time,
                    member,
                    skill,
                    placement: Some(h.placement_id.clone()),
                    label: format!("{} / {}", h.off(), h.reached),
                    tip: habit_detail(h),
                    before: before.and_then(|b| b.count(&h.placement_id)),
                    retime: self.review_log.as_ref().and_then(|l| l.retimes.iter().find(|r| r.placement_id == h.placement_id)),
                },
                cx,
            ));
        }
        head.child(list).into_any_element()
    }

    /// 前の練習日によくずれていて、今回は直った軽減。なければ、どの日と比べているかだけ出す
    fn render_since(&self, before: &raid_room_core::PracticeDay, now: &raid_room_core::PracticeSummary, cx: &mut Context<Self>) -> Div {
        let fixed = raid_room_core::fixed_since(&self.plan, before, now);
        let date = platform::month_day(before.start_ms);
        let mut out = div().flex().flex_col().gap_0p5();
        if fixed.is_empty() {
            return out.child(div().text_xs().text_color(text_faint()).child(format!("前回は {date} の練習（{}回）", before.pulls)));
        }
        // 直すところが先に見えるよう、直ったものはたたんでおく
        out = out.child(
            div().flex().child(
                Button::new("toggle-fixed")
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(if self.show_fixed { Ic::ChevronDown } else { Ic::ChevronRight }).text_color(good()))
                    .label(format!("前回（{date}、{}回）から直った軽減 {}件", before.pulls, fixed.len()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_fixed = !this.show_fixed;
                        cx.notify();
                    })),
            ),
        );
        if !self.show_fixed {
            return out;
        }
        for (i, c) in fixed.iter().enumerate() {
            let Some(p) = self.plan.placements.iter().find(|p| p.id == c.placement_id) else { continue };
            let (Some(skill), Some(member), Some(b)) =
                (self.book.get(&p.skill_id), self.plan.member(&p.member_id), before.count(&c.placement_id))
            else {
                continue;
            };
            let label = format!("{} / {}", c.off, c.reached);
            let tip = format!("前回は {}回中 {}回、今回は {}回中 {}回ずれた", b.reached, b.off, c.reached, c.off);
            out = out.child(self.review_row(
                ReviewRow {
                    id: format!("fixed-{i}"),
                    icon: Ic::CircleCheck,
                    color: good(),
                    time: p.time,
                    member,
                    skill,
                    placement: Some(p.id.clone()),
                    label,
                    tip,
                    before: Some(b),
                    retime: None,
                },
                cx,
            ));
        }
        out
    }
}

/// ずれ方の内訳（「未使用 3回・遅い 2回（およそ 4.1秒）・倒れていた 1回」）
fn habit_detail(h: &raid_room_core::Habit) -> String {
    let around = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let mut parts = Vec::new();
    if h.missing > 0 {
        parts.push(format!("未使用 {}回", h.missing));
    }
    if !h.early.is_empty() {
        parts.push(format!("早い {}回（平均 {:.1}秒）", h.early.len(), around(&h.early)));
    }
    if !h.late.is_empty() {
        parts.push(format!("遅い {}回（平均 {:.1}秒）", h.late.len(), around(&h.late)));
    }
    if h.down > 0 {
        parts.push(format!("ほかに、倒れていた {}回", h.down));
    }
    parts.join("・")
}
