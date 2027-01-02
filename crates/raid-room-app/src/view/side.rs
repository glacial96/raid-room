//! 右パネル（概要、スキル一覧、配置済みスキル、ボスの攻撃、コメント）
//!
//! 方針は docs/product/ui-design.md。見出しは付けず、数値はアイコンと数字で出し、詳しい説明はツールチップに回す。

use super::sidebar::Menu;
use super::*;
use raid_room_core::Unusable;

impl PlannerView {
    // ─── 描画: サイドパネル ───

    pub(super) fn render_side(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel_div = div()
            .id("side")
            .test_support()
            .w(px(SIDE_W))
            .h_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_3()
            .bg(panel())
            .overflow_y_scroll()
            .text_sm()
            .text_color(text_main());

        match self.selection.clone() {
            Selection::Slot { member_id, time } => {
                panel_div = panel_div.child(self.render_picker(&member_id, time, cx));
                let target = CommentTarget::Member { member: member_id.clone(), time };
                panel_div = panel_div.child(self.render_comments(target, cx));
            }
            Selection::Placement(id) => {
                if let Some(el) = self.render_placement_detail(&id, cx) {
                    panel_div = panel_div.child(el);
                }
                panel_div = panel_div.child(self.render_comments(CommentTarget::Placement(id), cx));
            }
            Selection::Event(id) => {
                if let Some(el) = self.table().render_event_detail(&id, cx) {
                    panel_div = panel_div.child(el);
                }
                panel_div = panel_div.child(self.render_comments(CommentTarget::Event(id), cx));
            }
            Selection::Member(id) => {
                if let Some(el) = self.render_member_edit(&id, cx) {
                    panel_div = panel_div.child(el);
                }
            }
            Selection::Import => {
                panel_div = panel_div.child(self.render_import(cx));
            }
            Selection::Sheets => {
                panel_div = panel_div.child(self.render_sheets(cx));
            }
            Selection::Patch => {
                panel_div = panel_div.child(self.render_patch_panel(cx));
            }
            Selection::Person(id) => {
                if let Some(el) = self.render_person(&id, cx) {
                    panel_div = panel_div.child(el);
                }
            }
            Selection::Mine => {
                panel_div = panel_div.child(self.render_mine(cx));
            }
            // 日程は、表の上で直す（`schedule_edit.rs`）。パネルは出さない（`side_visible`）
            Selection::Session(_) | Selection::NewSessions => {}
            Selection::Notes => {
                panel_div = panel_div
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(Ic::MessageCircle).size(px(16.0)).text_color(accent()))
                            .child(div().text_base().font_weight(FontWeight::BOLD).child("プラン全体へのコメント")),
                    )
                    .child(self.render_comments(CommentTarget::Plan, cx));
            }
            Selection::LogEvent(id) => panel_div = panel_div.children(self.render_log_event(&id, cx)),
            Selection::LogUse(id) => panel_div = panel_div.children(self.render_log_use(&id)),
            Selection::None => {
                panel_div = panel_div.child(self.render_overview(cx));
            }
        }
        panel_div
    }

    /// スキルのアイコン（ツールチップに正式名称）
    pub(super) fn skill_icon_tip(&self, key: String, skill: &Skill, size: f32) -> impl IntoElement {
        let name: SharedString = skill.name.clone().into();
        div()
            .id(ElementId::Name(key.into()))
            .child(self.icon(skill, size))
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
    }

    /// スキルのチップ（アイコン＋正式名称）。バリアには小さな盾を付ける
    pub(super) fn skill_chip(&self, skill: &Skill, barrier: bool) -> Div {
        div()
            .flex()
            .items_center()
            .gap_1()
            .pl_0p5()
            .pr_2()
            .py_0p5()
            .rounded_md()
            .bg(surface())
            .text_xs()
            .child(self.icon(skill, 18.0))
            .child(skill.name.clone())
            .when(barrier, |d| d.child(Icon::new(Ic::ShieldPlus).size(px(11.0)).text_color(accent())))
    }

    /// 時刻（打ち込める）と、ずらすボタン（«  ‹  時刻  ›  »）。選んでいる配置・攻撃に効く
    pub(super) fn time_row(&self, time: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.plan.phase_at(time).map(|ph| (ph.name.clone(), time - ph.start));
        let mv = |key: &'static str, icon: Ic, tip: &'static str, delta: f32, cx: &mut Context<Self>| {
            icon_btn(key, icon, tip).on_click(cx.listener(move |this, _, _, cx| this.move_selected(delta, cx)))
        };
        let refused = self.time_input.refusal(&self.selection);
        let phase = phase.filter(|(_, rel)| (rel - time).abs() > 0.05);
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .child(mv("mv-5", Ic::ChevronsLeft, "5秒早める（Shift+↑）", -5.0, cx))
                    .child(mv("mv-1", Ic::ChevronLeft, "1秒早める（↑）", -1.0, cx))
                    .child(div().w(px(76.0)).font_weight(FontWeight::SEMIBOLD).child(self.bound_field(self.time_input.field(), cx)))
                    .child(mv("mv+1", Ic::ChevronRight, "1秒遅らせる（↓）", 1.0, cx))
                    .child(mv("mv+5", Ic::ChevronsRight, "5秒遅らせる（Shift+↓）", 5.0, cx)),
            )
            .when_some(phase, |d, (name, rel)| {
                d.child(div().text_xs().text_color(text_faint()).child(format!("{name} {}", format_time(rel))))
            })
            .when_some(refused, |d, text| d.child(div().text_xs().text_color(danger()).child(text)))
    }

    /// タイミングを合わせる攻撃（なし、または選ぶ）。選べるのは、効果の届く攻撃
    fn link_row(&self, p: &raid_room_core::Placement, cx: &mut Context<Self>) -> impl IntoElement {
        const NONE: &str = "なし（時刻を固定）";
        let name = |e: &BossEvent| format!("{} {}", format_time(e.time), e.name);
        let now = p.event.clone();
        let label = now.as_deref().and_then(|id| self.plan.event(id)).map_or(NONE.to_string(), name);
        let near = self.plan.linkable(&self.book, p).into_iter().map(|e| (Some(e.id.clone()), name(e)));
        let choices: Vec<(Option<String>, String)> = std::iter::once((None, NONE.to_string())).chain(near).collect();
        let (view, pid) = (cx.entity(), p.id.clone());
        let (changed, changed_id) = (view.clone(), p.id.clone());
        let open = self.link_menu.as_ref() == Some(&p.id);
        let alone = choices.len() == 1;
        let menu = Popover::new("link-menu")
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new("link-btn").xsmall().ghost().w_full().bg(surface()).disabled(alone).child(
                    div()
                        .flex()
                        .flex_1()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label))
                        .when(!alone, |d| d.child(Icon::new(Ic::ChevronDown).flex_none().size(px(12.0)).text_color(text_dim()))),
                ),
            )
            .on_open_change(move |open, _, cx| {
                changed.update(cx, |this, cx| {
                    this.link_menu = open.then(|| changed_id.clone());
                    cx.notify();
                })
            })
            .content(move |_, _, cx| {
                let menu = Menu { view: view.clone(), popover: cx.entity() };
                let mut list = div().id("link-list").flex().flex_col().gap_0p5().min_w(px(180.0)).max_h(px(320.0)).overflow_y_scroll();
                for (i, (event, text)) in choices.iter().enumerate() {
                    let (pid, event, current) = (pid.clone(), event.clone(), *event == now);
                    list = list.child(
                        div()
                            .id(ElementId::Name(format!("link-{i}").into()))
                            .test_support()
                            .flex_none()
                            .px_1p5()
                            .py_1()
                            .rounded_md()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|d| d.bg(surface_hover()))
                            .when(current, |d| d.bg(surface()).font_weight(FontWeight::SEMIBOLD))
                            .child(text.clone())
                            .on_click(menu.act(move |this, _, cx| {
                                if let Some(p) = this.plan.placement_mut(&pid) {
                                    p.event.clone_from(&event);
                                }
                                this.nudge = None;
                                this.changed(cx);
                            })),
                    );
                }
                list
            });
        // 攻撃の名前が切れないように、見出しは上の行に置く
        div()
            .id("link-row")
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(text_dim()).child("タイミングを合わせる攻撃"))
            .child(menu)
            .when(!open, |d| d.tooltip(|window, cx| Tooltip::new("この攻撃の時刻を変えると、スキルも同じだけ動きます").build(window, cx)))
    }

    pub(super) fn render_placement_detail(&self, id: &str, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = self.plan.placement(id)?;
        let skill = self.book.get(&p.skill_id)?;
        let member = self.plan.member(&p.member_id)?;
        let conflict = self.board.conflicts.get(id);
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(self.icon(skill, 36.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().text_base().font_weight(FontWeight::BOLD).child(skill.name.clone()))
                                .child(div().flex().gap_1p5().text_xs().child(self.seat_mark("use", member, 18.0))),
                        )
                        .child(
                            icon_btn("delete", Ic::Trash, "削除（Delete）")
                                .danger()
                                .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
                        ),
                )
                .child(skill_stats(skill, true))
                .when_some(skill.note.clone(), |d, n| {
                    d.child(
                        div()
                            .flex()
                            .gap_1p5()
                            .text_xs()
                            .text_color(text_dim())
                            .child(Icon::new(Ic::Info).size(px(12.0)).mt_0p5())
                            .child(div().flex_1().min_w_0().child(n)),
                    )
                })
                .child(self.time_row(p.time, cx))
                .child(self.link_row(p, cx))
                // 単体スキルの対象
                .when(skill.target == raid_room_core::Target::Single, |d| {
                    let current = self.plan.aimed_at(p, skill).map(str::to_string);
                    let mut row = div().flex().flex_wrap().items_center().gap_1().child(
                        div()
                            .id("tgt-label")
                            .mr_1()
                            .child(Icon::new(Ic::Target).size(px(14.0)).text_color(text_dim()))
                            .tooltip(|window, cx| Tooltip::new("対象").build(window, cx)),
                    );
                    // 自分に使えないスキルでは、使う人を選べない
                    for m in self.plan.members.iter().filter(|m| !skill.others_only || m.id != p.member_id) {
                        let mid = m.id.clone();
                        let pid = id.to_string();
                        let is_cur = current.as_deref() == Some(m.id.as_str());
                        row = row.child(
                            Button::new(ElementId::Name(format!("tgt-{}", m.id).into()))
                                .xsmall()
                                .when(is_cur, |b| b.primary())
                                .when(!is_cur, |b| b.ghost())
                                .child(self.seat_icon(m, 18.0))
                                .tooltip(m.name.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(pl) = this.plan.placement_mut(&pid) {
                                        pl.target = if pl.member_id == mid { None } else { Some(mid.clone()) };
                                    }
                                    this.changed(cx);
                                })),
                        );
                    }
                    d.child(row)
                })
                .when_some(conflict, |d, why| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .bg(danger().opacity(0.14))
                            .text_xs()
                            .child(Icon::new(Ic::TriangleAlert).size(px(14.0)).text_color(danger()))
                            .child(div().flex_1().min_w_0().child(self.table().unusable_text(why))),
                    )
                }),
        )
    }

    pub(super) fn render_overview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut confs: Vec<_> =
            self.board.conflicts.iter().filter_map(|(id, why)| self.plan.placement(id).map(|p| (p.clone(), why.clone()))).collect();
        confs.sort_by(|a, b| a.0.time.total_cmp(&b.0.time));
        let mut list = div().flex().flex_col().gap_1();
        for (p, why) in confs {
            let Some(member) = self.plan.member(&p.member_id) else { continue };
            let Some(skill) = self.book.get(&p.skill_id) else { continue };
            let pid = p.id.clone();
            let t = p.time;
            list = list.child(
                div()
                    .id(ElementId::Name(format!("conf-{}", p.id).into()))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(danger().opacity(0.10))
                    .cursor_pointer()
                    .hover(|d| d.bg(danger().opacity(0.22)))
                    .text_xs()
                    .child(Icon::new(Ic::TriangleAlert).size(px(13.0)).text_color(danger()))
                    .child(div().w(px(40.0)).child(format_time(t)))
                    .child(self.seat_icon(member, 18.0))
                    .child(self.icon(skill, 18.0))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(skill.name.clone()))
                    .child(match &why {
                        Unusable::Recasting(at) => stat(Ic::Hourglass, format!("{:.0}", at - t), danger()).into_any_element(),
                        // 先に使うスキル
                        Unusable::NeedsFirst(first) => div()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .text_color(danger())
                            .child("先に")
                            .children(self.book.get(&first.skill).map(|s| self.icon(s, 18.0)))
                            .into_any_element(),
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selection = Selection::Placement(pid.clone());
                        this.board.scroll_to_time(t);
                        cx.notify();
                    })),
            );
        }
        let empty = self.plan.placements.is_empty() && !self.plan.events.is_empty();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.render_patch_row(cx))
            // はじめての人向け: 何も置いていないときだけ、最初の一歩を出す
            .when(empty, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .bg(surface())
                        .text_xs()
                        .text_color(text_dim())
                        .child(Icon::new(Ic::MousePointerClick).size(px(16.0)).text_color(accent()))
                        .child(div().flex_1().min_w_0().child("メンバーの列の空きをクリックして、スキルを置きます")),
                )
            })
            .child(list)
    }
}

