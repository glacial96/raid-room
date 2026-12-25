//! ログを映した表で選んだ攻撃・軽減の右パネル（読むだけ。docs/specs/live-review.md）

use super::log_marks::{slip_text, unused_color};
use super::side::skill_stats;
use super::*;

impl PlannerView {
    /// 攻撃: 軽減表のパネルと同じ中身から、直すところを除いたもの。予定と比べているときは、ずれの一覧と、軽減表への入口
    pub(super) fn render_log_event(&self, id: &str, cx: &mut Context<Self>) -> Option<Div> {
        let table = self.table();
        let log = table.log?;
        let ev = table.plan.event(id)?;
        let tag = |text: &'static str, c: Hsla| {
            div()
                .flex_none()
                .px_1p5()
                .rounded_sm()
                .bg(c.opacity(0.16))
                .text_xs()
                .text_color(c)
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let color = type_color(ev.damage_type);
        let (at, rel) = table.time_label(ev.time);
        let head = div().flex().flex_col().gap_1().child(div().text_base().font_weight(FontWeight::BOLD).child(ev.name.clone())).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(at))
                .when_some(rel, |d, r| d.child(div().text_xs().text_color(text_faint()).child(r)))
                .child(dmg_icon(ev.damage_type, 13.0).text_color(color))
                .when(ev.tankbuster, |d| d.child(tag("T強", danger())))
                .when(ev.raidwide, |d| d.child(tag("全体", color))),
        );
        // 何が足りなかったかを先に、そのときの軽減と HP はあとに
        let mut d = div().flex().flex_col().gap_3().child(head);

        let slips: Vec<_> = log.slips.iter().filter(|s| s.event_id == id).collect();
        if !slips.is_empty() {
            let mut list = div().id("log-slips").test_support().flex().flex_col().gap_2();
            for s in slips {
                let (Some(skill), Some(m)) = (table.book.get(&s.skill_id), table.plan.member(&s.member_id)) else { continue };
                let c = if s.used.is_some() { warn() } else { unused_color(&s.kind) };
                list = list.child(
                    div().flex().gap_2().pl_2().border_l_2().border_color(c).child(self.icon(skill, 22.0)).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(member_color(m)).child(m.name.clone()))
                                    .child(skill.name.clone()),
                            )
                            .child(div().text_color(text_dim()).child(slip_text(&s.kind))),
                    ),
                );
            }
            d = d.child(list);
        }
        let actual = raid_room_core::event_coverage(table.plan, table.book, ev).0;
        if let Some(p) = log.planned.get(id) {
            let (event, low) = (p.event.clone(), p.coverage > actual + 0.005);
            let text = low.then(|| format!("予定の軽減率 {:.0}%", p.coverage * 100.0));
            d = d.child(
                div().flex().items_center().justify_between().child(div().text_xs().text_color(text_dim()).children(text)).child(
                    Button::new("log-open-plan")
                        .small()
                        .icon(Ic::Pencil)
                        .label("軽減表で直す")
                        .on_click(cx.listener(move |this, _, window, cx| this.open_planned_attack(&event, window, cx))),
                ),
            );
        }
        Some(table.event_facts(d, ev, cx))
    }

    /// 使った軽減
    pub(super) fn render_log_use(&self, id: &str) -> Option<Div> {
        let table = self.table();
        let p = table.plan.placement(id)?;
        let (skill, m) = (table.book.get(&p.skill_id)?, table.plan.member(&p.member_id)?);
        let target = p.target.as_ref().and_then(|t| table.plan.member(t)).filter(|t| t.id != m.id);
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div().flex().items_center().gap_2p5().child(self.icon(skill, 36.0)).child(
                        div().flex_1().min_w_0().child(div().text_base().font_weight(FontWeight::BOLD).child(skill.name.clone())).child(
                            div()
                                .flex()
                                .gap_1p5()
                                .text_xs()
                                .child(div().text_color(member_color(m)).font_weight(FontWeight::SEMIBOLD).child(m.name.clone()))
                                .when_some(target, |d, t| {
                                    d.child(div().text_color(text_faint()).child("→"))
                                        .child(div().text_color(member_color(t)).font_weight(FontWeight::SEMIBOLD).child(t.name.clone()))
                                })
                                .child(div().text_color(text_dim()).child(format!("{} に使用", format_time(p.time)))),
                        ),
                    ),
                )
                .child(skill_stats(skill, true))
                .when_some(table.slip_of(id), |d, s| {
                    d.child(div().p_2().rounded_md().bg(warn().opacity(0.14)).text_xs().child(slip_text(&s.kind)))
                }),
        )
    }

    /// 結び付いた予定の攻撃を、軽減表で開く
    fn open_planned_attack(&mut self, event: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.plan.event(event).map(|e| e.time) else { return };
        self.set_mode(Mode::Plan, window, cx);
        self.selection = Selection::Event(event.to_string());
        self.board.scroll_to_time(t);
        cx.notify();
    }
}
