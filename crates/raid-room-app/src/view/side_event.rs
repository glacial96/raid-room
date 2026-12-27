//! 右パネル: ボスの攻撃（軽減の効き具合、HP の判定、使える軽減）

use super::side::stat;
use super::*;

impl Table<'_> {
    pub(super) fn render_event_detail(&self, id: &str, cx: &mut Context<PlannerView>) -> Option<impl IntoElement> {
        let ev = self.plan.event(id)?;
        // 攻撃の種類（物理・魔法・特殊）はアイコンの切り替え
        let types = [(DamageType::Physical, "物理"), (DamageType::Magic, "魔法"), (DamageType::Unique, "特殊")];
        let mut type_group = ButtonGroup::new("ev-type").small();
        for (t, label) in types {
            type_group = type_group.child(
                Button::new(SharedString::from(format!("ev-type-{label}")))
                    .icon(match t {
                        DamageType::Physical => Ic::Sword,
                        DamageType::Magic => Ic::WandSparkles,
                        _ => Ic::Sparkle,
                    })
                    .label(label)
                    .when(ev.damage_type == t, |b| b.primary()),
            );
        }
        let eid = id.to_string();
        type_group = type_group.on_click(cx.listener(move |this, sel: &Vec<usize>, _, cx| {
            let t = match sel.first() {
                Some(0) => DamageType::Physical,
                Some(1) => DamageType::Magic,
                Some(2) => DamageType::Unique,
                _ => return,
            };
            if let Some(e) = this.plan.event_mut(&eid) {
                e.damage_type = t;
            }
            this.changed(cx);
        }));
        // 「全体」「T強」は文字の切り替え（アイコンでは伝わりにくい）
        let flag = |key: &'static str,
                    label: &'static str,
                    tip: &'static str,
                    on: bool,
                    set: fn(&mut BossEvent, bool),
                    cx: &mut Context<PlannerView>| {
            let eid = id.to_string();
            Button::new(key).small().label(label).tooltip(tip).when(on, |b| b.primary()).when(!on, |b| b.ghost()).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(e) = this.plan.event_mut(&eid) {
                        set(e, !on);
                    }
                    this.changed(cx);
                },
            ))
        };
        let d =
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div().flex().items_center().gap_1().child(self.app.bound_field(&self.app.event_name, cx).flex_1()).child(
                        icon_btn("delete", Ic::Trash, "この攻撃を削除（Delete）")
                            .danger()
                            .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
                    ),
                )
                .child(div().flex().items_center().gap_2().child(type_group).child(div().flex_1()).when(!ev.is_autos(), |d| {
                    d.child(flag("ev-rw", "全体", "全体攻撃（パーティ全体の軽減を見る）", ev.raidwide, |e, v| e.raidwide = v, cx))
                        .child(flag("ev-tb", "T強", "タンク強攻撃（タンクごとの軽減を見る）", ev.tankbuster, |e, v| e.tankbuster = v, cx))
                }))
                .child(self.app.time_row(ev.time, cx));
        let d = self.event_facts(d, ev, cx);
        // この攻撃に使える軽減を、人ごとに並べる（押すと攻撃の1秒前に置く。続けて足せる）。足りているかは見出しの色だけで分ける
        let short = self.board.shortfalls.iter().chain(self.board.lethal.iter()).any(|s| s == id);
        let usable = (ev.raidwide || ev.tankbuster).then(|| self.usable_skills(ev, short, cx)).flatten();
        Some(d.when_some(usable, |d, list| d.child(list)))
    }

    /// 攻撃について分かっていること（ログの値、軽減の効き具合、HP の判定）。編集する表なら、T強を受ける人も選べる
    pub(super) fn event_facts(&self, d: Div, ev: &BossEvent, cx: &mut Context<PlannerView>) -> Div {
        let id = &ev.id;
        let cov = coverage_at(self.plan, self.book, ev.time);
        let chips = |mits: &[String], bars: &[String]| {
            let mut row = div().flex().flex_wrap().gap_1();
            for s in mits.iter().filter_map(|i| self.book.get(i)) {
                row = row.child(self.app.skill_chip(s, false));
            }
            for s in bars.iter().filter_map(|i| self.book.get(i)) {
                row = row.child(self.app.skill_chip(s, true));
            }
            row
        };
        let mut d = d
            // ログから分かったこと（命中人数・最大ダメージ）はアイコンと数字で
            .when(ev.hits.is_some() || ev.max_damage.is_some(), |d| {
                let mut row = div().id("ev-log").flex().items_center().gap_3();
                match ev.hits {
                    Some(0) => row = row.child(div().text_xs().text_color(text_dim()).child("被弾なし")),
                    Some(n) => row = row.child(stat(if n > 1 { Ic::Users } else { Ic::User }, n.to_string(), text_dim())),
                    None => {}
                }
                if let Some(dmg) = ev.max_damage {
                    row = row.child(div().text_xs().text_color(text_dim()).child(format!("最大 {}", raid_room_core::group_digits(dmg))));
                }
                let tip: SharedString = ev.log_summary().unwrap_or_default().into();
                d.child(row.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            })
            .when(!ev.memo.is_empty(), |d| d.child(div().text_xs().text_color(text_dim()).child(ev.memo.clone())));

        if let Some(a) = ev.autos {
            // 軽減率は途中で変わるので出さない。どこに効いているかは、表の帯とスキルを見比べる
            let end = if a.secs >= 1.0 { format!("〜{}　", format_time(ev.end())) } else { String::new() };
            d = d.child(div().id("autos-facts").test_support().child(format!("{end}{}回", a.count)));
            if let Some(takers) = self.plan.takers(ev) {
                let mut row = div().flex().gap_2().child(div().text_color(text_dim()).child("受けた人"));
                for m in takers {
                    row = row.child(div().font_weight(FontWeight::SEMIBOLD).text_color(member_color(m)).child(m.name.clone()));
                }
                d = d.child(row.text_xs());
            }
        } else if ev.tankbuster {
            // タンクごと（自己・単体の軽減を含む）。T強だけの攻撃でタンクが2人以上なら、名前を押して受ける人を選べる
            let tanks: Vec<(String, (String, f32))> =
                self.plan.members.iter().filter(|m| m.is_tank()).map(|m| (m.id.clone(), self.row_name(m))).collect();
            let choosable = self.editable() && !ev.raidwide && tanks.len() > 1;
            let takers: Option<Vec<String>> = self.plan.takers(ev).map(|t| t.iter().map(|m| m.id.clone()).collect());
            if choosable {
                d = d.child(div().text_xs().text_color(text_dim()).child(if takers.is_some() {
                    "受ける人"
                } else {
                    "受ける人は未定（軽減の厚い方で判定）"
                }));
            }
            for (mid, (name, name_w)) in tanks {
                let takes = takers.as_ref().is_some_and(|t| t.contains(&mid));
                let c = member_coverage_at(self.plan, self.book, &mid, ev.time);
                let mut icons = div().flex().flex_wrap().gap_0p5();
                for s in c.mitigations.iter().chain(c.barriers.iter()).filter_map(|i| self.book.get(i)) {
                    icons = icons.child(self.app.skill_icon_tip(format!("tc-{mid}-{}", s.id), s, 20.0));
                }
                d = d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(if choosable {
                            let (eid, tank) = (id.clone(), mid.clone());
                            Button::new(SharedString::from(format!("taker-{mid}")))
                                .small()
                                .label(name)
                                .tooltip(if takes { "受ける人から外す" } else { "この攻撃を受ける人にする" })
                                .when(takes, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.plan.toggle_taker(&eid, &tank);
                                    this.changed(cx);
                                }))
                                .into_any_element()
                        } else {
                            div().w(px(name_w)).font_weight(FontWeight::SEMIBOLD).child(name).into_any_element()
                        })
                        .child(
                            // 受けない人の値は薄く（ボタンは押せるので薄くしない）
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(choosable && takers.is_some() && !takes, |d| d.opacity(0.5))
                                .child(if c.invuln {
                                    div().text_color(good()).font_weight(FontWeight::SEMIBOLD).child("無敵").into_any_element()
                                } else {
                                    coverage_value(ev.damage_type, c.physical, c.magic).into_any_element()
                                })
                                .child(icons),
                        ),
                );
            }
        } else {
            d = d
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Icon::new(Ic::Shield).size(px(14.0)).text_color(text_dim()))
                        .child(coverage_value(ev.damage_type, cov.physical, cov.magic)),
                )
                .when(!cov.mitigations.is_empty() || !cov.barriers.is_empty(), |d| d.child(chips(&cov.mitigations, &cov.barriers)));
        }
        // HP の判定（ログのダメージと最大 HP が分かる攻撃だけ）。危ない人から順に
        let mut rows = self.survival(ev);
        if self.ui.show_hp && !rows.is_empty() {
            let ratio = |s: &raid_room_core::Survival| if s.invuln { f64::INFINITY } else { s.remaining as f64 / s.max_hp as f64 };
            rows.sort_by(|a, b| ratio(a).total_cmp(&ratio(b)));
            let mut list = div().id("hp-rows").flex().flex_col().gap_1();
            for s in &rows {
                let Some(m) = self.plan.member(&s.member_id) else { continue };
                let color = if s.invuln {
                    good()
                } else if s.lethal() {
                    danger()
                } else if s.risky() {
                    warn()
                } else {
                    good()
                };
                let fill = if s.invuln { 1.0 } else { (s.remaining.max(0) as f32 / s.max_hp as f32).clamp(0.0, 1.0) };
                let (name, name_w) = self.row_name(m);
                let tip: SharedString = hp_breakdown(self.book, s).into();
                list = list.child(
                    div()
                        .id(ElementId::Name(format!("hp-{}", s.member_id).into()))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .child(div().w(px(name_w)).font_weight(FontWeight::SEMIBOLD).text_color(member_color(m)).child(name))
                        .child(
                            div()
                                .flex_1()
                                .h(px(8.0))
                                .rounded_full()
                                .bg(line())
                                .child(div().h_full().w(relative(fill)).rounded_full().bg(color)),
                        )
                        .child(
                            div()
                                .w(px(72.0))
                                .flex()
                                .justify_end()
                                .items_center()
                                .gap_1()
                                .text_color(if s.lethal() { danger() } else { text_dim() })
                                .when(s.lethal(), |d| d.child(Icon::new(Ic::Skull).size(px(12.0)).text_color(danger())))
                                .child(if s.invuln { "無敵".to_string() } else { hp_num(s.remaining) }),
                        )
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                );
            }
            d = d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(text_dim())
                            .child(Icon::new(Ic::Heart).size(px(13.0)).text_color(text_dim()))
                            .child(if ev.tankbuster && !ev.raidwide {
                                "受けたあとの HP（受けるタンクごと）"
                            } else {
                                "受けたあとの HP"
                            }),
                    )
                    .child(list),
            );
        }
        d
    }

    /// 攻撃に使える軽減の一覧（docs/specs/usable-skills.md）。使えるものがなければ None
    fn usable_skills(&self, ev: &BossEvent, short: bool, cx: &mut Context<PlannerView>) -> Option<impl IntoElement + use<>> {
        let cands = raid_room_core::candidates(self.plan, self.book, ev);
        if cands.is_empty() {
            return None;
        }
        let mut list = div().flex().flex_col().gap_1p5();
        for member in &self.plan.members {
            let mut chips = div().flex_1().min_w_0().flex().flex_wrap().gap_1();
            let mut any = false;
            for c in cands.iter().filter(|c| c.member_id == member.id) {
                let Some(skill) = self.book.get(&c.skill_id) else { continue };
                any = true;
                let value = raid_room_core::mit_value(skill, ev.damage_type);
                let effect = match skill.kind {
                    Kind::Invuln => "無敵".to_string(),
                    Kind::Mit if value > 0.0 => format!("{value:.0}%"),
                    _ => String::new(),
                };
                let gcd = if skill.gcd { "。GCD を使います" } else { "" };
                let note = skill.note.as_ref().map(|n| format!("\n{n}")).unwrap_or_default();
                let tip: SharedString = format!("押すと {} に置く（効果 {:.0}秒{gcd}）{note}", format_time(c.time), skill.duration).into();
                let (mid, sid, eid) = (c.member_id.clone(), c.skill_id.clone(), ev.id.clone());
                chips = chips.child(
                    self.app
                        .skill_chip(skill, skill.kind == Kind::Barrier)
                        .id(ElementId::Name(format!("cand-{}-{}", c.member_id, c.skill_id).into()))
                        .test_support()
                        .cursor_pointer()
                        .hover(|d| d.bg(surface_hover()))
                        .when(!effect.is_empty(), |d| d.child(div().text_color(text_dim()).child(effect)))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            // 置くと一覧が詰まり、同じ場所に別のスキルが来る。素早い2回目は、それを押したつもりではない
                            if ev.click_count() > 1 {
                                return;
                            }
                            this.plan.add_placement_for(&mid, &sid, &eid);
                            this.changed(cx);
                        })),
                );
            }
            if any {
                list = list.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .w(px(28.0))
                                .flex_none()
                                .pt_0p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(member_color(member))
                                .child(member.name.clone()),
                        )
                        .child(chips),
                );
            }
        }
        let mark = if short { warn() } else { text_dim() };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .when(short, |d| d.p_2().rounded_md().bg(warn().opacity(0.08)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(text_dim())
                        .child(Icon::new(Ic::ShieldPlus).size(px(13.0)).text_color(mark))
                        .child("この攻撃に使える軽減"),
                )
                .child(list),
        )
    }
}