/// アイコン＋短い文字（数字）
pub(super) fn stat(icon: Ic, text: impl Into<SharedString>, color: Hsla) -> Div {
    div().flex().items_center().gap_0p5().text_xs().text_color(color).child(Icon::new(icon).size(px(12.0))).child(text.into())
}

/// スキルの性能をアイコンと数字で（対象・効果・効果時間・リキャスト）。ツールチップに文章で全部出す。
/// `full` でなければ（スキル一覧の行）、対象と効果だけにして行を軽くする
pub(super) fn skill_stats(s: &Skill, full: bool) -> impl IntoElement {
    use raid_room_core::Target;
    let dim = text_dim();
    let target = match s.target {
        Target::Party => Ic::Users,
        Target::SelfOnly => Ic::User,
        Target::Single => Ic::Target,
        Target::Enemy => Ic::Skull,
    };
    let mut row = div().flex().items_center().gap_2().child(Icon::new(target).size(px(12.0)).text_color(dim));
    let pct = |v: f32| format!("{v:.0}%");
    row = match s.kind {
        Kind::Mit if s.physical == s.magic => row.child(stat(Ic::Shield, pct(s.physical), dim)),
        Kind::Mit if s.physical == 0.0 => row.child(stat(Ic::WandSparkles, pct(s.magic), dim)),
        Kind::Mit if s.magic == 0.0 => row.child(stat(Ic::Sword, pct(s.physical), dim)),
        Kind::Mit => row.child(stat(Ic::Sword, pct(s.physical), dim)).child(stat(Ic::WandSparkles, pct(s.magic), dim)),
        Kind::Barrier => row.child(stat(Ic::ShieldPlus, "バリア", dim)),
        Kind::Invuln => row.child(stat(Ic::ShieldCheck, "無敵", good())),
        Kind::Heal => row.child(Icon::new(Ic::Heart).size(px(12.0)).text_color(dim)),
        Kind::Buff => row.child(Icon::new(Ic::Sparkle).size(px(12.0)).text_color(dim)),
    };
    if full {
        // 詳細では単位も付ける（アイコンだけでは効果時間とリキャストの区別が付きにくい）
        if s.duration > 0.0 {
            row = row.child(stat(Ic::Timer, format!("{}秒", s.duration), dim));
        }
        row = row.child(stat(
            Ic::RefreshCw,
            if s.gcd {
                "GCD".to_string()
            } else if s.charges > 1 {
                format!("{}秒 ×{}回", s.recast, s.charges)
            } else if let Some(min) = s.recast_min {
                format!("{min}〜{}秒", s.recast)
            } else {
                format!("{}秒", s.recast)
            },
            dim,
        ));
    }
    let tip: SharedString = skill_summary(s).into();
    row.id(ElementId::Name(format!("stats-{}", s.id).into())).tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}
