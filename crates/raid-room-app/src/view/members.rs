//! 部屋のメンバーの画面: 名前と、出すことのあるジョブ（メイン1つとサブ）。docs/specs/rooms.md

use raid_room_core::job::job_named;
use raid_room_core::{MAX_JOBS, Person};

use super::jobs::{icon_cell, job_rows};
use super::*;

const LIST_W: f32 = 560.0;

pub(super) struct MembersPage {
    /// 足す人の名前
    pub(super) add: Entity<InputState>,
    /// 選んでいる人の名前
    pub(super) name: bound::BoundInput,
    pub(super) history: people::PeopleHistory,
    /// これまでに足した人の数（足す人の ID に付ける）
    pub(super) added: usize,
    _subs: [Subscription; 2],
}

impl MembersPage {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let add = cx.new(|cx| InputState::new(window, cx).placeholder("名前を入れて Enter で追加"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("名前"));
        let _subs = [
            cx.subscribe_in(&add, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_person(window, cx);
                }
            }),
            cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_person_name(cx);
                }
            }),
        ];
        Self { add, name: bound::BoundInput::new(name), history: Default::default(), added: 0, _subs }
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.add.focus_handle(cx).is_focused(window) || self.name.is_focused(window, cx)
    }

    pub(super) fn name_focused(&self, window: &Window, cx: &App) -> bool {
        self.name.is_focused(window, cx)
    }

    /// メンバーが入れ替わったので、名前の欄を入れ直す
    pub(super) fn stale(&mut self) {
        self.name.mark_stale();
    }
}

impl PlannerView {
    fn person(&self, id: &str) -> Option<&Person> {
        self.room.members().iter().find(|p| p.id == id)
    }

    /// 名前の欄に書いた人を足して、選ぶ（続けてジョブを選べるように）。欄は空にして、続けて書けるように残す
    pub(super) fn add_person(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.members.add.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        if self.room.members().iter().any(|p| p.name == name) {
            self.status = format!("「{name}」はもういます").into();
            cx.notify();
            return;
        }
        self.status = SharedString::default();
        self.commit_person_name(cx);
        let id = self.new_person_id();
        self.edit_people(cx, |list| list.push(Person { id: id.clone(), name, ..Default::default() }));
        self.members.add.update(cx, |s, cx| s.set_value("", window, cx));
        self.selection = Selection::Person(id);
    }

    /// 名前の入力を確定する。出欠の名前も一緒に変わる
    pub(super) fn commit_person_name(&mut self, cx: &mut Context<Self>) {
        let Some((id, name)) = self.members.name.edit(cx) else { return };
        // 出欠は名前で結んでいるので、同じ名前の人は2人にできない。答えだけのある名前（助っ人）にも変えられない
        if self.schedule_members().contains(&name) {
            self.members.stale();
            self.status = format!("「{name}」はもういるので、変えませんでした").into();
            cx.notify();
            return;
        }
        self.members.name.committed(name.clone());
        self.edit_people(cx, |list| {
            if let Some(p) = list.iter_mut().find(|p| p.id == id) {
                p.name = name;
            }
        });
    }