/// HP の数字（マイナスも）を3桁区切りで
pub(super) fn hp_num(v: i64) -> String {
    let s = raid_room_core::group_digits(v.unsigned_abs());
    if v < 0 { format!("−{s}") } else { s }
}

/// HP の判定の一言（吹き出しのツールチップ用）
pub(super) fn hp_summary(name: &str, s: &raid_room_core::Survival) -> String {
    if s.invuln {
        return format!("{name}: 無敵");
    }
    let rest = hp_num(s.remaining);
    match s.needed_mitigation() {
        Some(need) => format!("{name}: 残り {rest}（倒れる見込み。あと {:.0}% の軽減かバリアがあれば耐えられます）", (need * 100.0).ceil()),
        None if s.risky() => format!("{name}: 残り {rest}（耐えられますが、余裕がほとんどありません）"),
        None => format!("{name}: 残り {rest}"),
    }
}

/// HP の判定の内訳（HP バーのツールチップ用）
pub(super) fn hp_breakdown(book: &SkillBook, s: &raid_room_core::Survival) -> String {
    let mut lines = vec![
        format!("最大 HP {}", hp_num(s.max_hp as i64)),
        format!("ダメージ {} → 軽減して {}", hp_num(s.raw as i64), hp_num(s.damage as i64)),
    ];
    if s.barrier > 0 {
        lines.push(format!("バリア {}", hp_num(s.barrier as i64)));
    }
    lines.push(if s.invuln { "無敵".to_string() } else { format!("残り {}", hp_num(s.remaining)) });
    if !s.unknown_barriers.is_empty() {
        let names: Vec<&str> = s.unknown_barriers.iter().filter_map(|i| book.get(i)).map(|k| k.name.as_str()).collect();
        lines.push(format!("量の分からないバリアは数えていません: {}", names.join("、")));
    }
    lines.push("ダメージは FF Logs のログの値。HP は攻撃ごとに満タンから計算しています".into());
    lines.join("\n")
}

/// 攻撃の種類に合わせた軽減率。物理なら物理だけ、魔法なら魔法だけ、分からなければ両方
pub(super) fn coverage_value(t: DamageType, physical: f32, magic: f32) -> impl IntoElement {
    let item = |ty: DamageType, v: f32| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(dmg_icon(ty, 13.0).text_color(type_color(ty)))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(coverage_color(v)).child(format!("{:.0}%", v * 100.0)))
    };
    let mut row = div().flex().items_center().gap_3();
    match t {
        DamageType::Physical => row = row.child(item(DamageType::Physical, physical)),
        DamageType::Magic => row = row.child(item(DamageType::Magic, magic)),
        _ => row = row.child(item(DamageType::Physical, physical)).child(item(DamageType::Magic, magic)),
    }
    row
}
