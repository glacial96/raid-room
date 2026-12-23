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
                    Ok(pulls) => this.set_review(pulls, true, cx),
                    Err(e) => this.import_msg = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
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
        self.review_log = Some(ReviewLog { pulls, result });
        self.refresh_review();
        cx.notify();
    }

    /// 照合の結果を、今のプランで計算し直す
    pub(super) fn refresh_review(&mut self) {
        let Some(log) = &mut self.review_log else { return };
        log.result = match &log.result {
            ReviewResult::Night(_) => ReviewResult::Night(raid_room_core::summarize_practice(&self.plan, &log.pulls)),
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
        tip: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(ElementId::Name(id.into()))
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .child(Icon::new(icon).size(px(14.0)).text_color(color))
            .child(div().w(px(50.0)).flex_none().text_right().text_xs().child(format_time(t)))
            .child(
                div()
                    .w(px(56.0))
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
            .child(div().flex_1().min_w_0().text_xs().child(skill.name.clone()))
            .child(div().flex_none().text_xs().text_color(color).child(label))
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
            list = list.child(self.review_row(format!("rev-{i}"), icon, color, t, member, skill, label, tip.to_string(), cx));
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
                habit_detail(h),
                cx,
            ));
        }
        head.child(list).into_any_element()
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
