//! 練習のログとの照合（1つの戦闘・1晩ぶん）と、その結果の表示。docs/specs/practice-review.md

use super::*;

impl PlannerView {
    /// URL の戦闘と同じボスの、レポートの中の全部の戦闘と照合する（1晩の練習の振り返り）
    pub(super) fn start_night_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().trim().to_string();
        let Some(auth) = self.fflogs_auth() else {
            self.ff_setup_open = true;
            cx.notify();
            return;
        };
        let book = self.skills.clone();
        let opts = raid_room_fflogs::Options { anonymize: self.import_anonymize, include_casts: false };
        let plan_id = self.plan_id.clone();
        self.importing = true;
        self.import_msg = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { raid_room_fflogs::pulls_with(&auth.client().await?, &url, &book, &opts).await })
                .await;
            this.update_in(cx, |this, _, cx| {
                this.importing = false;
                match result {
                    // 読んでいる間に別のプランを開いたら、そのプランの結果にはしない
                    Ok(night) if this.plan_id == plan_id => this.set_night_review(night, cx),
                    Ok(_) => {}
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
        self.set_review(night.pulls, true, cx);
        let mut days = self.storage.load_practice(&self.plan_id);
        let Some(log) = &mut self.review_log else { return };
        log.before = raid_room_core::previous_practice(&days, night.start_ms).cloned();
        let ReviewResult::Night(summary) = &log.result else { return };
        // 別のボスのレポートを照合したときは残さない（次の日に、関係のない回数と比べてしまう）
        let same_boss = log.pulls.iter().flat_map(|p| &p.plan.events).any(|e| self.plan.events.iter().any(|x| x.name == e.name));
        if same_boss && !summary.counts.is_empty() {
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

    /// 照合するログを入れて、結果を出す（プランは変えない）。`night`: 1晩ぶんをまとめる
    pub(super) fn set_review(&mut self, pulls: Vec<raid_room_core::Pull>, night: bool, cx: &mut Context<Self>) {
        // ログとプランでパッチが違うと、スキルの ID が違って照合できないものがある
        let log_patch = pulls.first().and_then(|p| self.skills.for_plan(&p.plan)).map(|b| b.game_version.clone());
        let plan_patch = self.plan_patch();
        if let Some(lp) = log_patch.filter(|lp| *lp != plan_patch) {
            self.status = format!("ログはパッチ {lp}、プランはパッチ {plan_patch} です。パッチで変わったスキルは照合できません").into();
        }
        let result = if night { ReviewResult::Night(Default::default()) } else { ReviewResult::One(Default::default()) };
        self.review_log = Some(ReviewLog { pulls, result, before: None, retimes: Vec::new() });
        self.refresh_review();
        cx.notify();
    }

    /// 照合の結果を、今のプランで計算し直す
    pub(super) fn refresh_review(&mut self) {
        let Some(log) = &mut self.review_log else { return };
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

    /// 照合の結果の1行（印・時刻・だれが・何を・どうずれたか）。押すとその時刻へスクロールする
    #[allow(clippy::too_many_arguments)]
    pub(super) fn review_row(
        &self,
        id: String,
        icon: Ic,
        color: Hsla,
        t: f32,
        member: &raid_room_core::Member,
        skill: &Skill,
        label: String,
        before: Option<&raid_room_core::PlacementCount>,
        tip: String,
        retime: Option<&raid_room_core::Retime>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
            // 一覧を残したまま見られるよう、選択は変えずにその時刻へスクロールするだけ
            .on_click(cx.listener(move |this, _, _, cx| {
                this.scroll_to_time(t);
                cx.notify();
            }))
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
            list = list.child(self.review_row(format!("rev-{i}"), icon, color, t, member, skill, label, None, tip.to_string(), None, cx));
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
        let head = head.child(
            div()
                .text_xs()
                .text_color(text_faint())
                .child(format!("{}回の戦闘と照合{deepest}。ずれた回数 / そこまで進んだ回数", summary.pulls)),
        );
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
                format!("habit-{i}"),
                icon,
                color,
                h.time,
                member,
                skill,
                format!("{} / {}", h.off(), h.reached),
                before.and_then(|b| b.count(&h.placement_id)),
                habit_detail(h),
                self.review_log.as_ref().and_then(|l| l.retimes.iter().find(|r| r.placement_id == h.placement_id)),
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
                format!("fixed-{i}"),
                Ic::CircleCheck,
                good(),
                p.time,
                member,
                skill,
                label,
                Some(b),
                tip,
                None,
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
