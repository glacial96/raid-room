//! プランのパッチ（スキル定義の版）を見る・変える（docs/runbooks/skills-update.md）。
//!
//! 変える前に、引き継ぐ・移す・捨てるスキルの数を見せる。変えたあとは元に戻せる（ふつうの編集と同じ）。

use super::*;

impl PlannerView {
    /// 開いているプランのパッチ（版のない古いプランは最初の版）
    pub(super) fn plan_patch(&self) -> String {
        match self.skills.for_plan(&self.plan) {
            Some(b) => b.game_version.clone(),
            None => self.plan.game_version.clone(),
        }
    }

    /// プランの定義をスキル定義の一覧から選び直す（プランを入れ替えたとき・パッチを変えたとき）。
    /// 知らないパッチなら最新の定義で表示し、概要に警告を出す
    pub(super) fn pick_book(&mut self) {
        let book = self.skills.for_plan(&self.plan).unwrap_or(self.skills.latest());
        if book.game_version != self.book.game_version {
            self.book = book.clone();
            self.names_stale();
        }
    }

    /// 概要の先頭: プランのパッチ。知らないパッチなら警告、パッチが2つ以上あれば変えるボタン
    pub(super) fn render_patch_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let known = self.skills.for_plan(&self.plan).is_some();
        let version = self.plan_patch();
        let color = if known { text_dim() } else { danger() };
        let tip: SharedString = if known {
            format!("このプランのスキル定義のパッチ: {version}").into()
        } else {
            format!("このプランはパッチ {version} のスキル定義で作られています。このアプリにはその定義がないので、新しい版のアプリにしてください").into()
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(color)
            .child(
                div()
                    .id("patch-version")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(Icon::new(if known { Ic::Tag } else { Ic::TriangleAlert }).size(px(13.0)))
                    .child(version)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
            )
            .when(known && self.skills.versions().len() > 1, |d| {
                d.child(Button::new("patch-open").xsmall().ghost().icon(Ic::ArrowRightLeft).tooltip("パッチを変える").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.patch_target = None;
                        this.selection = Selection::Patch;
                        cx.notify();
                    }),
                ))
            })
    }

    /// パッチを変える画面（右パネル）: パッチの一覧と、選んだパッチに変えたときの一覧
    pub(super) fn render_patch_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.plan_patch();
        let mut list = div().flex().flex_col().gap_1();
        for v in self.skills.versions().into_iter().rev() {
            let is_cur = v == current;
            let chosen = self.patch_target.as_deref() == Some(v);
            let target = v.to_string();
            list = list.child(
                div()
                    .id(SharedString::from(format!("patch-{v}")))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(!is_cur, |d| d.cursor_pointer().hover(|d| d.bg(surface_hover())))
                    .when(is_cur || chosen, |d| d.bg(surface()))
                    .child(
                        Icon::new(if is_cur {
                            Ic::CircleCheck
                        } else if chosen {
                            Ic::CircleDot
                        } else {
                            Ic::Circle
                        })
                        .size(px(13.0))
                        .text_color(if is_cur || chosen { accent() } else { text_faint() }),
                    )
                    .child(div().flex_1().child(v.to_string()))
                    .when(!is_cur, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.patch_target = Some(target.clone());
                            cx.notify();
                        }))
                    }),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(Ic::Tag).size(px(16.0)).text_color(accent()))
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("スキル定義のパッチ")),
            )
            .child(list);
        if let Some(to) = self.patch_target.clone() {
            panel = panel.child(self.render_patch_preview(&to, cx));
        }
        panel
    }

    /// 選んだパッチに変えたときの一覧と、変えるボタン
    fn render_patch_preview(&self, to: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let c = match raid_room_core::preview_change(&self.plan, &self.skills, to) {
            Ok(c) => c,
            Err(e) => return div().text_xs().text_color(danger()).child(e),
        };
        let line = |icon: Ic, color: Hsla, text: String| {
            div()
                .flex()
                .items_start()
                .gap_2()
                .text_xs()
                .child(Icon::new(icon).size(px(13.0)).mt(px(2.0)).text_color(color))
                .child(div().flex_1().min_w_0().child(text))
        };
        let mut body = div().flex().flex_col().gap_1p5().p_2().rounded_md().bg(surface());
        body = body.child(line(Ic::CircleCheck, good(), format!("そのまま引き継ぐ: {}件（効果量やリキャストが変わったものも）", c.kept)));
        for (from, to_name, n) in &c.moved {
            body = body.child(line(Ic::ArrowRightLeft, accent(), format!("{from} → {to_name}: {n}件")));
        }
        for (name, n) in &c.dropped {
            body = body.child(line(Ic::Trash, danger(), format!("{name}: {n}件（このパッチにないので外します）")));
        }
        if c.comments_moved > 0 {
            body = body.child(line(
                Ic::MessageCircle,
                text_dim(),
                format!("外すスキルへのコメント {}件は、メンバーと時刻へのコメントとして残します", c.comments_moved),
            ));
        }
        if c.targets_cleared > 0 {
            body = body.child(line(
                Ic::Target,
                text_dim(),
                format!("対象を選ばないスキルになったので、対象を外すもの: {}件", c.targets_cleared),
            ));
        }
        if c.new_conflicts > 0 {
            body = body.child(line(
                Ic::TriangleAlert,
                warn(),
                format!("リキャストが間に合わなくなる使用: {}件（変えたあと、概要に出ます）", c.new_conflicts),
            ));
        }
        let to_s = to.to_string();
        div().flex().flex_col().gap_2().child(body).child(
            div()
                .flex()
                .gap_1()
                .child(
                    Button::new("patch-apply")
                        .small()
                        .primary()
                        .icon(Ic::ArrowRightLeft)
                        .label(format!("パッチ {to} にする"))
                        .on_click(cx.listener(move |this, _, _, cx| this.apply_patch(&to_s, cx))),
                )
                .child(Button::new("patch-cancel").small().ghost().label("やめる").on_click(cx.listener(|this, _, _, cx| {
                    this.patch_target = None;
                    this.selection = Selection::None;
                    cx.notify();
                }))),
        )
    }

    /// パッチを変える（元に戻せる）
    pub(super) fn apply_patch(&mut self, to: &str, cx: &mut Context<Self>) {
        match raid_room_core::change_version(&mut self.plan, &self.skills, to) {
            Ok(c) => {
                let dropped: usize = c.dropped.iter().map(|d| d.1).sum();
                self.status = if dropped > 0 {
                    format!("パッチ {to} にしました。このパッチにないスキル {dropped}件を外しました（元に戻せます）")
                } else {
                    format!("パッチ {to} にしました")
                }
                .into();
                self.patch_target = None;
                self.selection = Selection::None;
                self.pick_book();
                self.changed(cx);
            }
            Err(e) => {
                self.status = e.into();
                cx.notify();
            }
        }
    }
}
