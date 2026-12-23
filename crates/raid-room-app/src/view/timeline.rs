//! 時間軸の本体の描画のうち、メンバーの列以外（目盛り・フェーズ・ボスの攻撃・印・マウス位置のガイド）。
//! `body.rs` の `render_body` から、1つずつ `content` に描き足す形で呼ぶ。

use super::*;

impl PlannerView {
    /// 時間の目盛りと、フェーズの区切り
    pub(super) fn paint_grid(&self, mut content: Div, (vis_lo, vis_hi): (f32, f32), end: f32) -> Div {
        // 10秒ごとの目盛り（線は薄く、1分ごとに少し濃く）
        let mut t = (self.t0 / 10.0).ceil() * 10.0;
        t = t.max((vis_lo / 10.0).floor() * 10.0);
        while t <= (end + 40.0).min(vis_hi) {
            let major = (t as i32) % 60 == 0;
            content = content.child(
                div()
                    .absolute()
                    .left(px(TIME_W - 8.0))
                    .top(px(self.y_of(t)))
                    .right_0()
                    .h(px(1.0))
                    .bg(if major { grid_major() } else { grid() }),
            );
            // フェーズの印は時刻の右に出すので、時刻は常に出す（上端で切れるものと、マウス位置の吹き出しに重なるものは除く）
            let y = self.y_of(t);
            let under_bubble = self.hover_t.is_some_and(|h| (y - (self.y_of(h) - 11.0)).abs() < 16.0);
            if (self.pps * 10.0 >= 24.0 || major) && y >= 8.0 && !under_bubble {
                content = content.child(
                    div()
                        .absolute()
                        .left(px(8.0))
                        .top(px(self.y_of(t) - 7.0))
                        .w(px(TIME_W - 12.0))
                        .flex()
                        .flex_col()
                        .text_xs()
                        .child(div().text_color(if major { text_main() } else { text_dim() }).child(format_time(t)))
                        .when_some(self.time_label(t).1, |d, rel| {
                            d.child(
                                div()
                                    .text_color(text_faint())
                                    .text_size(px(10.0))
                                    .child(rel.split(' ').nth(1).unwrap_or("").to_string()),
                            )
                        }),
                );
            }
            t += 10.0;
        }

        // フェーズの区切り（細い線＋ラベル）
        for ph in &self.plan.phases {
            if ph.start <= self.t0 {
                continue;
            }
            let y = self.y_of(ph.start);
            content = content
                .child(div().absolute().left_0().right_0().top(px(y)).h(px(1.0)).bg(accent().opacity(0.45)))
                .child(
                    div()
                        .absolute()
                        .left(px(46.0))
                        .top(px(y - 9.0))
                        .px_1p5()
                        .h(px(18.0))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(accent())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(on_bubble())
                        .child(ph.name.clone()),
                );
        }
        content
    }