    /// 名前の欄を、選んでいる人に合わせる（描画の最初に呼ぶ）
    pub(super) fn sync_person_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Selection::Person(id) = self.selection.clone() else { return };
        if self.members.name.is_bound_to(&id) {
            return;
        }
        self.commit_person_name(cx);
        let name = self.person(&id).map(|p| p.name.clone()).unwrap_or_default();
        self.members.name.bind(id, name, window, cx);
    }

    /// 選んでいる人を直す
    fn change_person(&mut self, id: &str, cx: &mut Context<Self>, change: impl FnOnce(&mut Person)) {
        self.commit_person_name(cx);
        self.edit_people(cx, |list| {
            if let Some(p) = list.iter_mut().find(|p| p.id == id) {
                change(p);
            }
        });
    }

    /// ジョブを足す・外す
    pub(super) fn toggle_person_job(&mut self, id: &str, label: &str, cx: &mut Context<Self>) {
        self.status = match self.person(id).is_some_and(|p| !p.clone().toggle_job(label)) {
            true => format!("ジョブは{MAX_JOBS}つまでです。先に1つ外してください").into(),
            false => SharedString::default(),
        };
        self.change_person(id, cx, |p| {
            p.toggle_job(label);
        });
    }

    /// 並びを1つ動かす（日程の列の順にもなる）
    fn move_person(&mut self, id: &str, down: bool, cx: &mut Context<Self>) {
        self.commit_person_name(cx);
        self.edit_people(cx, |list| {
            let Some(i) = list.iter().position(|p| p.id == id) else { return };
            let to = if down { i + 1 } else { i.wrapping_sub(1) };
            if to < list.len() {
                list.swap(i, to);
            }
        });
    }

    pub(super) fn remove_person(&mut self, id: &str, cx: &mut Context<Self>) {
        self.commit_person_name(cx);
        let Some(name) = self.person(id).map(|p| p.name.clone()) else { return };
        self.edit_people(cx, |list| list.retain(|p| p.id != id));
        self.selection = Selection::None;
        // 答えは消さないので、日程には残り、人数にも入る
        let answered = self.room.schedule.sessions.iter().any(|s| s.replies.contains_key(&name));
        self.status = if answered {
            format!("「{name}」の出欠の答えは、日程に残っていて、人数にも入ります。日程で名前を押すと、まとめて消せます").into()
        } else {
            SharedString::default()
        };
    }

    /// その人のジョブ（メイン、サブの順）
    fn person_jobs(&self, p: &Person) -> Vec<&'static str> {
        p.jobs().filter_map(|j| job_named(j)).collect()
    }

    pub(super) fn render_members(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col().gap_1();
        for p in self.room.members() {
            let id = p.id.clone();
            let mut jobs = div().flex().items_center().gap_2();
            for (i, job) in self.person_jobs(p).into_iter().enumerate() {
                jobs = jobs.child(self.job_mark(&id, job, if i == 0 { 28.0 } else { 20.0 }));
            }
            let on = self.selection == Selection::Person(id.clone());
            list = list.child(
                div()
                    .id(ElementId::Name(format!("person-{id}").into()))
                    .test_support()
                    .flex()
                    .items_center()
                    .h(px(44.0))
                    .px_3()
                    .rounded_md()
                    .cursor_pointer()
                    .when(on, |d| d.bg(accent().opacity(0.18)))
                    .when(!on, |d| d.hover(|d| d.bg(surface_hover())))
                    .child(div().w(px(220.0)).flex_none().pr_2().truncate().font_weight(FontWeight::SEMIBOLD).child(p.name.clone()))
                    .child(jobs)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selection = Selection::Person(id.clone());
                        cx.notify();
                    })),
            );
        }
        div().id("members").flex_1().min_w_0().h_full().overflow_y_scroll().p_4().child(
            div()
                .max_w(px(LIST_W))
                .flex()
                .flex_col()
                .gap_3()
                .child(list)
                .child(Input::new(&self.members.add).prefix(Icon::new(Ic::UserPlus).size(px(14.0)).text_color(text_faint()))),
        )
    }

    /// 右のパネル: 名前と、ジョブを選ぶ格子
    pub(super) fn render_person(&self, id: &str, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = self.person(id)?;
        let mine = self.person_jobs(p);
        let at = self.room.members().iter().position(|x| x.id == id)?;
        let last = self.room.members().len() - 1;
        let mut chosen = div().flex().items_center().gap_1().h(px(42.0));
        for (i, job) in mine.iter().copied().enumerate() {
            let label = job_name(job).unwrap_or(job);
            if i == 0 {
                chosen =
                    chosen.child(self.job_mark("main", job, 34.0)).child(div().mx_1p5().text_xs().text_color(text_dim()).child("メイン"));
                continue;
            }
            let person = id.to_string();
            let cell = icon_cell(format!("main-{job}"), self.job_icon(job, 24.0), format!("{label}をメインにする"), false);
            chosen = chosen.child(
                cell.on_click(cx.listener(move |this, _, _, cx| this.change_person(&person, cx, |p| p.make_main(label)))).test_support(),
            );
        }
        let mut grid = div().flex().flex_col().gap_1();
        for row in job_rows() {
            grid = grid.child(div().flex().flex_wrap().gap_1().children(row.into_iter().map(|job| {
                let label = job_name(job).unwrap_or(job);
                let person = id.to_string();
                icon_cell(format!("pjob-{job}"), self.job_icon(job, 28.0), label, mine.contains(&job))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_person_job(&person, label, cx)))
                    .test_support()
            })));
        }
        let step = |key: &'static str, icon: Ic, tip: &'static str, down: bool, disabled: bool, cx: &mut Context<Self>| {
            let id = id.to_string();
            icon_btn(key, icon, tip).disabled(disabled).on_click(cx.listener(move |this, _, _, cx| this.move_person(&id, down, cx)))
        };
        let gone = id.to_string();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.bound_field(&self.members.name, cx))
                .child(if mine.is_empty() {
                    div().h(px(42.0)).flex().items_center().text_xs().text_color(text_dim()).child("ジョブを3つまで選ぶ")
                } else {
                    chosen
                })
                .child(grid)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(step("person-up", Ic::ChevronUp, "上へ", false, at == 0, cx))
                        .child(step("person-down", Ic::ChevronDown, "下へ", true, at == last, cx))
                        .child(div().flex_1())
                        .child(
                            icon_btn("person-remove", Ic::Trash, "部屋のメンバーから外す（Ctrl+Z で戻せます）")
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_person(&gone, cx))),
                        ),
                ),
        )
    }

    /// メンバーがまだいないとき、日程からメンバーの画面へ行くボタン（日程の列は、ここの名前になる）
    pub(super) fn add_members_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("schedule-add-members")
            .small()
            .ghost()
            .icon(Ic::UserPlus)
            .label("メンバーを追加する")
            .on_click(cx.listener(|this, _, window, cx| this.set_mode(Mode::Members, window, cx)))
    }

    pub(super) fn members_undo_buttons(&self, cx: &mut Context<Self>) -> [Button; 2] {
        [
            icon_btn("undo", Ic::Undo2, "元に戻す（Ctrl+Z）")
                .disabled(!self.members.history.can_undo())
                .on_click(cx.listener(|this, _, _, cx| this.undo_people(cx))),
            icon_btn("redo", Ic::Redo2, "やり直し（Ctrl+Shift+Z / Ctrl+Y）")
                .disabled(!self.members.history.can_redo())
                .on_click(cx.listener(|this, _, _, cx| this.redo_people(cx))),
        ]
    }
}
