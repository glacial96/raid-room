//! 「自分」を選んで、自分の列・担当・出欠を目立たせる。その PC だけの設定で、共有しない。docs/specs/mine.md

use super::*;

/// 「自分」のパネルの状態（だれが自分かは設定 `UiSettings::me` に残る）
#[derive(Default)]
pub(super) struct Mine {
    /// 選び直しているところ
    picking: bool,
}

impl PlannerView {
    /// この部屋で選んだ自分の名前。シートとつなぐ前に選んだものは、つないだあとも使う
    pub(super) fn my_name(&self) -> Option<&str> {
        let me = &self.ui.me;
        me.get(&self.room_id).or_else(|| me.get(raid_room_store::LOCAL_ROOM)).map(String::as_str)
    }

    /// 開いているプランの、自分の枠
    pub(super) fn my_member(&self) -> Option<&raid_room_core::Member> {
        let name = self.my_name()?;
        self.plan.members.iter().find(|m| m.name == name)
    }

    fn is_me(&self, m: &raid_room_core::Member) -> bool {
        self.my_member().is_some_and(|me| me.id == m.id)
    }

    fn set_me(&mut self, name: &str, cx: &mut Context<Self>) {
        self.ui.me.insert(self.room_id.clone(), name.to_string());
        self.mine.picking = false;
        self.save_ui(cx);
        if self.mode == Mode::Plan {
            self.scroll_to_me();
        } else {
            self.selection = Selection::None;
        }
        cx.notify();
    }

    /// 枠の名前を変えたとき、自分ならいっしょに変える
    pub(super) fn rename_me(&mut self, old: &str, new: &str) {
        if self.my_name() == Some(old) {
            self.ui.me.insert(self.room_id.clone(), new.to_string());
            self.storage.save_ui_settings(&self.ui);
        }
    }

    /// 自分の列が見えるところまで、横にスクロールする
    fn scroll_to_me(&mut self) {
        if let Some(id) = self.my_member().map(|m| m.id.clone()) {
            self.scroll_to_member(&id);
        }
    }

    /// メンバーの列が見えるところまで、横にスクロールする
    pub(super) fn scroll_to_member(&mut self, id: &str) {
        let table = self.table();
        let mut x = 0.0;
        for m in table.visible_members() {
            if m.id == id {
                break;
            }
            x += table.column_width(&m.id);
        }
        let w = table.column_width(id);
        // 右のパネルがこれから開くなら、その分だけ狭くなる
        let view = table.viewport_members_width() - if self.side_visible() { 0.0 } else { SIDE_W };
        let max = (table.members_width() - view).max(0.0);
        let board = self.shown_board_mut();
        if x < board.h_off || x + w > board.h_off + view {
            board.h_off = x.min(max);
        }
    }

    /// ツールバーのボタン
    pub(super) fn mine_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let me = self.my_member().filter(|_| self.mode == Mode::Plan);
        let tip = match me {
            Some(m) => format!("自分（{}）の担当を見る", m.name),
            None => "自分を選ぶ（自分の列が目立ちます。この PC だけの設定です）".to_string(),
        };
        let icon = Icon::new(Ic::User).when_some(self.my_member(), |i, m| i.text_color(member_color(m)));
        Button::new("open-mine").small().ghost().icon(icon).tooltip(tip).selected(self.selection == Selection::Mine).on_click(cx.listener(
            |this, _, _, cx| {
                this.mine.picking = false;
                if this.selection != Selection::Mine {
                    this.scroll_to_me();
                }
                this.toggle_panel(Selection::Mine, cx);
            },
        ))
    }

    /// 右のパネル: 自分の担当。まだ選んでいなければ（日程の画面ではいつも）、だれが自分かを選ぶ
    pub(super) fn render_mine(&self, cx: &mut Context<Self>) -> AnyElement {
        let me = self.my_member();
        match me {
            Some(m) if !self.mine.picking && self.mode == Mode::Plan => {
                let empty = !self.plan.placements.iter().any(|p| p.member_id == m.id);
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(Ic::User).size(px(16.0)).text_color(member_color(m)))
                            .child(div().text_base().font_weight(FontWeight::BOLD).child(m.name.clone()))
                            .child(div().flex_1().text_xs().text_color(member_color(m)).child(m.job_label()))
                            .child(icon_btn("mine-change", Ic::Pencil, "自分を選び直す").on_click(cx.listener(|this, _, _, cx| {
                                this.mine.picking = true;
                                cx.notify();
                            }))),
                    )
                    .when(empty, |d| d.child(div().text_xs().text_color(text_dim()).child("この軽減表には、まだ担当がありません")))
                    .child(self.render_duties(&m.id, true, cx))
                    .into_any_element()
            }
            _ => {
                let mut list = div().flex().flex_col().gap_0p5();
                for m in self.plan.members.iter().filter(|m| !m.name.is_empty()) {
                    let name = m.name.clone();
                    list = list.child(
                        div()
                            .id(ElementId::Name(format!("me-{}", m.id).into()))
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_1p5()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(surface_hover()))
                            .when(self.is_me(m), |d| d.bg(surface()))
                            .child(div().w(px(3.0)).h(px(14.0)).rounded_sm().bg(member_color(m)))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                            .child(div().flex_1().text_xs().text_color(text_dim()).child(m.job_label()))
                            .on_click(cx.listener(move |this, _, _, cx| this.set_me(&name, cx))),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("自分はどれですか"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(text_dim())
                            .child("軽減表と日程で、自分の列が目立つようになります。この PC だけの設定で、ほかの人には伝わりません"),
                    )
                    .child(list)
                    .into_any_element()
            }
        }
    }
}
