//! 本体（時間軸、ボスの攻撃、メンバーの列、メモ）

use super::*;
use raid_room_core::Unusable;

impl Table<'_> {
    // ─── 描画: 本体 ───

    /// いま見えている時間の範囲（上下に1画面分の余裕を持たせる）。
    /// 画面外の要素を作らないことで、スクロールやマウス移動を軽くする。
    pub(super) fn visible_range(&self, window: &Window) -> (f32, f32) {
        let view_h = f32::from(window.viewport_size().height);
        let top = -f32::from(self.board.scroll.offset().y);
        let lo = self.board.t0 + (top - view_h) / self.board.pps;
        let hi = self.board.t0 + (top + view_h * 2.0) / self.board.pps;
        (lo, hi)
    }

    pub(super) fn render_body(&self, window: &Window, cx: &mut Context<PlannerView>) -> impl IntoElement {
        let (vis_lo, vis_hi) = self.visible_range(window);
        let end = self.plan.end_time().max(60.0);
        let content_h = self.y_of(end + 40.0);
        let bounds_cell = self.board.body_bounds.clone();
        // 列の幅は、測った幅から決める。窓の大きさが変わったら、新しい幅でもう一度描く
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            if bounds_cell.replace(bounds).size.width != bounds.size.width {
                window.on_next_frame(|window, _| window.refresh());
            }
        };

        let mut content = div()
            .relative()
            .w_full()
            .h(px(content_h))
            .child(canvas(measure, |_, _, _, _| {}).absolute().size_full())
            // 攻撃の列の空きをダブルクリック → 攻撃を追加（攻撃の行はこの上に重なるので、行のクリックとは混ざらない）
            .when(self.editable(), |d| {
                d.child(div().id("event-lane").test_support().absolute().left(px(TIME_W)).top_0().w(px(EVENT_W)).h_full().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count < 2 {
                            return;
                        }
                        let t = (this.shown_board().time_at_window_y(ev.position.y) * 10.0).round() / 10.0;
                        let id = this.plan.add_event("新しい攻撃", t, DamageType::Magic);
                        this.selection = Selection::Event(id);
                        this.changed(cx);
                    }),
                ))
            });

        content = self.paint_grid(content, (vis_lo, vis_hi), end);

        content = self.paint_events(content, (vis_lo, vis_hi), cx);

        content = self.paint_markers(content, (vis_lo, vis_hi), cx);

        // メンバー列（左3列は固定、ここだけ横スクロール）
        let mut members_area = div().absolute().left(px(LEFT_W)).right_0().top_0().h(px(content_h)).overflow_hidden();
        let mut x = -self.h_off();
        for m in self.visible_members() {
            let w = self.column_width(&m.id);
            members_area = members_area.child(self.render_member_column(&m.id, x, w, content_h, (vis_lo, vis_hi), cx));
            x += w;
        }
        content = content.child(members_area);
        content = content.on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
            let d = ev.delta.pixel_delta(window.line_height());
            let (x, y) = (f32::from(d.x), f32::from(d.y));
            if ev.modifiers.control || ev.modifiers.platform {
                // Ctrl+ホイールでズーム（マウス位置の時刻を固定）
                if y != 0.0 {
                    this.zoom_at(if y > 0.0 { 1.15 } else { 1.0 / 1.15 }, ev.position.y);
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            let dx = if ev.modifiers.shift { if x != 0.0 { x } else { y } } else { x };
            if dx != 0.0 && (ev.modifiers.shift || x.abs() > y.abs()) {
                this.set_h_off(this.table().h_off() - dx);
                cx.stop_propagation();
            }
            // 縦スクロールでも描く範囲を更新する
            cx.notify();
        }));

        content = self.paint_hover_guide(content);

        div()
            .id("body")
            .flex_1()
            .w_full()
            .bg(bg())
            .overflow_y_scroll()
            .track_scroll(&self.board.scroll)
            .child(content)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.shown_board_mut().hover_t = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.drag.is_none() {
                    let t = (this.shown_board().time_at_window_y(ev.position.y) * 10.0).round() / 10.0;
                    if this.shown_board().hover_t != Some(t) {
                        this.shown_board_mut().hover_t = Some(t);
                        cx.notify();
                    }
                    return;
                }
                let Some(drag) = &this.drag else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.drop_drag(cx);
                    return;
                }
                let dy = f32::from(ev.position.y) - drag.start_y;
                if dy.abs() < 3.0 && !drag.moved {
                    return;
                }
                let new_t = this.snap(drag.start_time + dy / this.board.pps);
                let id = drag.id.clone();
                if let Some(d) = this.drag.as_mut() {
                    d.moved = true;
                }
                if let Some(p) = this.plan.placement_mut(&id)
                    && p.time != new_t
                {
                    p.time = new_t;
                    this.refresh();
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.drop_drag(cx)))
    }

    /// 軽減率の欄（全体攻撃は全体軽減、タンク強攻撃はタンクごと）。
    /// 軽減率は行の代表 `ev` のもの。HP の判定は、行にまとまった攻撃 `group` のうち、いちばん危ないもの
    pub(super) fn render_coverage_pill(&self, ev: &BossEvent, group: &[&BossEvent], tank_only: bool, y: f32) -> impl IntoElement {
        let pct = |v: f32| format!("{:.0}%", v * 100.0);
        let mut pill = div()
            .id(ElementId::Name(format!("cov-{}", ev.id).into()))
            .absolute()
            .left(px(TIME_W + EVENT_W + 2.0))
            .top(px(y - 9.0))
            .h(px(18.0))
            .max_w(px(COV_W - 6.0))
            .px_1p5()
            .flex()
            .items_center()
            .gap_1()
            .rounded_full()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .overflow_hidden();
        let mut tip = Vec::new();
        let (value, barrier) = if tank_only {
            // 受けるタンクごと（分からなければタンク全員）に、自己軽減・単体軽減も含めて表示
            let takers = self.plan.takers(ev).unwrap_or_else(|| self.plan.members.iter().filter(|m| m.is_tank()).collect());
            let mut barrier = false;
            for (i, m) in takers.into_iter().enumerate() {
                let c = member_coverage_at(self.plan, self.book, &m.id, ev.time);
                barrier |= !c.barriers.is_empty();
                let v = if c.invuln { 1.0 } else { c.for_type(ev.damage_type) };
                let value = if c.invuln { "無敵".to_string() } else { pct(v) };
                tip.push(format!("{}: {value}", m.name));
                if i > 0 {
                    pill = pill.child(div().w(px(2.0)));
                }
                pill = pill.child(self.app.seat_icon(m, 14.0)).child(div().text_color(coverage_color(v)).child(value));
            }
            (raid_room_core::event_coverage(self.plan, self.book, ev).0, barrier)
        } else {
            let cov = coverage_at(self.plan, self.book, ev.time);
            let types: &[DamageType] = match ev.damage_type {
                DamageType::Physical => &[DamageType::Physical],
                DamageType::Magic => &[DamageType::Magic],
                _ => &[DamageType::Physical, DamageType::Magic],
            };
            for t in types {
                let v = cov.for_type(*t);
                tip.push(format!("{}: {}", t.label(), pct(v)));
                // 種類が1つなら行の先頭のアイコンで分かるので、ピルには数字だけ
                if types.len() > 1 {
                    pill = pill.child(dmg_icon(*t, 11.0).text_color(coverage_color(v)));
                }
                pill = pill.child(div().text_color(coverage_color(v)).child(pct(v)));
            }
            (cov.for_type(ev.damage_type), !cov.barriers.is_empty())
        };
        let crowded = tip.len() > 1;
        let risk = self.board.most_at_risk(group);
        if barrier {
            tip.push("バリアあり".into());
            // タンクの値が2つ並ぶ欄には両方の印が入りきらないので、HP の判定の印を優先する
            if !(tank_only && risk.is_some()) {
                pill = pill.child(Icon::new(Ic::ShieldPlus).size(px(11.0)).text_color(accent()));
            }
        }
        // 予定の軽減率は、画面の数字（%）で見て、実際より高いときだけ添える
        if let Some(p) = self.log.and_then(|l| l.planned.get(&ev.id)).map(|p| p.coverage).filter(|p| *p > value && pct(*p) != pct(value)) {
            tip.push(format!("予定: {}", pct(p)));
            // 値が2つ並ぶ行には入りきらないので、ツールチップだけに出す
            if !crowded {
                pill = pill.child(div().text_color(warn()).font_weight(FontWeight::NORMAL).child(format!("予定{}", pct(p))));
            }
        }
        // HP の判定: 倒れる見込みならドクロ、余裕がなければハート（どちらでもなければ何も足さない）
        let mut bg = coverage_color(value);
        if let Some((e, s)) = risk {
            let mut name = self.plan.member(&s.member_id).map(|m| m.name.clone()).unwrap_or_default();
            if e.id != ev.id {
                name = format!("{} {} {name}", raid_room_core::format_time(e.time), e.name);
            }
            let color = if s.lethal() { danger() } else { warn() };
            tip.push(super::side_event::hp_summary(&name, s));
            pill = pill.child(Icon::new(if s.lethal() { Ic::Skull } else { Ic::Heart }).size(px(11.0)).text_color(color));
            if s.lethal() {
                bg = danger();
            }
        }
        let tip = tip.join("\n");
        pill.bg(bg.opacity(0.12)).tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
    }

    pub(super) fn render_member_column(
        &self,
        member_id: &str,
        x: f32,
        w: f32,
        h: f32,
        (vis_lo, vis_hi): (f32, f32),
        cx: &mut Context<PlannerView>,
    ) -> impl IntoElement {
        let member = self.plan.member(member_id).cloned().expect("member");
        let color = member_color(&member);
        let lanes = self.board.lanes.get(member_id).cloned().unwrap_or_default();
        let mid = member_id.to_string();
        let lane_w = self.lane_w();
        let icon_only = self.icon_only();
        // 「全員」で列がアイコンより狭くなったときだけ、チップを列に収まる大きさに縮める
        // （詰め方は chip_h() のままなので、縮めたチップどうしが重なることはない）
        let chip_h = if icon_only { self.chip_h().min(lane_w - 2.0) } else { self.chip_h() };

        let mut col = div()
            .absolute()
            .left(px(x))
            .top_0()
            .w(px(w))
            .h(px(h))
            .child(div().absolute().left(px(2.0)).top_0().w(px(w - 4.0)).h_full().bg(if self.is_me(&member) {
                my_column(color)
            } else {
                column()
            }))
            .when(self.editable(), |d| {
                d.cursor_crosshair().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        let t = this.snap(this.board.time_at_window_y(ev.position.y));
                        this.selection = Selection::Slot { member_id: mid.clone(), time: t };
                        this.focus.focus(window, cx);
                        cx.notify();
                    }),
                )
            });
        // 倒れていた間は、スキルの後ろに帯を敷く
        col = self.paint_downs(col, member_id, w);

        // 選択中の空き枠
        if let Selection::Slot { member_id: sel, time } = &self.app.selection
            && sel == member_id
        {
            col = col.child(
                div()
                    .absolute()
                    .left(px(COL_PAD))
                    .top(px(self.y_of(*time) - 1.0))
                    .w(px(w - COL_PAD * 2.0))
                    .h(px(chip_h))
                    .flex()
                    .items_center()
                    .border_1()
                    .border_dashed()
                    .border_color(accent())
                    .bg(accent().opacity(0.1))
                    .rounded_md()
                    .text_xs()
                    .text_color(accent())
                    .px_1()
                    .whitespace_nowrap()
                    .child(format!("＋ {}", format_time(*time))),
            );
        }

        let selected = match &self.app.selection {
            Selection::Placement(id) | Selection::LogUse(id) => Some(id.clone()),
            // 照合の一覧で押した行の軽減
            Selection::Import => self.app.review_log.as_ref().and_then(|l| l.pointed.as_ref()?.1.clone()),
            _ => None,
        };

        for p in self.plan.placements.iter().filter(|p| p.member_id == member_id) {
            let Some(skill) = self.book.get(&p.skill_id) else { continue };
            if p.time > vis_hi || p.time + skill.recast.max(skill.duration) < vis_lo {
                continue;
            }
            let Some(skill_lane) = lanes.iter().position(|l| l == &p.skill_id) else { continue };
            let lane = if self.compact() { self.board.packed.get(&p.id).copied().unwrap_or(0) } else { skill_lane };
            let lx = COL_PAD + lane as f32 * lane_w + 1.0;
            let y = self.y_of(p.time);
            let conflict = self.board.conflicts.get(&p.id);
            let slip = self.slip_of(&p.id);
            let is_sel = selected.as_deref() == Some(p.id.as_str());
            // 名前つき表示では、チップと帯を列の幅いっぱいにする（列の空白を埋め、時間の帯を読みやすく）
            let band_w = if icon_only { chip_h } else { lane_w - 8.0 };
            let look = ChipLook { lx, y, band_w, chip_h, color, icon_only, is_sel, conflict, slip };
            col = self.paint_placement(col, p, skill, look, cx);
        }
        col = self.paint_unused(col, member_id, &lanes, (vis_lo, vis_hi), cx);
        col.children(self.render_memos(member_id, w, (vis_lo, vis_hi), cx))
    }

    /// 置いたスキル1つ（効果時間の帯・リキャストの線・チップ・競合の残り秒数）
    fn paint_placement(
        &self,
        mut col: Div,
        p: &raid_room_core::Placement,
        skill: &Skill,
        look: ChipLook<'_>,
        cx: &mut Context<PlannerView>,
    ) -> Div {
        let ChipLook { lx, y, band_w, chip_h, color, icon_only, is_sel, conflict, slip } = look;

        // 効果時間（帯）
        let dur_h = (skill.duration * self.board.pps).max(chip_h);
        if skill.duration > 0.0 {
            col = col.child(div().absolute().left(px(lx)).top(px(y)).w(px(band_w)).h(px(dur_h)).rounded_md().bg(color.opacity(
                match (is_sel, theme::is_dark()) {
                    (true, _) => 0.34,
                    (false, true) => 0.24,
                    (false, false) => 0.16,
                },
            )));
        }
        // リキャスト（効果時間の後ろに細い線）
        // 圧縮表示では他のスキルと重なるので、選択中と競合中だけ表示
        let show_recast = !self.compact() || is_sel || conflict.is_some();
        if show_recast && skill.recast > skill.duration && !skill.gcd {
            let start = y + dur_h;
            col = col.child(
                div()
                    .absolute()
                    .left(px(lx + band_w / 2.0 - 0.5))
                    .top(px(start))
                    .w(px(1.0))
                    .h(px((y + skill.recast * self.board.pps - start).max(0.0)))
                    .bg(if conflict.is_some() { danger().opacity(0.7) } else { color.opacity(0.22) }),
            );
        }
        // チップ
        let pid = p.id.clone();
        let start_time = p.time;
        let (select, editable) = (self.placement_selection(), self.editable());
        let ring = if is_sel {
            Some(accent())
        } else if conflict.is_some() {
            Some(danger())
        } else {
            slip.map(|_| warn())
        };
        let mut chip = div()
            .id(ElementId::Name(format!("chip-{}", p.id).into()))
            .absolute()
            .left(px(lx))
            .top(px(y))
            .h(px(chip_h))
            .flex()
            .items_center()
            .rounded_md()
            .overflow_hidden()
            .map(|d| if self.editable() { d.cursor_grab() } else { d.cursor_pointer() })
            .shadow_sm()
            .when_some(ring, |d, c| d.border_2().border_color(c));
        // 名前つき表示では、チップの帯に正式名称を出す（1行に全部収まるときだけ。途中で切れた名前は出さない）
        chip = chip.w(px(band_w)).bg(color).child(self.app.icon(skill, chip_h));
        let name_in_chip = !icon_only && skill.name.chars().count() as f32 * 10.5 <= band_w - chip_h - 6.0;
        if name_in_chip {
            {
                chip = chip.gap_1().text_size(px(10.0)).text_color(on_bubble()).whitespace_nowrap().child(skill.name.clone());
            }
        }
        // 圧縮表示では列が誰のどのスキルか決まっていないので、帯の中に名前が全部収まるときだけ名前を出す
        // （途中で切れた名前は略称と同じになるので出さない）
        if self.compact() && !icon_only && !name_in_chip {
            const FONT: f32 = 10.0;
            const LINE: f32 = 12.0;
            let per_line = ((band_w - 6.0) / (FONT + 0.5)).floor().max(0.0) as usize;
            let lines = ((dur_h - chip_h - 2.0) / LINE).floor().max(0.0) as usize;
            if skill.name.chars().count() <= per_line * lines {
                col = col.child(
                    div()
                        .absolute()
                        .left(px(lx + 3.0))
                        .top(px(y + chip_h + 1.0))
                        .w(px(band_w - 6.0))
                        .text_size(px(FONT))
                        .line_height(px(LINE))
                        .text_color(text_main())
                        .child(skill.name.clone()),
                );
            }
        }
        chip = chip
            .tooltip({
                let mut tip = format!("{}　{}\n{}", skill.name, format_time(p.time), skill_summary(skill));
                if let Some(why) = conflict {
                    tip.push_str(&format!("\n{}", self.unusable_text(why)));
                }
                if let Some(s) = slip {
                    tip.push_str(&format!("\n{}", super::log_marks::slip_text(&s.kind)));
                }
                move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.selection = select(pid.clone());
                    if editable {
                        this.drag = Some(Drag { id: pid.clone(), start_y: f32::from(ev.position.y), start_time, moved: false });
                    }
                    this.focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        col = col.child(chip);
        // チップの下の短い文字（リキャストの残り、先に使うスキル、予定より早い・遅い）
        let below = match (conflict, slip) {
            (Some(Unusable::Recasting(at)), _) => Some((format!("{}{:.0}秒", if icon_only { "" } else { "あと" }, at - p.time), danger())),
            (Some(Unusable::NeedsFirst(first)), _) => {
                col = col.children(self.book.get(&first.skill).map(|s| {
                    div()
                        .absolute()
                        .left(px(lx))
                        .top(px(y + chip_h + 2.0))
                        .flex()
                        .items_center()
                        .px(px(2.0))
                        .rounded_sm()
                        .bg(danger())
                        .text_size(px(10.0))
                        .text_color(on_bubble())
                        .whitespace_nowrap()
                        .when(!icon_only, |d| d.gap_0p5().child("先に"))
                        .child(self.app.icon(s, 12.0))
                }));
                None
            }
            (None, Some(s)) => super::log_marks::slip_label(&s.kind, icon_only).map(|text| (text, warn())),
            (None, None) => None,
        };
        if let Some((text, color)) = below {
            col = col.child(
                div()
                    .absolute()
                    .left(px(lx))
                    .top(px(y + chip_h + 2.0))
                    .px(px(if icon_only { 2.0 } else { 4.0 }))
                    .rounded_sm()
                    .bg(color)
                    .text_size(px(10.0))
                    .text_color(if slip.is_some() { on_warn() } else { on_bubble() })
                    .whitespace_nowrap()
                    .child(text),
            );
        }
        col
    }

    /// メンバー列の右端のメモ欄（その人へのメモと、その人のスキルへのコメント）
    pub(super) fn render_memos(
        &self,
        member_id: &str,
        w: f32,
        (vis_lo, vis_hi): (f32, f32),
        cx: &mut Context<PlannerView>,
    ) -> Vec<AnyElement> {
        let mut items: Vec<(f32, &raid_room_core::Comment, Selection)> = Vec::new();
        // 返信は返信先のカードに数だけ出す
        for c in self.plan.comments.iter().filter(|c| c.reply_to.is_none()) {
            match &c.target {
                CommentTarget::Member { member, time } if member == member_id => {
                    items.push((*time, c, Selection::Slot { member_id: member.clone(), time: *time }));
                }
                CommentTarget::Placement(pid) => {
                    if let Some(p) = self.plan.placement(pid).filter(|p| p.member_id == member_id) {
                        items.push((p.time, c, Selection::Placement(pid.clone())));
                    }
                }
                _ => {}
            }
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let memo_w = self.memo_w();
        let x = w - COL_PAD - memo_w;
        let show = self.memo_text();
        let mut last_bottom = f32::MIN;
        let mut out = Vec::new();
        for (i, (t, c, sel)) in items.into_iter().enumerate() {
            let replies = self.plan.replies_to(&c.id).count();
            // 本文は折り返して3行まで（1行にだいたい全角10文字）
            let per_line = ((memo_w - 12.0) / 12.0).floor().max(1.0) as usize;
            let preview = self.plan.comment_preview(c);
            let lines = if show { preview.chars().count().div_ceil(per_line).clamp(1, 3) } else { 1 };
            let h = if show { lines as f32 * 14.0 + 4.0 } else { 16.0 };
            // 近いメモは下にずらして重ならないようにする
            let y = self.y_of(t).max(last_bottom + 2.0);
            last_bottom = y + h;
            if t < vis_lo || t > vis_hi {
                continue;
            }
            let is_sel = self.app.selection == sel;
            let mut tip = format!("{}  {}", format_time(t), c.line());
            for r in self.plan.replies_to(&c.id) {
                tip.push_str(&format!("\n  ↳ {}", r.line()));
            }
            let card = div()
                .id(ElementId::Name(format!("memo-{member_id}-{i}").into()))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(memo_w - 2.0))
                .h(px(h))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.selection = sel.clone();
                        this.focus.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            let card = if show {
                card.px_1()
                    .py_0p5()
                    .rounded_md()
                    .border_l_2()
                    .border_color(warn())
                    .bg(warn().opacity(if is_sel { 0.32 } else { 0.14 }))
                    .text_xs()
                    .line_height(px(14.0))
                    .text_color(text_main())
                    .overflow_hidden()
                    .flex()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(preview))
                    // 消されたコメントなら、最初の返信はもう出ている
                    .when(replies > usize::from(c.is_removed()), |d| {
                        d.child(div().flex_none().text_color(warn()).child(format!("↳{replies}")))
                    })
            } else {
                // 本文を出さないときは、コメントのアイコンだけ（ホバーで本文）
                card.flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .when(is_sel, |d| d.bg(warn().opacity(0.25)))
                    .child(svg().path("icons/message-circle.svg").size(px(13.0)).text_color(warn()))
            };
            out.push(card.into_any_element());
        }
        out
    }
}

/// チップの描き方（`paint_placement` に渡す）
#[derive(Clone, Copy)]
struct ChipLook<'a> {
    /// 左端と上端（列の中の位置）
    lx: f32,
    y: f32,
    /// 帯とチップの幅、チップの高さ
    band_w: f32,
    chip_h: f32,
    /// メンバーの色
    color: Hsla,
    icon_only: bool,
    is_sel: bool,
    /// リキャストが間に合わないとき、使えるようになる時刻
    conflict: Option<&'a Unusable>,
    /// 予定とのずれ（ログを映した表だけ）
    slip: Option<&'a raid_room_core::Slip>,
}
