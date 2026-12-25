//! ログを映した表にだけ重ねる印: 予定とのずれと、倒れていた間（docs/specs/live-review.md）

use raid_room_core::{DeviationKind, Slip};

use super::board::slip_key;
use super::*;

/// 使わなかった軽減の印の色。倒れていて使えなかったものは、責めないように目立たせない
pub(super) fn unused_color(kind: &DeviationKind) -> Hsla {
    match kind {
        DeviationKind::Down => text_faint(),
        _ => danger(),
    }
}

/// ずれの説明
pub(super) fn slip_text(kind: &DeviationKind) -> String {
    match kind {
        DeviationKind::Early(s) => format!("予定より {s:.1}秒早く、攻撃に効いていなかった"),
        DeviationKind::Late(s) => format!("予定より {s:.1}秒遅く、攻撃に効いていなかった"),
        DeviationKind::Down => "予定していたが、倒れていて使えなかった".into(),
        DeviationKind::Missing | DeviationKind::Extra => "予定していたが、使われなかった".into(),
    }
}

/// チップの下に添える短い文字
pub(super) fn slip_label(kind: &DeviationKind, short: bool) -> Option<String> {
    let (secs, word) = match kind {
        DeviationKind::Early(s) => (s, "早い"),
        DeviationKind::Late(s) => (s, "遅い"),
        _ => return None,
    };
    Some(if short { word.into() } else { format!("{secs:.1}秒{word}") })
}

impl<'a> Table<'a> {
    /// この使用の、予定とのずれ
    pub(super) fn slip_of(&self, placement: &str) -> Option<&'a Slip> {
        self.log?.slips.iter().find(|s| s.used.as_deref() == Some(placement))
    }

    /// 倒れていた間の帯と、倒れた印
    pub(super) fn paint_downs(&self, mut col: Div, member_id: &str, w: f32) -> Div {
        let Some(log) = self.log else { return col };
        let end = self.plan.end_time();
        for (i, d) in log.downs.iter().enumerate().filter(|(_, d)| d.member_id == member_id) {
            let y = self.y_of(d.from);
            let h = (self.y_of(d.to.unwrap_or(end)) - y).max(16.0);
            let tip = match d.to {
                Some(to) => format!("{} に倒れた（{} には起きていた）", format_time(d.from), format_time(to)),
                None => format!("{} に倒れた", format_time(d.from)),
            };
            col = col
                .child(
                    div().absolute().left(px(2.0)).top(px(y)).w(px(w - 4.0)).h(px(h)).border_t_2().border_color(danger()).bg(down_band()),
                )
                .child(
                    div()
                        .id(ElementId::Name(format!("down-{member_id}-{i}").into()))
                        .test_support()
                        .absolute()
                        .left(px(w - COL_PAD - self.memo_w()))
                        .top(px(y + 3.0))
                        .child(Icon::new(Ic::Skull).size(px(15.0)).text_color(danger()))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                );
        }
        col
    }

    /// 予定していて使わなかった軽減を、使うはずだった時刻に点線で出す。押すと、効くはずだった攻撃を選ぶ
    pub(super) fn paint_unused(
        &self,
        mut col: Div,
        member_id: &str,
        lanes: &[String],
        (vis_lo, vis_hi): (f32, f32),
        cx: &mut Context<PlannerView>,
    ) -> Div {
        let slips = self.log.map_or(&[][..], |l| &l.slips);
        let lane_w = self.lane_w();
        let icon_only = self.icon_only();
        let h = if icon_only { self.chip_h().min(lane_w - 2.0) } else { self.chip_h() };
        let w = if icon_only { h } else { lane_w - 8.0 };
        for (i, s) in slips.iter().enumerate().filter(|(_, s)| s.used.is_none() && s.member_id == member_id) {
            let Some(skill) = self.book.get(&s.skill_id).filter(|_| s.time >= vis_lo && s.time <= vis_hi) else { continue };
            let Some(skill_lane) = lanes.iter().position(|l| *l == s.skill_id) else { continue };
            let lane = if self.compact() { self.board.packed.get(&slip_key(i)).copied().unwrap_or(0) } else { skill_lane };
            let color = unused_color(&s.kind);
            let tip = format!("{}　{}\n{}", skill.name, format_time(s.time), slip_text(&s.kind));
            let event = s.event_id.clone();
            let fits = !icon_only && skill.name.chars().count() as f32 * 10.5 <= w - h - 6.0;
            col = col.child(
                div()
                    .id(ElementId::Name(slip_key(i).into()))
                    .test_support()
                    .absolute()
                    .left(px(COL_PAD + lane as f32 * lane_w + 1.0))
                    .top(px(self.y_of(s.time)))
                    .w(px(w))
                    .h(px(h))
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .overflow_hidden()
                    .border_2()
                    .border_dashed()
                    .border_color(color)
                    .bg(color.opacity(0.10))
                    .cursor_pointer()
                    .child(div().flex_none().opacity(0.5).child(self.app.icon(skill, h - 4.0)))
                    .when(fits, |d| d.text_size(px(10.0)).text_color(color).whitespace_nowrap().child(skill.name.clone()))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.selection = Selection::LogEvent(event.clone());
                            this.focus.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        col
    }
}
