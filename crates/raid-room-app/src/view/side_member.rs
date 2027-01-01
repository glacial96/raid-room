//! 右パネル: スキルを置く一覧、メンバーの編集、メンバーの使用順

use super::jobs::{icon_cell, job_rows};
use super::side::{skill_stats, stat};
use super::side_event::hp_num;
use super::*;

impl PlannerView {
    pub(super) fn render_picker(&self, member_id: &str, time: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let member = self.plan.member(member_id).cloned().expect("member");
        let color = member_color(&member);
        let mut ready = Vec::new();
        let mut waiting = Vec::new();
        // 表に出さないものは、置いても見えないので並べない
        for skill in self.book.for_member(&member).into_iter().filter(|s| super::board::shows(&self.ui, s)) {
            let avail = availability(&self.plan, &self.book, member_id, &skill.id, time, None);
            let ok = matches!(avail, Availability::Ready { .. });
            let row = self.picker_row(skill, avail, time, member_id, color, cx);
            if ok { ready.push(row) } else { waiting.push(row) }
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mb_1()
                    .child(self.seat_icon(&member, 24.0))
                    .child(div().text_base().font_weight(FontWeight::BOLD).text_color(color).child(member.name.clone()))
                    .child(div().flex_1())
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(format_time(time))),
            )
            .when(ready.is_empty() && waiting.is_empty(), |d| {
                d.child(div().text_xs().text_color(text_dim()).child(
                    "この列にはまだスキルを置けません。見出しを押して、ジョブかロール（タンク・近接・キャスターなど）を決めてください",
                ))
            })
            .children(ready)
            .when(!waiting.is_empty(), |d| d.child(div().h(px(1.0)).my_1().bg(line())))
            .children(waiting)
            .when(!member.has_job() && member.slot_role.and_then(raid_room_core::SlotRole::role).is_some(), |d| {
                d.child(div().mt_1().text_xs().text_color(text_faint()).child("ジョブを決めると、ジョブのスキルも置けます"))
            })
    }

    /// スキル一覧の1行。1行目に名前と状態、2行目に対象・効果・時間をアイコンと数字で
    pub(super) fn picker_row(
        &self,
        skill: &Skill,
        avail: Availability,
        time: f32,
        member_id: &str,
        color: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ok = matches!(avail, Availability::Ready { .. });
        let (state, tip): (Option<AnyElement>, Option<String>) = match avail {
            Availability::Ready { charges_left } if skill.charges > 1 => {
                // 今使える回数（使ったあとの残り + この1回）を「1/2」で
                let now = (charges_left + 1).min(skill.charges);
                (
                    Some(stat(Ic::RefreshCw, format!("{now}/{}", skill.charges), good()).into_any_element()),
                    Some(format!("チャージ: 今 {now} / {} 回使えます", skill.charges)),
                )
            }
            Availability::Ready { .. } => (None, None),
            Availability::Recasting { ready_at } => (
                Some(stat(Ic::Hourglass, format!("{:.0}", ready_at - time), text_dim()).into_any_element()),
                Some(format!("リキャスト中: あと {:.0} 秒（{} から使えます）", ready_at - time, format_time(ready_at))),
            ),
            Availability::BreaksLater { later_use } => (
                Some(stat(Ic::TriangleAlert, "競合", danger()).into_any_element()),
                Some(format!("{} の使用が間に合わなくなります", format_time(later_use))),
            ),
        };
        let sid = skill.id.clone();
        let mid = member_id.to_string();
        let row_id = format!("pick-{}", skill.id);
        div()
            .id(ElementId::Name(row_id.clone().into()))
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .when(!ok, |d| d.opacity(0.5))
            .child(div().flex_none().w(px(3.0)).h(px(30.0)).rounded_sm().bg(color))
            .child(self.icon(skill, 30.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(skill.name.clone()))
                            .when_some(state, |d, el| {
                                let tip: SharedString = tip.clone().unwrap_or_default().into();
                                d.child(
                                    div()
                                        .id(ElementId::Name(format!("{row_id}-state").into()))
                                        .flex_none()
                                        .child(el)
                                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                                )
                            }),
                    )
                    .child(skill_stats(skill, false)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = this.plan.add_placement(&mid, &sid, time);
                this.selection = Selection::Placement(id);
                this.changed(cx);
            }))
            .into_any_element()
    }

    /// 列の編集: ジョブ（ロールごとの格子）、並び順
    pub(super) fn render_member_edit(&self, id: &str, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let m = self.plan.member(id)?;
        let idx = self.plan.members.iter().position(|x| x.id == id)?;
        let last = self.plan.members.len() - 1;
        let mv = |key: &'static str, icon: Ic, tip: &'static str, delta: i32, disabled: bool, cx: &mut Context<Self>| {
            let mid = id.to_string();
            icon_btn(key, icon, tip).disabled(disabled).on_click(cx.listener(move |this, _, _, cx| {
                this.plan.move_member(&mid, delta);
                this.changed(cx);
            }))
        };
        let mut grid = div().flex().flex_col().gap_1();
        for row in job_rows() {
            grid = grid.child(div().flex().flex_wrap().gap_1().children(row.into_iter().map(|job| {
                let on = m.job == job;
                let mid = id.to_string();
                icon_cell(format!("job-{job}"), self.job_icon(job, 28.0), job_name(job).unwrap_or(job), on)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            this.set_member_job(&mid, job, cx);
                        }
                    }))
                    .test_support()
            })));
        }
        // ジョブが決まっていない列（野良が来るまでロールだけ決めておく、など）
        let mut undecided = div().flex().flex_wrap().gap_1();
        for role in raid_room_core::SlotRole::ALL.into_iter().map(Some).chain([None]) {
            let on = !m.has_job() && m.slot_role == role;
            let mid = id.to_string();
            let (key, tip) = role.map_or(("empty", "決めない"), |r| (r.label(), r.label()));
            let icon = role.map_or_else(
                || Icon::new(Ic::CircleDashed).size(px(22.0)).text_color(text_dim()).into_any_element(),
                |r| self.role_icon(r, 28.0),
            );
            undecided = undecided.child(
                icon_cell(format!("slot-{key}"), icon, tip, on)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            this.set_member_slot_role(&mid, role, cx);
                        }
                    }))
                    .test_support(),
            );
        }
        grid = grid.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pt_1()
                .child(div().text_xs().text_color(text_faint()).child("ジョブ未定（ロールで決まっている軽減だけ置けます）"))
                .child(undecided),
        );
        let only_one = self.plan.members.len() <= 1;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.seat_icon(m, 28.0))
                        .child(div().text_base().font_weight(FontWeight::BOLD).text_color(member_color(m)).child(m.name.clone())),
                )
                .when_some(raid_room_core::member_max_hp(&self.plan, m).filter(|_| self.ui.show_hp), |d, hp| {
                    let tip = if m.max_hp.is_some() {
                        "最大 HP（FF Logs のログから取った値）。倒れる見込みの判定に使います"
                    } else {
                        "最大 HP（この列のログがないので、同じロールの人のログの値）。倒れる見込みの判定に使います"
                    };
                    d.child(
                        div()
                            .id("mem-hp")
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(text_dim())
                            .child(Icon::new(Ic::Heart).size(px(13.0)))
                            .child(hp_num(hp as i64))
                            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx)),
                    )
                })
                .child(grid)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(text_dim())
                        .child("並び順")
                        .child(mv("mem-left", Ic::ChevronLeft, "左へ移動", -1, idx == 0, cx))
                        .child(mv("mem-right", Ic::ChevronRight, "右へ移動", 1, idx == last, cx))
                        .child(div().flex_1())
                        .child({
                            let mid = id.to_string();
                            icon_btn("mem-add", Ic::Plus, "この右に列を追加する")
                                .on_click(cx.listener(move |this, _, _, cx| this.add_member_after(&mid, cx)))
                        })
                        .child({
                            let mid = id.to_string();
                            icon_btn(
                                "mem-remove",
                                Ic::Trash,
                                if only_one {
                                    "最後の列は消せません"
                                } else {
                                    "この列を消す（割り当ても消えます。元に戻すで戻せます）"
                                },
                            )
                            .disabled(only_one)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_member(&mid, cx)))
                        }),
                )
                .child(div().h(px(1.0)).bg(line()))
                .child(self.render_duties(id, false, cx)),
        )
    }

    /// メンバーの使用順（当日に自分の担当を見る用）。押すとそこまでスクロールする。
    /// `keep` なら一覧を残したまま、そうでなければスキルを選ぶ
    pub(super) fn render_duties(&self, member_id: &str, keep: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let mut uses: Vec<_> = self.plan.placements.iter().filter(|p| p.member_id == member_id).collect();
        uses.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut list = div().flex().flex_col().gap_0p5();
        for p in uses {
            let Some(skill) = self.book.get(&p.skill_id) else { continue };
            let attack = raid_room_core::attack_for(&self.plan, &self.book, p).map(|e| e.name.clone()).unwrap_or_default();
            let (pid, t) = (p.id.clone(), p.time);
            let conflict = self.board.conflicts.contains_key(&p.id);
            list = list.child(
                div()
                    .id(ElementId::Name(format!("duty-{}", p.id).into()))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(surface_hover()))
                    .child(
                        div()
                            .w(px(58.0))
                            .flex_none()
                            .whitespace_nowrap()
                            .text_right()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format_time(t)),
                    )
                    .child(self.icon(skill, 22.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().child(skill.name.clone()))
                            .when(!attack.is_empty(), |d| d.child(div().text_xs().text_color(text_dim()).child(attack))),
                    )
                    .when(conflict, |d| d.child(Icon::new(Ic::TriangleAlert).size(px(13.0)).text_color(danger())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !keep {
                            this.selection = Selection::Placement(pid.clone());
                        }
                        this.board.scroll_to_time(t);
                        cx.notify();
                    })),
            );
        }
        list
    }
}
