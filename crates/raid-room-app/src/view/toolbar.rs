//! ツールバーと「表示」メニュー

use super::*;

impl PlannerView {
    // ─── 描画: ツールバー ───

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let n_conf = self.board.conflicts.len();
        let sel = self.selection.clone();
        let sep = || div().w(px(1.0)).h(px(18.0)).mx_1().bg(line());
        let bar = || div().flex().flex_none().items_center().gap_1().px_4().h(px(46.0)).bg(panel());
        match self.mode {
            Mode::Plan => {}
            Mode::Start => {
                return bar().child(div().flex_1()).children(self.render_update(cx)).child(self.render_help(cx)).into_any_element();
            }
            // ログの URL と取得だけ（軽減表の道具は出さない）
            Mode::Review => {
                return bar()
                    .child(self.render_plan_tabs(cx))
                    .child(self.render_live_bar(cx))
                    .children(self.log_view_buttons(cx))
                    .child(self.render_help(cx))
                    .into_any_element();
            }
            Mode::Log => {
                return bar()
                    .child(self.render_live_bar(cx))
                    .children(self.log_view_buttons(cx))
                    .child(self.render_help(cx))
                    .into_any_element();
            }
            Mode::Members => {
                return bar()
                    .child(Icon::new(Ic::Users).size(px(16.0)).text_color(accent()))
                    .child(div().flex_1().ml_1().text_base().font_weight(FontWeight::BOLD).child("メンバー"))
                    .children(self.members_undo_buttons(cx))
                    .child(sep())
                    .child(self.render_help(cx))
                    .into_any_element();
            }
            Mode::Schedule => {
                return bar()
                    .child(Icon::new(Ic::CalendarDays).size(px(16.0)).text_color(accent()))
                    .child(div().flex_1().ml_1().text_base().font_weight(FontWeight::BOLD).child("日程"))
                    .when_some(self.repeat_button(cx), |d, b| d.child(b).child(sep()))
                    .children(self.schedule_undo_buttons(cx))
                    .child(sep())
                    .child(self.mine_button(cx))
                    .child(sep())
                    .child(self.render_help(cx))
                    .into_any_element();
            }
        }
        bar()
            .child(self.render_plan_tabs(cx))
            // 競合は1件以上のときだけ出す。押すと最初の競合へ
            .when(n_conf > 0, |d| {
                d.child(
                    Button::new("conflicts")
                        .small()
                        .danger()
                        .icon(Ic::TriangleAlert)
                        .label(n_conf.to_string())
                        .tooltip(format!("リキャストが間に合わないスキル {n_conf}件（押すと移動）"))
                        .on_click(cx.listener(|this, _, _, cx| this.jump_to_first_conflict(cx))),
                )
            })
            .children(self.attack_alerts(cx))
            .child(div().flex_1())
            .children(self.render_update(cx))
            .child(
                icon_btn("undo", Ic::Undo2, "元に戻す（Ctrl+Z）")
                    .disabled(!self.history.can_undo())
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                icon_btn("redo", Ic::Redo2, "やり直し（Ctrl+Shift+Z / Ctrl+Y）")
                    .disabled(!self.history.can_redo())
                    .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(sep())
            .child(self.mine_button(cx))
            .child(self.fit_all_button(cx))
            .children(self.show_hp_button(cx))
            .child(
                icon_btn(
                    "show-notes",
                    Ic::StickyNote,
                    if self.ui.show_notes {
                        "コメントをアイコンだけにする（ホバーで本文）"
                    } else {
                        "コメントの本文を表に表示する"
                    },
                )
                .selected(self.ui.show_notes)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ui.show_notes = !this.ui.show_notes;
                    this.save_ui(cx);
                })),
            )
            .child({
                let open = self.plan.comments.iter().filter(|c| c.target == CommentTarget::Plan && c.reply_to.is_none()).count();
                div()
                    .relative()
                    .child(
                        icon_btn("open-notes", Ic::MessageCircle, "プラン全体へのコメント")
                            .selected(sel == Selection::Notes)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Selection::Notes, cx))),
                    )
                    .when(open > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(1.0))
                                .right(px(0.0))
                                .px(px(3.0))
                                .rounded_full()
                                .bg(warn())
                                .text_size(px(9.0))
                                .text_color(on_bubble())
                                .child(open.to_string()),
                        )
                    })
            })
            .child(self.render_view_menu(cx))
            .child(
                icon_btn("open-import", Ic::CloudDownload, "FF Logs から取り込み")
                    .selected(sel == Selection::Import)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Selection::Import, cx))),
            )
            .child(sep())
            .child(self.render_help(cx))
            .into_any_element()
    }

    /// ログの表の、見え方を変えるボタン（表がまだなければ出さない）
    fn log_view_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.shown_log().is_none() {
            return Vec::new();
        }
        let mut out = vec![self.fit_all_button(cx).into_any_element()];
        out.extend(self.show_hp_button(cx).map(IntoElement::into_any_element));
        out.push(self.render_view_menu(cx).into_any_element());
        out
    }

    /// 倒れる見込みの攻撃と、軽減が足りない攻撃の数。1件以上のときだけ出し、押すと次の攻撃へ（順に巡る）
    pub(super) fn attack_alerts(&self, cx: &mut Context<Self>) -> Vec<Button> {
        let board = self.shown_board();
        let (lethal, short) = (board.lethal.len(), board.shortfalls.len());
        // ログでは、もう起きたこと（実際に倒れた人は、列の印で分かる）
        let lethal_tip = match self.shown_log() {
            Some(_) => format!("効いていた軽減では耐えられない計算の攻撃 {lethal}件（押すと順に移動）"),
            None => format!("だれかが倒れる見込みの攻撃 {lethal}件（FF Logs のダメージと最大 HP から計算。押すと順に移動）"),
        };
        let mut out = Vec::new();
        if lethal > 0 {
            out.push(
                Button::new("lethal")
                    .small()
                    .danger()
                    .icon(Ic::Skull)
                    .label(lethal.to_string())
                    .tooltip(lethal_tip)
                    .on_click(cx.listener(|this, _, _, cx| this.jump_to_next_event(true, cx))),
            );
        }
        if short > 0 {
            out.push(
                Button::new("shortfalls")
                    .small()
                    .warning()
                    .icon(Ic::ShieldAlert)
                    .label(short.to_string())
                    .tooltip(format!("軽減が足りない攻撃 {short}件（押すと順に移動）"))
                    .on_click(cx.listener(|this, _, _, cx| this.jump_to_next_event(false, cx))),
            );
        }
        out
    }

    fn fit_all_button(&self, cx: &mut Context<Self>) -> Button {
        let tip = match self.ui.fit_all {
            true => "全員を1画面に（オン）: 押すと元の表示に戻す",
            false => "全員を1画面に（圧縮表示・アイコンのみ）",
        };
        icon_btn("fit-all", Ic::Users, tip).selected(self.ui.fit_all).on_click(cx.listener(|this, _, _, cx| {
            this.ui.fit_all = !this.ui.fit_all;
            this.save_ui(cx);
        }))
    }

    /// HP の判定の表示の切り替え。ログのダメージと最大 HP が分かる攻撃があるときだけ出す
    fn show_hp_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let tip = match self.ui.show_hp {
            true => "HP の判定（倒れる見込み）を隠す",
            false => "HP の判定を出す（FF Logs のダメージと最大 HP から、攻撃のあとに残る HP と倒れる見込みを計算します）",
        };
        let button = icon_btn("show-hp", Ic::Heart, tip).selected(self.ui.show_hp).on_click(cx.listener(|this, _, _, cx| {
            this.ui.show_hp = !this.ui.show_hp;
            this.save_ui(cx);
        }));
        (!self.shown_board().hp.is_empty()).then_some(button)
    }

    /// 新しい版があるときだけ出す。押すとダウンロードのページを開く
    fn render_update(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let rel = self.update_available.clone()?;
        Some(
            Button::new("update-available")
                .small()
                .ghost()
                .icon(Icon::new(Ic::CircleArrowUp).text_color(accent()))
                .label(rel.version.clone())
                .tooltip(format!(
                    "新しい版（{}）があります。押すとダウンロードのページを開きます（今の版: {}）",
                    rel.version,
                    platform::update::CURRENT
                ))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&rel.url))),
        )
    }

    /// 軽減表の名前と、その軽減表の画面の切り替え
    fn render_plan_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tab = |id: &'static str, label: &'static str, tip: &'static str, mode: Mode, cx: &mut Context<Self>| {
            let on = self.mode == mode;
            div()
                .id(id)
                .test_support()
                .px_3()
                .py_0p5()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .when(on, |d| d.bg(accent().opacity(0.22)).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |d| d.text_color(text_dim()).hover(|d| d.text_color(text_main())))
                .child(label)
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
        };
        div().flex().min_w_0().items_center().gap_1().mr_2().child(div().min_w_0().child(self.render_plan_menu(cx))).child(
            div()
                .flex()
                .flex_none()
                .gap_0p5()
                .p_0p5()
                .rounded_lg()
                .bg(bg())
                .child(tab("tab-plan", "軽減表", "だれが、いつ、何を使うかの予定", Mode::Plan, cx))
                .child(tab("tab-review", "振り返り", "この予定と、練習のログで実際に使った軽減を比べる", Mode::Review, cx)),
        )
    }

    /// 右パネルの切り替え。同じボタンをもう一度押すと閉じる（概要に戻る）
    pub(super) fn toggle_panel(&mut self, panel: Selection, cx: &mut Context<Self>) {
        self.selection = if self.selection == panel { Selection::None } else { panel };
        cx.notify();
    }

    /// 最初（時刻がいちばん早い）のリキャスト競合を選んで、そこまでスクロールする。
    fn jump_to_first_conflict(&mut self, cx: &mut Context<Self>) {
        let first = self
            .board
            .conflicts
            .keys()
            .filter_map(|id| self.plan.placement(id))
            .min_by(|a, b| a.time.total_cmp(&b.time))
            .map(|p| (p.id.clone(), p.time));
        if let Some((id, t)) = first {
            self.selection = Selection::Placement(id);
            self.board.scroll_to_time(t);
            cx.notify();
        }
    }

    /// 軽減が足りない攻撃（`lethal` なら倒れる見込みの攻撃）を選んで、そこまでスクロールする。
    /// いま選んでいる攻撃の次へ（最後まで行ったら最初へ）。選んでいる攻撃が、足して一覧から外れていても、その続きから
    fn jump_to_next_event(&mut self, lethal: bool, cx: &mut Context<Self>) {
        let table = self.table();
        let list = if lethal { &table.board.lethal } else { &table.board.shortfalls };
        let time = |id: &str| table.plan.event(id).map(|e| e.time);
        let next = match self.selection.event_id() {
            Some(cur) => match list.iter().position(|id| id == cur) {
                Some(i) => Some((i + 1) % list.len()),
                None => list.iter().position(|id| time(id) >= time(cur)),
            },
            None => None,
        }
        .unwrap_or(0);
        let Some((id, t)) = list.get(next).map(|id| (id.clone(), time(id).unwrap_or(0.0))) else { return };
        self.selection = table.event_selection()(id);
        self.shown_board_mut().scroll_to_time(t);
        cx.notify();
    }

    /// 操作説明（「?」ボタンから開く）
    fn render_help(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let schedule = self.mode == Mode::Schedule;
        Popover::new("help")
            .anchor(Anchor::TopRight)
            .trigger(Button::new("help-btn").small().ghost().icon(Ic::CircleQuestionMark).tooltip("操作のしかた・このアプリについて"))
            .content(move |_, _, _| {
                let row = |icon: Ic, text: &'static str| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(Icon::new(icon).size(px(15.0)).text_color(accent()))
                        .child(div().text_sm().text_color(text_main()).child(text))
                };
                let help = div().flex().flex_col().gap_2().p_1();
                if schedule {
                    return help
                        .child(row(Ic::MousePointerClick, "日付・時刻・メモをクリック → その場で直す"))
                        .child(row(Ic::GripVertical, "出欠をドラッグ → まとめて ○ / △ / ×"))
                        .child(row(Ic::Users, "名前をクリック → その人のこれからの日をまとめて選ぶ"))
                        .child(row(Ic::Undo2, "Ctrl+Z 元に戻す、Ctrl+Y やり直し"))
                        .child(div().h(px(1.0)).my_1().bg(line()))
                        .child(about(view.clone()));
                }
                help.child(row(Ic::MousePointerClick, "メンバーの列の空きをクリック → スキルを置く"))
                    .child(row(Ic::GripVertical, "ドラッグで時刻を移動（攻撃の前後1秒に吸着）"))
                    .child(row(Ic::Keyboard, "↑↓ 1秒、Shift+↑↓ 5秒、Delete 削除"))
                    .child(row(
                        Ic::Swords,
                        "ボスの攻撃をクリック → その時点の軽減、名前や種類の編集（動かすと前後1秒のスキルも一緒に動く）",
                    ))
                    .child(row(Ic::Plus, "攻撃の列の空きをダブルクリック → 攻撃を追加"))
                    .child(row(Ic::ZoomIn, "Ctrl+ホイール 拡大・縮小"))
                    .child(row(Ic::MoveHorizontal, "Shift+ホイール 横スクロール"))
                    .child(row(Ic::Undo2, "Ctrl+Z 元に戻す、Ctrl+Y やり直し"))
                    .child(div().h(px(1.0)).my_1().bg(line()))
                    .child(about(view.clone()))
            })
    }

    /// 表示の切り替え（列の並べ方・名前・絞り込み・ズーム・テーマ）をまとめたポップオーバー。
    /// ツールバーが混んでタイトルが切れないよう、ひとつのボタンに収める。
    pub(super) fn render_view_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let ui = self.ui.clone();
        // 軽減表と結び付いていないログでは、軽減表のメンバーは出さない（押しても表が変わらない）
        let of_plan = self.mode.has_plan() && self.shown_log().is_none_or(|l| l.view.compared);
        let editing = self.mode == Mode::Plan;
        // 列の表示・非表示（ジョブのボタン。押すと切り替え）
        let seats: Vec<(raid_room_core::Member, bool)> =
            self.plan.members.iter().map(|m| (m.clone(), !self.meta.hidden_members.contains(&m.id))).collect();
        Popover::new("view-menu")
            .anchor(Anchor::TopRight)
            .trigger(Button::new("view-menu-btn").small().ghost().icon(Ic::SlidersHorizontal).tooltip("表示"))
            .content(move |_, _, cx| {
                let row = |label: &'static str, control: AnyElement| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(div().text_sm().text_color(text_dim()).child(label))
                        .child(control)
                };
                let mut members = div().flex().flex_wrap().justify_end().gap_0p5().max_w(px(260.0));
                for (m, shown) in &seats {
                    let v = view.clone();
                    let mid = m.id.clone();
                    let icon = view.read(cx).seat_icon(m, 20.0);
                    members = members.child(
                        Button::new(SharedString::from(format!("vis-{}", m.id)))
                            .xsmall()
                            .child(div().when(!*shown, |d| d.opacity(0.25)).child(icon))
                            .ghost()
                            .tooltip(format!("{}: 押すと{}", m.name, if *shown { "隠す" } else { "表示" }))
                            .on_click(move |_, _, cx| v.update(cx, |this, cx| this.toggle_member_visible(&mid, cx))),
                    );
                }
                let v = view.clone();
                let layout = ButtonGroup::new("layout")
                    .small()
                    .child(Button::new("l-skill").label("スキル別").disabled(ui.fit_all).when(!ui.compact, |b| b.primary()))
                    .child(
                        Button::new("l-compact")
                            .label("圧縮")
                            .tooltip("列をスキル専用にせず、その時々で使うスキルだけを詰めて表示")
                            .disabled(ui.fit_all)
                            .when(ui.compact, |b| b.primary()),
                    )
                    .on_click(move |sel: &Vec<usize>, _, cx| {
                        let compact = sel.contains(&1);
                        v.update(cx, |this, cx| {
                            this.ui.compact = compact;
                            this.save_ui(cx);
                        });
                    });
                let v = view.clone();
                let disp = ButtonGroup::new("disp")
                    .small()
                    .child(Button::new("disp-name").label("名前つき").disabled(ui.fit_all).when(!ui.icon_only, |b| b.primary()))
                    .child(Button::new("disp-icon").label("アイコンのみ").disabled(ui.fit_all).when(ui.icon_only, |b| b.primary()))
                    .on_click(move |sel: &Vec<usize>, _, cx| {
                        let icon_only = sel.contains(&1);
                        v.update(cx, |this, cx| {
                            this.ui.icon_only = icon_only;
                            this.save_ui(cx);
                        });
                    });
                let v = view.clone();
                let filter = ButtonGroup::new("filter")
                    .small()
                    .child(Button::new("f-all").label("すべて").when(!ui.mit_only && !ui.no_heal_spells, |b| b.primary()))
                    .child(
                        Button::new("f-abilities")
                            .label("回復魔法なし")
                            .tooltip("メディガなど、リキャストのない回復魔法だけを隠します")
                            .when(!ui.mit_only && ui.no_heal_spells, |b| b.primary()),
                    )
                    .child(Button::new("f-mit").label("軽減のみ").when(ui.mit_only, |b| b.primary()))
                    .on_click(move |sel: &Vec<usize>, _, cx| {
                        let (no_heal_spells, mit_only) = (sel.contains(&1), sel.contains(&2));
                        v.update(cx, |this, cx| {
                            (this.ui.no_heal_spells, this.ui.mit_only) = (no_heal_spells, mit_only);
                            this.save_ui(cx);
                        });
                    });
                let (v1, v2) = (view.clone(), view.clone());
                let zoom = div()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .child(Button::new("zoom-out").small().ghost().icon(Ic::ZoomOut).tooltip("縮小（Ctrl+ホイール）").on_click(
                        move |_, _, cx| {
                            v1.update(cx, |this, cx| {
                                this.set_pps(this.shown_board().pps / 1.25);
                                cx.notify();
                            })
                        },
                    ))
                    .child(Button::new("zoom-in").small().ghost().icon(Ic::ZoomIn).tooltip("拡大（Ctrl+ホイール）").on_click(
                        move |_, _, cx| {
                            v2.update(cx, |this, cx| {
                                this.set_pps(this.shown_board().pps * 1.25);
                                cx.notify();
                            })
                        },
                    ));
                let v = view.clone();
                let theme = ButtonGroup::new("theme")
                    .small()
                    .child(Button::new("t-dark").icon(Ic::Moon).tooltip("ダーク").when(ui.dark, |b| b.primary()))
                    .child(Button::new("t-light").icon(Ic::Sun).tooltip("ライト").when(!ui.dark, |b| b.primary()))
                    .on_click(move |sel: &Vec<usize>, window, cx| {
                        let dark = sel.contains(&0);
                        v.update(cx, |this, cx| this.set_dark(dark, window, cx));
                    });
                div()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .p_1()
                    .min_w(px(300.0))
                    .when(of_plan, |d| d.child(row("表示する列", members.into_any_element())))
                    .child(row(if ui.fit_all { "列の並べ方（全員表示中）" } else { "列の並べ方" }, layout.into_any_element()))
                    .child(row(if ui.fit_all { "スキル（全員表示中）" } else { "スキル" }, disp.into_any_element()))
                    .child(row("表示するスキル", filter.into_any_element()))
                    .child(row("拡大", zoom.into_any_element()))
                    .child(row("テーマ", theme.into_any_element()))
                    .when(editing, |d| {
                        d.child(div().h(px(1.0)).bg(line())).child(
                            div().flex().justify_end().child(
                                Button::new("open-sample")
                                    .xsmall()
                                    .ghost()
                                    .icon(Ic::FilePlus)
                                    .label("見本の軽減表を開く")
                                    .tooltip("見本の軽減表を、この PC だけに追加します")
                                    .on_click({
                                        let v = view.clone();
                                        move |_, _, cx| v.update(cx, |this, cx| this.open_sample(cx))
                                    }),
                            ),
                        )
                    })
            })
    }
}