    /// ボスの攻撃の行（左の攻撃の列と軽減率の列。近い攻撃はまとめる）
    pub(super) fn paint_events(&self, mut content: Div, (vis_lo, vis_hi): (f32, f32), cx: &mut Context<Self>) -> Div {
        let visible = |t: f32| t >= vis_lo && t <= vis_hi;
        // ボスの攻撃: 全体攻撃とタンク強攻撃だけ横線を引く
        let selected_event = match &self.selection {
            Selection::Event(id) => Some(id.clone()),
            _ => None,
        };
        for ev in self.plan.events.iter().filter(|e| (e.raidwide || e.tankbuster) && visible(e.time)) {
            content = content.child(
                div()
                    .absolute()
                    .left(px(TIME_W))
                    .top(px(self.y_of(ev.time)))
                    .right_0()
                    .h(px(1.0))
                    .bg(type_color(ev.damage_type).opacity(0.22)),
            );
        }
        let gap_sec = 16.0 / self.pps;
        let mut groups: Vec<Vec<&BossEvent>> = Vec::new();
        // 同じ名前の大技（全体・T強）の直後に来る、小さな同名の攻撃はその行にまとめる（同じ名前の行を繰り返さない）
        const FOLD_SEC: f32 = 8.0;
        for ev in &self.plan.events {
            let strong = ev.raidwide || ev.tankbuster;
            // ギミックなどの小さな行どうしは、間隔を広めにとってまとめる（詰まって読めなくならないように）
            let weak_gap = 30.0 / self.pps;
            match groups.last_mut() {
                Some(g) if ev.time - g[0].time < gap_sec => g.push(ev),
                Some(g) if !strong && ev.time - g[0].time < weak_gap && g.iter().all(|e| !(e.raidwide || e.tankbuster)) => g.push(ev),
                Some(g)
                    if !strong
                        && ev.time - g[0].time < FOLD_SEC
                        && g.iter().any(|e| (e.raidwide || e.tankbuster) && e.name == ev.name) =>
                {
                    g.push(ev)
                }
                _ => groups.push(vec![ev]),
            }
        }
        let starts: Vec<f32> = groups.iter().map(|g| g[0].time).collect();
        for (gi, group) in groups.into_iter().enumerate().filter(|(_, g)| visible(g[0].time)) {
            let y = self.y_of(group[0].time);
            let room = starts.get(gi + 1).map_or(f32::MAX, |t| self.y_of(*t) - y);
            // 代表: 全体攻撃/タンク強攻撃を優先
            let lead = *group.iter().find(|e| e.raidwide || e.tankbuster).unwrap_or(&group[0]);
            let any_tb = group.iter().any(|e| e.tankbuster);
            let any_rw = group.iter().any(|e| e.raidwide);
            let strong = any_tb || any_rw;
            let color = type_color(lead.damage_type);
            let mut names: Vec<&str> = Vec::new();
            for e in &group {
                if !names.contains(&e.name.as_str()) {
                    names.push(&e.name);
                }
            }
            // 行には代表の名前だけを出し、ほかは「+N」に（名前を途中で切らない）
            let label = lead.name.clone();
            let others = names.iter().filter(|n| **n != lead.name).count();
            let selected = group.iter().any(|e| selected_event.as_deref() == Some(e.id.as_str()));
            let n_comments: usize = group
                .iter()
                .map(|e| self.plan.comments_for(&CommentTarget::Event(e.id.clone())).count())
                .sum();
            let tag = |text: &'static str, c: Hsla| {
                div()
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .bg(c.opacity(0.16))
                    .text_color(c)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text)
            };
            // クリックで選択（まとまっている場合は順に切り替え）
            let ids: Vec<String> = group.iter().map(|e| e.id.clone()).collect();
            content = content.child(
                div()
                    .id(ElementId::Name(format!("ev-{}", lead.id).into()))
                    .absolute()
                    .left(px(TIME_W))
                    .top(px(y - 8.0))
                    .h(px(16.0))
                    .max_w(px(EVENT_W - 6.0))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .rounded_md()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_xs()
                    .cursor_pointer()
                    .bg(if selected { surface_hover() } else { bg() })
                    .hover(|d| d.bg(surface_hover()))
                    .when(matches!(lead.damage_type, DamageType::Physical | DamageType::Magic), |d| {
                        d.child(dmg_icon(lead.damage_type, 11.0).text_color(color.opacity(if strong { 1.0 } else { 0.5 })))
                    })
                    .when(any_tb, |d| d.child(tag("T強", danger())))
                    .when(any_rw, |d| d.child(tag("全体", color)))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(if strong { text_main() } else { text_faint() })
                            .when(strong, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(label),
                    )
                    .when(others > 0, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .rounded_full()
                                .bg(surface_hover())
                                .text_color(text_dim())
                                .child(format!("+{others}")),
                        )
                    })
                    .when(n_comments > 0, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .text_color(warn())
                                .child(svg().path("icons/message-circle.svg").size(px(11.0)).text_color(warn()))
                                .child(n_comments.to_string()),
                        )
                    })
                    .tooltip({
                        let tip = group
                            .iter()
                            .map(|e| format!("{}  {}（{}）", format_time(e.time), e.name, e.damage_type.label()))
                            .collect::<Vec<_>>()
                            .join("\n");
                        move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            let next = match &this.selection {
                                Selection::Event(cur) => ids
                                    .iter()
                                    .position(|i| i == cur)
                                    .map(|p| ids[(p + 1) % ids.len()].clone())
                                    .unwrap_or_else(|| ids[0].clone()),
                                _ => ids[0].clone(),
                            };
                            this.selection = Selection::Event(next);
                            this.focus.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
            if strong {
                content = content.child(self.render_coverage_pill(lead, any_tb && !any_rw, y));
            }
            // コメントがあれば、余白のある限り本文を表示（「コメントを表に表示」がオンのとき）
            if n_comments > 0 && room >= 30.0 && self.ui.show_notes {
                let all: Vec<_> = group
                    .iter()
                    .flat_map(|e| self.plan.comments_for(&CommentTarget::Event(e.id.clone())).filter(|c| c.reply_to.is_none()).cloned().collect::<Vec<_>>())
                    .collect();
                // 次の攻撃までの余白に入るだけの行数（1行 14px）
                let lines = (((room - 12.0) / 14.0).floor() as usize).clamp(1, 3);
                let text = all.iter().map(|c| c.body.clone()).collect::<Vec<_>>().join(" / ");
                content = content.child(
                    div()
                        .absolute()
                        .left(px(TIME_W + 18.0))
                        .top(px(y + 9.0))
                        .w(px(EVENT_W + COV_W - 24.0))
                        .max_h(px(lines as f32 * 14.0))
                        .text_xs()
                        .line_height(px(14.0))
                        .text_color(warn())
                        .overflow_hidden()
                        .child(text),
                );
            }
        }
        content
    }

    /// 時刻へのコメントの印と、攻撃がまだないプランの最初の一歩
    pub(super) fn paint_markers(&self, mut content: Div, (vis_lo, vis_hi): (f32, f32), cx: &mut Context<Self>) -> Div {
        let visible = |t: f32| t >= vis_lo && t <= vis_hi;
        // 時刻コメント（シートで足したものなど）: 時間の欄に印。攻撃の行と重ならなければ、攻撃の列に本文を1行（F5）
        let event_ys: Vec<f32> = self.plan.events.iter().map(|e| self.y_of(e.time)).collect();
        for c in &self.plan.comments {
            if let CommentTarget::Time(t) = c.target
                && visible(t)
                && c.reply_to.is_none()
            {
                let y = self.y_of(t);
                let replies = self.plan.comments.iter().filter(|r| r.reply_to.as_deref() == Some(c.id.as_str())).count();
                let mut tip = format!("{}  {}", format_time(t), c.body);
                if !c.author.is_empty() {
                    tip = format!("{tip}\n— {}", c.author);
                }
                if replies > 0 {
                    tip = format!("{tip}\n返信 {replies} 件");
                }
                let free = !event_ys.iter().any(|ey| (ey - y).abs() < 16.0);
                let mut mark = div()
                    .id(SharedString::from(format!("time-comment-{}", c.id)))
                    .test_support()
                    .absolute()
                    .left(px(TIME_W - 18.0))
                    .top(px(y - 7.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(warn())
                    .child(svg().path("icons/message-circle.svg").flex_none().size(px(12.0)).text_color(warn()))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
                if free && self.ui.show_notes {
                    mark = mark.w(px(EVENT_W + COV_W)).child(div().min_w_0().pl(px(4.0)).truncate().child(c.body.clone()));
                }
                content = content.child(mark);
            }
        }

        // 攻撃がまだ1つもないプラン（目盛りより上に描く）: 攻撃の列に最初の一歩を出す（取り込むか、ダブルクリックで足すか）
        if self.plan.events.is_empty() {
            content = content.child(
                div()
                    .absolute()
                    .left(px(TIME_W))
                    .top(px(self.y_of(15.0)))
                    .w(px(EVENT_W + COV_W - 16.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .p_4()
                    .rounded_lg()
                    .bg(surface())
                    .child(
                        Button::new("empty-import")
                            .primary()
                            .icon(Ic::CloudDownload)
                            .label("FF Logs から取り込む")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selection = Selection::Import;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .text_color(text_dim())
                            .child(Icon::new(Ic::MousePointerClick).size(px(14.0)).text_color(accent()))
                            .child("または、この列をダブルクリックして攻撃を追加"),
                    ),
            );
        }
        content
    }

    /// マウス位置のガイド（時刻の吹き出しと、その時点の全体軽減）
    pub(super) fn paint_hover_guide(&self, mut content: Div) -> Div {
        // マウス位置のガイド
        if let Some(t) = self.hover_t {
            let y = self.y_of(t);
            let (abs, rel) = self.time_label(t);
            let cov = coverage_at(&self.plan, &self.book, t);
            let bubble_box = || {
                div()
                    .absolute()
                    .h(px(18.0))
                    .px_1p5()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .bg(bubble())
                    .shadow_sm()
                    .text_xs()
                    .text_color(on_bubble())
                    .whitespace_nowrap()
            };
            content = content
                .child(div().absolute().left_0().right_0().top(px(y)).h(px(1.0)).bg(accent().opacity(0.6)))
                // 時刻は左の時刻欄に
                .child(bubble_box().left(px(4.0)).top(px(y - 20.0)).child(match rel {
                    Some(r) => format!("{abs}（{r}）"),
                    None => abs,
                }));
            // その時点の全体軽減は軽減率の列に（攻撃名やチップに重ならないように。近くに攻撃の軽減率があるときは出さない）
            let near_pill = self
                .plan
                .events
                .iter()
                .any(|e| (e.raidwide || e.tankbuster) && (self.y_of(e.time) - (y - 11.0)).abs() < 22.0);
            if !near_pill {
                content = content.child(
                    bubble_box()
                        .left(px(TIME_W + EVENT_W + 2.0))
                        .top(px(y - 20.0))
                        .child(dmg_icon(DamageType::Physical, 11.0).text_color(on_bubble()))
                        .child(format!("{:.0}%", cov.physical * 100.0))
                        .child(dmg_icon(DamageType::Magic, 11.0).text_color(on_bubble()))
                        .child(format!("{:.0}%", cov.magic * 100.0)),
                );
            }
        }
        content
    }
}
