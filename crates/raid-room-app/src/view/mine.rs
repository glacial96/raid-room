//! 「自分」を選んで、自分の列・担当・出欠を目立たせる。その PC だけの設定で、共有しない。docs/specs/mine.md

use raid_room_core::Member;
use raid_room_core::job::job_named;

use super::jobs::icon_cell;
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
        self.name_in(&self.room_id)
    }

    /// 部屋 `room` で選んだ自分の名前
    pub(super) fn name_in(&self, room: &str) -> Option<&str> {
        let me = &self.ui.me;
        me.get(room).or_else(|| me.get(raid_room_store::LOCAL_ROOM)).map(String::as_str)
    }

    /// 開いているプランの、自分の列。選んでいなければ、日程で選んだ「自分」のジョブの列（メイン、サブの順に探す）
    pub(super) fn my_member(&self) -> Option<&Member> {
        self.my_seat(&self.plan_id, &self.plan)
    }

    /// 軽減表 `id`（中身は `plan`）の、自分の列
    pub(super) fn my_seat<'a>(&self, id: &str, plan: &'a Plan) -> Option<&'a Member> {
        if let Some(m) = self.ui.my_seat.get(id).and_then(|m| plan.member(m)) {
            return Some(m);
        }
        let name = self.my_name()?;
        let me = self.room.members().iter().find(|p| p.name == name)?;
        me.jobs().filter_map(|j| job_named(j)).find_map(|job| {
            let mut seats = plan.members.iter().filter(|m| m.job == job);
            // 同じジョブが2つあれば、どちらか分からない
            seats.next().filter(|_| seats.next().is_none())
        })
    }

    fn picked(&mut self, cx: &mut Context<Self>) {
        self.mine.picking = false;
        self.save_ui(cx);
        cx.notify();
    }

    /// 日程の画面で、だれが自分かを選ぶ
    fn set_me(&mut self, name: &str, cx: &mut Context<Self>) {
        self.ui.me.insert(self.room_id.clone(), name.to_string());
        self.selection = Selection::None;
        self.picked(cx);
    }

    /// 開いている軽減表で、どの列が自分かを選ぶ
    fn set_my_seat(&mut self, member: &str, cx: &mut Context<Self>) {
        // もうない軽減表の分は捨てる
        self.ui.my_seat.retain(|id, _| self.plan_list.iter().any(|p| p.id == *id));
        self.ui.my_seat.insert(self.plan_id.clone(), member.to_string());
        self.picked(cx);
        self.scroll_to_me();
    }

    /// 名前が変わった人（前, 今）に自分がいれば、いっしょに変える
    pub(super) fn rename_me(&mut self, renames: &[(String, String)]) {
        let new = self.my_name().and_then(|me| renames.iter().find(|r| r.0 == me)).map(|r| r.1.clone());
        if let Some(new) = new {
            self.ui.me.insert(self.room_id.clone(), new);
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
                            .child(self.seat_icon(m, 28.0))
                            .child(
                                div().flex_1().text_base().font_weight(FontWeight::BOLD).text_color(member_color(m)).child(m.name.clone()),
                            )
                            .child(icon_btn("mine-change", Ic::Pencil, "自分を選び直す").on_click(cx.listener(|this, _, _, cx| {
                                this.mine.picking = true;
                                cx.notify();
                            }))),
                    )
                    .when(empty, |d| d.child(div().text_xs().text_color(text_dim()).child("この軽減表には、まだ担当がありません")))
                    .child(self.render_duties(&m.id, true, cx))
                    .into_any_element()
            }
            _ if self.mode == Mode::Plan => {
                let on = me.map(|m| m.id.as_str());
                let seats = self.plan.members.iter().map(|m| {
                    let id = m.id.clone();
                    icon_cell(format!("me-{}", m.id), self.seat_icon(m, 28.0).into_any_element(), m.name.clone(), on == Some(m.id.as_str()))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_my_seat(&id, cx)))
                        .test_support()
                });
                let list = div().flex().flex_wrap().gap_1().children(seats);
                ask("自分はどの列ですか", "自分の列が目立つようになります。この PC だけの設定で、ほかの人には伝わりません", list)
            }
            _ => {
                let mut list = div().flex().flex_col().gap_0p5();
                for (i, name) in self.schedule_members().into_iter().enumerate() {
                    list = list.child(
                        div()
                            .id(ElementId::Name(format!("me-person-{i}").into()))
                            .test_support()
                            .px_1p5()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(surface_hover()))
                            .when(self.my_name() == Some(name.as_str()), |d| d.bg(surface()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| this.set_me(&name, cx))),
                    );
                }
                if self.schedule_members().is_empty() {
                    list = list.child(self.add_members_button(cx));
                }
                ask(
                    "自分はだれですか",
                    "日程で、自分の列が目立つようになります。軽減表でも、自分のジョブの列が目立ちます。この PC だけの設定で、ほかの人には伝わりません",
                    list,
                )
            }
        }
    }
}

/// 自分を選んでもらう
fn ask(title: &'static str, about: &'static str, list: Div) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(div().text_base().font_weight(FontWeight::BOLD).child(title))
        .child(div().text_xs().text_color(text_dim()).child(about))
        .child(list)
        .into_any_element()
}