/// このアプリについて（版・著作権表示・ライセンス）。操作説明の下に出す
fn about(view: Entity<PlannerView>) -> impl IntoElement {
    let small = |text: &'static str| div().text_xs().text_color(text_dim()).child(text);
    div()
        .id("about")
        .test_support()
        .flex()
        .flex_col()
        .gap_1()
        .max_w(px(420.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(text_main()).child("レイドルーム"))
                .child(div().text_xs().text_color(text_dim()).child(platform::update::CURRENT)),
        )
        .child(small("レイドの作戦や予定を、パーティのメンバーと相談する部屋です。今は軽減表と、日程・出欠ができます。"))
        .child(small("FINAL FANTASY XIV の非公式のファンツールです。株式会社スクウェア・エニックスとは関係がなく、商用ではありません。"))
        .child(small("ゲームの名前・スキルの名前やアイコンなど、ゲームの素材の著作権は株式会社スクウェア・エニックスにあります。FINAL FANTASY は株式会社スクウェア・エニックス・ホールディングスの登録商標です。"))
        .child(small("© SQUARE ENIX"))
        .child(small("このアプリのプログラムは MIT ライセンスです。"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .child(
                    Button::new("about-licenses")
                        .xsmall()
                        .ghost()
                        .icon(Ic::FileText)
                        .label("部品のライセンス")
                        .on_click(move |_, _, cx| match platform::write_licenses() {
                            Ok(path) => cx.open_with_system(&path),
                            Err(e) => view.update(cx, |this, cx| {
                                this.status = format!("ライセンスの一覧を開けませんでした: {e}").into();
                                cx.notify();
                            }),
                        }),
                )
                .when_some(platform::update::repo(), |d, repo| {
                    let link = |id: &'static str, label: &'static str, url: String| {
                        Button::new(id)
                            .xsmall()
                            .ghost()
                            .icon(Ic::Link)
                            .label(label)
                            .tooltip(url.clone())
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    };
                    let page = format!("https://github.com/{repo}");
                    d.child(link("about-privacy", "データの扱い", format!("{page}/blob/main/docs/guide/privacy.md")))
                        .child(link("about-repo", "配布ページ", page))
                }),
        )
}
