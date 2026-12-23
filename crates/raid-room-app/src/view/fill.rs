//! 足りない攻撃をまとめて埋める（下書き）と、その結果の一覧。docs/specs/fill-gaps.md

use super::*;

/// まとめて埋めた結果。直したり元に戻したりしたものは、今のプランを見て一覧から外す
#[derive(Default)]
pub(super) struct FillResult {
    /// 攻撃の ID と、そのために足した配置の ID。攻撃の時刻順
    added: Vec<(String, Vec<String>)>,
    /// 埋めきれなかった攻撃
    left: Vec<String>,
}

impl PlannerView {
    /// 足りない攻撃に、使える軽減をまとめて置く。1回の「元に戻す」で全部戻る
    pub(super) fn fill_gaps(&mut self, cx: &mut Context<Self>) {
        // HP が分かるプランでは、判定を画面に出していなくても、倒れないところまで足す
        let fill = raid_room_core::fill_gaps(&self.plan, &self.book, true);
        let mut added = Vec::new();
        for f in fill.filled {
            let ids = f.placements.iter().map(|c| self.plan.add_placement(&c.member_id, &c.skill_id, c.time)).collect();
            added.push((f.event_id, ids));
        }
        self.fill = FillResult { added, left: fill.left };
        self.selection = Selection::Filled;
        self.changed(cx);
        cx.notify();
    }

    /// 足した配置のうち、今もあるもの
    fn fill_rows(&self) -> Vec<(&BossEvent, Vec<&raid_room_core::Placement>)> {
        self.fill
            .added
            .iter()
            .filter_map(|(ev, ids)| {
                let ps: Vec<_> = ids.iter().filter_map(|id| self.plan.placement(id)).collect();
                Some((self.plan.event(ev)?, ps)).filter(|(_, ps)| !ps.is_empty())
            })
            .collect()
    }

    /// 埋めきれなかった攻撃のうち、今も足りないもの（倒れる見込みなら true）
    fn fill_left(&self) -> Vec<(&BossEvent, bool)> {
        self.fill
            .left
            .iter()
            .filter_map(|id| {
                let lethal = self.hp.get(id).is_some_and(|s| s.lethal());
                (lethal || self.shortfalls.contains(id)).then_some((self.plan.event(id)?, lethal))
            })
            .collect()
    }

    /// 結果の一覧に出すものが、もうない
    pub(super) fn fill_is_gone(&self) -> bool {
        self.fill_rows().is_empty() && (!self.fill.added.is_empty() || self.fill_left().is_empty())
    }

    pub(super) fn render_fill(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.fill_rows();
        let left = self.fill_left();
        let count: usize = rows.iter().map(|(_, ps)| ps.len()).sum();
        let head = div().flex().items_center().gap_2().child(Icon::new(Ic::ShieldPlus).size(px(16.0)).text_color(accent())).child(
            div().flex_1().text_base().font_weight(FontWeight::BOLD).child(if count > 0 {
                format!("軽減を {count}個 置きました")
            } else {
                "置ける軽減がありませんでした".to_string()
            }),
        );
        let mut d = div().flex().flex_col().gap_3().child(head);
        if count > 0 {
            d = d.child(
                div()
                    .text_xs()
                    .text_color(text_dim())
                    .child("機械で選んだ下書きです。使う順番や役割の分担に合わせて直してください。Ctrl+Z でまとめて元に戻せます"),
            );
        }
        if !left.is_empty() {
            let mut list = div().flex().flex_col().gap_0p5().p_2().rounded_md().bg(warn().opacity(0.08)).child(
                div()
                    .text_xs()
                    .text_color(text_dim())
                    .child("使える軽減だけでは足りない攻撃（ギミックで受ける人を減らすものかもしれません）"),
            );
            for (ev, lethal) in left {
                let (icon, color) = if lethal { (Ic::Skull, danger()) } else { (Ic::ShieldAlert, warn()) };
                list = list.child(self.fill_event_row(format!("fill-left-{}", ev.id), Some((icon, color)), ev, cx));
            }
            d = d.child(list);
        }
        let mut list = div().flex().flex_col().gap_2();
        for (ev, ps) in rows {
            let mut chips = div().flex().flex_wrap().gap_1().pl(px(58.0));
            for p in ps {
                let (Some(skill), Some(member)) = (self.book.get(&p.skill_id), self.plan.member(&p.member_id)) else { continue };
                chips = chips.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(member_color(member)).child(member.name.clone()),
                        )
                        .child(self.skill_chip(skill, skill.kind == Kind::Barrier)),
                );
            }
            list = list
                .child(div().flex().flex_col().gap_0p5().child(self.fill_event_row(format!("fill-{}", ev.id), None, ev, cx)).child(chips));
        }
        d.child(list).into_any_element()
    }

    /// 攻撃の1行（時刻と名前）。一覧を残したまま見られるよう、押すとその時刻へスクロールするだけ
    fn fill_event_row(&self, id: String, mark: Option<(Ic, Hsla)>, ev: &BossEvent, cx: &mut Context<Self>) -> impl IntoElement {
        let t = ev.time;
        div()
            .id(ElementId::Name(id.into()))
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(surface_hover()))
            .child(div().w(px(50.0)).flex_none().text_right().text_xs().text_color(text_dim()).child(format_time(t)))
            .when_some(mark, |d, (icon, color)| d.child(Icon::new(icon).size(px(14.0)).text_color(color)))
            .child(div().flex_1().min_w_0().text_xs().font_weight(FontWeight::SEMIBOLD).child(ev.name.clone()))
            .child(dmg_icon(ev.damage_type, 13.0).text_color(type_color(ev.damage_type)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.scroll_to_time(t);
                cx.notify();
            }))
    }
}
