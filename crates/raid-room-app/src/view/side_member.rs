//! 右パネル: スキルを置く一覧、メンバーの編集、メンバーの使用順

use super::side::{skill_stats, stat};
use super::side_event::hp_num;
use super::*;

impl PlannerView {
    pub(super) fn render_picker(&self, member_id: &str, time: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let member = self.plan.member(member_id).cloned().expect("member");
        let color = member_color(&member);
        let mut ready = Vec::new();
        let mut waiting = Vec::new();
        for skill in self.book.for_member(&member) {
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
                    .items_baseline()
                    .gap_2()
                    .mb_1()
                    .child(div().text_base().font_weight(FontWeight::BOLD).text_color(color).child(member.name.clone()))
                    .child(div().text_xs().text_color(text_dim()).child(member.job_label()))
                    .child(div().flex_1())
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(format_time(time))),
            )
            .when(ready.is_empty() && waiting.is_empty(), |d| {
                d.child(div().text_xs().text_color(text_dim()).child(
                    "この枠にはまだスキルを置けません。見出しを押して、ジョブかロール（タンク・近接・キャスターなど）を決めてください",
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

    /// メンバーの編集: 名前、ジョブ（ロールごとの格子）、並び順
    pub(super) fn render_member_edit(&self, id: &str, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        use raid_room_core::job::all_jobs;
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
        let mut grid = div().flex().flex_col().gap_1p5();
        // 今のジョブと同じロールを一番上に（探しやすいように）
        let mut roles = vec![Role::Tank, Role::Healer, Role::Melee, Role::Ranged, Role::Caster];
        if let Some(cur) = m.role() {
            roles.retain(|r| *r != cur);
            roles.insert(0, cur);
        }
        for role in roles {
            let color = role_color(Some(role));
            let mut row = div().flex().flex_wrap().gap_1();
            for job in all_jobs().filter(|j| role_of(j) == Some(role)) {
                let on = m.job == job;
                let mid = id.to_string();
                row = row.child(
                    Button::new(SharedString::from(format!("job-{job}")))
                        .xsmall()
                        .label(job_name(job).unwrap_or(job))
                        .when(on, |b| b.primary())
                        .when(!on, |b| b.ghost())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !on {
                                this.set_member_job(&mid, job, cx);
                            }
                        })),
                );
            }
            grid = grid.child(
                div().flex().items_start().gap_2().child(div().mt(px(7.0)).w(px(3.0)).h(px(12.0)).rounded_sm().bg(color)).child(row),
            );
        }
        // ジョブが決まっていない枠（野良が来るまでロールだけ決めておく、など）
        let mut undecided = div().flex().flex_wrap().gap_1();
        let mut choices: Vec<(String, Option<raid_room_core::SlotRole>)> =
            raid_room_core::SlotRole::ALL.iter().map(|r| (r.label().to_string(), Some(*r))).collect();
        choices.push(("空き".to_string(), None));
        for (label, role) in choices {
            let on = !m.has_job() && m.slot_role == role;
            let mid = id.to_string();
            let key = role.map(|r| r.label()).unwrap_or("empty");
            undecided = undecided.child(
                Button::new(SharedString::from(format!("slot-{key}")))
                    .xsmall()
                    .label(label)
                    .when(on, |b| b.primary())
                    .when(!on, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !on {
                            this.set_member_slot_role(&mid, role, cx);
                        }
                    })),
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
                .child(self.bound_field(&self.member_name, cx))
                .children(self.render_others(id, cx))
                .when_some(raid_room_core::member_max_hp(&self.plan, m).filter(|_| self.ui.show_hp), |d, hp| {
                    let tip = if m.max_hp.is_some() {
                        "最大 HP（FF Logs のログから取った値）。倒れる見込みの判定に使います"
                    } else {
                        "最大 HP（この枠のログがないので、同じロールの人のログの値）。倒れる見込みの判定に使います"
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
                            icon_btn("mem-add", Ic::Plus, "この右に枠を追加する")
                                .on_click(cx.listener(move |this, _, _, cx| this.add_member_after(&mid, cx)))
                        })
                        .child({
                            let mid = id.to_string();
                            icon_btn(
                                "mem-remove",
                                Ic::Trash,
                                if only_one {
                                    "最後の枠は消せません"
                                } else {
                                    "この枠を消す（割り当ても消えます。元に戻すで戻せます）"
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

    /// 部屋のメンバーのうち、この軽減表に入っていない人。押すと、この枠に入る
    fn render_others(&self, id: &str, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.plan_is_in_room() || self.room_id == raid_room_store::LOCAL_ROOM {
            return None;
        }
        let here = |name: &str| self.plan.members.iter().any(|m| m.name == name);
        let mut others: Vec<_> = self.swap_choices().into_iter().filter(|p| !here(&p.name)).collect();
        // 同じロールの人を先に
        let role = self.plan.member(id).and_then(|m| m.role());
        others.sort_by_key(|p| p.seat().role() != role);
        let mut row = div().flex().flex_wrap().gap_1();
        for p in &others {
            let (mid, person) = (id.to_string(), p.clone());
            row = row.child(
                Button::new(SharedString::from(format!("swap-{}", p.name)))
                    .xsmall()
                    .outline()
                    .icon(Ic::ArrowRightLeft)
                    .label(p.name.clone())
                    .child(div().text_color(role_color(p.seat().role())).child(p.job.clone()))
                    .tooltip(format!("{}（{}）と交代", p.name, p.job))
                    .on_click(cx.listener(move |this, _, _, cx| this.replace_member(&mid, &person, cx))),
            );
        }
        (!others.is_empty()).then_some(row)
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
