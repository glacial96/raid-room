use super::*;

#[test]
fn comparing_with_a_log_finds_missing_late_and_extra_uses() {
    let mut plan = Plan::default();
    plan.members.push(Member::with_job("m1", "MT", "PLD"));
    plan.add_placement("m1", "rampart", 20.0); // 21秒に使った → 予定どおり
    plan.add_placement("m1", "rampart", 120.0); // 126秒に使った → 6秒遅い
    let missed = plan.add_placement("m1", "reprisal", 60.0); // 使っていない
    let mut log = Plan::default();
    log.members.push(Member::with_job("x7", "キャラ", "PLD"));
    log.add_placement("x7", "rampart", 21.0);
    log.add_placement("x7", "rampart", 126.0);
    log.add_placement("x7", "pld_sheltron", 90.0); // 予定にない
    let r = compare_with_log(&plan, &log);
    assert!(r.unmatched_members.is_empty());
    assert_eq!(r.until, Some(126.0));
    let d = r.deviations;
    let kinds: Vec<_> = d.iter().map(|x| (x.skill_id.as_str(), x.kind.clone())).collect();
    assert_eq!(
        kinds,
        vec![("reprisal", DeviationKind::Missing), ("pld_sheltron", DeviationKind::Extra), ("rampart", DeviationKind::Late(6.0)),]
    );
    assert_eq!(d[0].placement_id.as_deref(), Some(missed.as_str()));
    assert!(d.iter().all(|x| x.member_id == "m1"), "メンバーはプランの ID で返す");
    // ログの後（全滅した後）の予定は未使用にしない
    let mut short_log = log.clone();
    short_log.placements.retain(|p| p.time < 50.0);
    let r = compare_with_log(&plan, &short_log);
    assert_eq!(r.until, Some(21.0));
    assert!(r.deviations.is_empty(), "21秒より後の予定は数えない: {:?}", r.deviations);
    // ジョブが合わないメンバーは「照合できなかった」に出す
    plan.members[0].job = "WAR".into();
    let r = compare_with_log(&plan, &log);
    assert_eq!(r.unmatched_members, vec!["m1".to_string()]);
}

#[test]
fn candidates_offer_usable_skills_not_already_active() {
    use crate::plan::BossEvent;
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.members.push(Member::with_job("m2", "H1", "WHM"));
    p.events.push(BossEvent {
        id: "e1".into(),
        time: 20.0,
        name: "全体".into(),
        damage_type: DamageType::Magic,
        raidwide: true,
        tankbuster: false,
        memo: String::new(),
        hits: None,
        max_damage: None,
        party_damage: None,
        tank_damage: None,
        takers: Vec::new(),
        autos: None,
        logged: None,
    });
    let ev = p.events[0].clone();
    let ids = |p: &Plan| candidates(p, &book, &ev).into_iter().map(|c| c.skill_id).collect::<Vec<_>>();
    let all = ids(&p);
    assert!(all.contains(&"reprisal".to_string()));
    assert!(!all.contains(&"rampart".to_string()), "自己軽減は全体攻撃の候補にしない");
    assert!(candidates(&p, &book, &ev).iter().all(|c| c.time == 19.0));
    // 置いたら候補から消える
    p.add_placement("m1", "reprisal", 19.0);
    assert!(!ids(&p).contains(&"reprisal".to_string()));
    // リキャスト中なら出さない（直前に別の時刻で使っている）
    let mut q = p.clone();
    q.placements.clear();
    q.add_placement("m1", "reprisal", 5.0);
    assert!(!ids(&q).contains(&"reprisal".to_string()));
}

#[test]
fn replacing_events_moves_assignments_with_their_attack() {
    use crate::plan::BossEvent;
    let book = SkillBook::bundled();
    let ev = |id: &str, name: &str, time: f32| BossEvent {
        id: id.into(),
        time,
        name: name.into(),
        damage_type: DamageType::Magic,
        raidwide: true,
        tankbuster: false,
        memo: String::new(),
        hits: None,
        max_damage: None,
        party_damage: None,
        tank_damage: None,
        takers: Vec::new(),
        autos: None,
        logged: None,
    };
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.events.push(ev("e1", "全体A", 20.0));
    p.events.push(ev("e2", "全体B", 60.0));
    p.events.iter_mut().for_each(|e| e.mark_logged());
    let a = p.add_placement("m1", "reprisal", 18.0); // 全体A の2秒前
    let b = p.add_placement("m1", "rampart", 59.0); // 全体B の1秒前
    // 取り直したログ: 全体A は2秒遅く、全体B はなくなった
    let mut new = Plan::default();
    new.events.push(ev("x1", "全体A", 22.0));
    let done = replace_events(&mut p, &book, new);
    assert_eq!(done, Replaced { moved: 1, orphaned: 1, ..Default::default() });
    assert_eq!(p.placement(&a).unwrap().time, 20.0, "ずれ（-2秒）を保って動く");
    assert_eq!(p.placement(&b).unwrap().time, 61.0, "攻撃が消えた割り当ては、近くの攻撃と同じだけ動く");
    assert_eq!(p.events.len(), 1);
    assert_eq!(p.events[0].id, "e1", "ID を引き継ぐ");
}

/// 差し替えたあとに同じログと照合して、ずれが出ないこと（U13）
#[test]
fn replaced_attacks_line_up_with_the_same_log() {
    let book = SkillBook::bundled();
    let plan_of = |attacks: &[(&str, f32)], phase: f32, uses: &[f32]| {
        let mut p = plan_with("PLD");
        for (name, t) in attacks {
            let id = p.add_event(name, *t, DamageType::Magic);
            p.event_mut(&id).unwrap().raidwide = true;
        }
        p.events.iter_mut().for_each(|e| e.mark_logged());
        p.phases = vec![
            crate::plan::Phase { id: "a".into(), name: "P1".into(), start: 0.0, logged: None },
            crate::plan::Phase { id: "b".into(), name: "P2".into(), start: phase, logged: None },
        ];
        for t in uses {
            p.add_placement("m1", "reprisal", *t);
        }
        p
    };
    // 差し替えるログでは、「波」が1回多く（12秒）、P2 が 9秒遅く始まり、その前の「終わり」はなくなった
    let mut p = plan_of(&[("波", 15.0), ("終わり", 90.0), ("嵐", 110.0), ("嵐", 113.0)], 100.0, &[14.0, 89.0, 109.0, 180.0]);
    let wave = p.events[0].id.clone();
    let log = plan_of(&[("波", 12.0), ("波", 15.2), ("嵐", 119.0), ("嵐", 122.0)], 109.0, &[14.2, 118.0, 189.0]);
    let orphaned = replace_events(&mut p, &book, log.clone()).orphaned;
    assert_eq!(p.event(&wave).unwrap().time, 15.2, "増えた攻撃ではなく、時刻の近い方が同じ攻撃");
    assert_eq!(orphaned, 1, "「終わり」を受けていたもの");
    let r = compare_with_log(&p, &log);
    let off: Vec<_> = r.deviations.iter().filter(|d| d.kind != DeviationKind::Missing).collect();
    assert!(off.is_empty(), "{off:?}");
    assert_eq!(r.deviations.len(), 1, "「終わり」に使っていたものだけが未使用");
}

/// 回復は、予定に置いたものだけを照合する。予定より多く使った分は、回復魔法なら数えず、アビリティなら数える
#[test]
fn only_planned_heals_are_compared() {
    let book = SkillBook::bundled();
    let plan_at = |uses: &[(&str, f32)]| {
        let mut p = plan_with("WHM");
        p.add_event("全体攻撃", 20.0, DamageType::Magic);
        p.add_event("全体攻撃2", 90.0, DamageType::Magic);
        for (id, t) in uses {
            p.add_placement("m1", id, *t);
        }
        p
    };
    let plan = plan_at(&[("whm_medica3", 21.0), ("whm_cure3", 60.0), ("whm_asylum", 15.0), ("whm_benediction", 70.0)]);
    let log = plan_at(&[
        ("whm_medica3", 21.5),
        ("whm_medica3", 40.0),
        ("whm_rapture", 24.0),
        ("whm_asylum", 15.0),
        ("whm_tetragrammaton", 30.0),
        ("whm_asylum", 50.0),
        ("whm_aquaveil", 55.0),
    ]);
    let r = compare_with_log(&plan, &log).without_extra_heals(&plan, &book);
    let got: Vec<_> = r.deviations.iter().map(|d| (d.skill_id.as_str(), d.kind.clone())).collect();
    assert_eq!(
        got,
        [
            ("whm_asylum", DeviationKind::Extra),
            ("whm_aquaveil", DeviationKind::Extra),
            ("whm_cure3", DeviationKind::Missing),
            ("whm_benediction", DeviationKind::Missing),
        ]
    );
}

/// 同じ回数だけ続く攻撃は、全部が少し早くても、1つずつずれて結ばない（ずれて結ぶと、最後の攻撃とコメントが消える）
#[test]
fn repeated_attacks_are_matched_in_order() {
    let book = SkillBook::bundled();
    let plan_at = |times: [f32; 3]| {
        let mut p = plan_with("PLD");
        for t in times {
            p.add_event("連撃", t, DamageType::Magic);
        }
        p.events.iter_mut().for_each(|e| e.mark_logged());
        p.add_placement("m1", "reprisal", times[0] - 1.0);
        p
    };
    let mut p = plan_at([12.0, 15.0, 18.0]);
    let last = p.events[2].id.clone();
    p.add_comment(crate::plan::CommentTarget::Event(last.clone()), "MT", "ここで無敵");
    let log = plan_at([10.0, 13.0, 16.0]);
    assert!(compare_with_log(&p, &log).deviations.is_empty());
    // コメントを付けた攻撃は、ログになくても残す
    let mut gone = p.clone();
    let mut short = log.clone();
    short.events.iter_mut().for_each(|e| e.name = "別の攻撃".into());
    assert_eq!(replace_events(&mut gone, &book, short), Replaced { kept: 1, orphaned: 1, ..Default::default() });
    assert_eq!(replace_events(&mut p, &book, log), Replaced { moved: 1, ..Default::default() });
    assert_eq!(p.event(&last).unwrap().time, 16.0);
}

/// フェーズの始まりが大きくずれても、そのフェーズの攻撃を全部結ぶ（前のフェーズのずれに引っぱられない）
#[test]
fn a_late_phase_keeps_all_its_attacks() {
    let book = SkillBook::bundled();
    let plan_at = |late: f32| {
        let mut p = plan_with("PLD");
        p.phases = vec![
            crate::plan::Phase { id: "a".into(), name: "P1".into(), start: 0.0, logged: None },
            crate::plan::Phase { id: "b".into(), name: "P2".into(), start: 100.0 + late, logged: None },
        ];
        for i in 0..5 {
            p.add_event(&format!("前{i}"), 10.0 + 15.0 * i as f32, DamageType::Magic);
        }
        for i in 0..4 {
            p.add_event(&format!("後{i}"), 105.0 + 15.0 * i as f32 + late, DamageType::Magic);
        }
        p
    };
    for late in [-9.0, 7.0, 9.0] {
        let mut p = plan_at(0.0);
        let last = p.events[8].id.clone();
        p.add_comment(crate::plan::CommentTarget::Event(last.clone()), "MT", "ここで無敵");
        assert_eq!(replace_events(&mut p, &book, plan_at(late)).lost_comments, 0, "{late}秒");
        assert_eq!(p.event(&last).unwrap().time, 150.0 + late);
    }
}

/// 同じ攻撃がフェーズの境目をまたいで続いても、隣と結ばない
#[test]
fn repeats_across_a_phase_change_keep_their_partners() {
    let plan_at = |late: f32| {
        let mut p = plan_with("PLD");
        p.phases = vec![
            crate::plan::Phase { id: "a".into(), name: "P1".into(), start: 0.0, logged: None },
            crate::plan::Phase { id: "b".into(), name: "P2".into(), start: 98.0 + late, logged: None },
        ];
        for i in 0..8 {
            p.add_event("波", 80.0 + 5.0 * i as f32 + if i < 4 { 0.0 } else { late }, DamageType::Magic);
        }
        p
    };
    for late in [4.0, 5.0, 7.0] {
        let mut p = plan_at(0.0);
        let ids: Vec<_> = p.events.iter().map(|e| e.id.clone()).collect();
        let log = plan_at(late);
        replace_events(&mut p, &SkillBook::bundled(), log.clone());
        for (id, e) in ids.iter().zip(&log.events) {
            assert_eq!(p.event(id).map(|e| e.time), Some(e.time), "{late}秒");
        }
    }
}

/// 7秒おきに続く攻撃がログで1回多くても、時刻の近いものどうしを結ぶ（先に来たものが隣の相手を取らない）
#[test]
fn an_extra_repeat_does_not_shift_the_others() {
    let plan_at = |times: &[f32]| {
        let mut p = plan_with("PLD");
        times.iter().for_each(|t| {
            p.add_event("波", *t, DamageType::Magic);
        });
        p
    };
    let mut p = plan_at(&[27.0, 34.0]);
    let last = p.events[1].id.clone();
    replace_events(&mut p, &SkillBook::bundled(), plan_at(&[21.5, 28.5, 35.5]));
    assert_eq!(p.event(&last).unwrap().time, 35.5);
}

#[test]
fn replacing_events_anchors_to_the_attack_the_skill_was_placed_for() {
    use crate::plan::BossEvent;
    let book = SkillBook::bundled();
    let ev = |id: &str, name: &str, time: f32, rw: bool| BossEvent {
        id: id.into(),
        time,
        name: name.into(),
        damage_type: DamageType::Magic,
        raidwide: rw,
        tankbuster: false,
        memo: String::new(),
        hits: None,
        max_damage: None,
        party_damage: None,
        tank_damage: None,
        takers: Vec::new(),
        autos: None,
        logged: None,
    };
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.events.push(ev("e1", "小技", 30.0, false));
    p.events.push(ev("e2", "全体", 45.0, true));
    // 小技の1秒前に置いた、効果20秒のスキル（効果中に全体攻撃も来る）
    let id = p.add_placement("m1", "rampart", 29.0);
    let mut new = Plan::default();
    new.events.push(ev("x1", "小技", 31.0, false));
    new.events.push(ev("x2", "全体", 49.0, true));
    replace_events(&mut p, &book, new);
    assert_eq!(p.placement(&id).unwrap().time, 30.0, "合わせて置いた小技（+1秒）に付いて動く");
}

#[test]
fn shortfalls_find_weak_raidwides_and_busters() {
    use crate::plan::BossEvent;
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    let ev = |id: &str, time: f32, rw: bool, tb: bool| BossEvent {
        id: id.into(),
        time,
        name: id.into(),
        damage_type: DamageType::Magic,
        raidwide: rw,
        tankbuster: tb,
        memo: String::new(),
        hits: None,
        max_damage: None,
        party_damage: None,
        tank_damage: None,
        takers: Vec::new(),
        autos: None,
        logged: None,
    };
    p.events.push(ev("rw", 20.0, true, false));
    p.events.push(ev("tb", 60.0, false, true));
    p.events.push(ev("small", 80.0, false, false));
    let ids = |p: &Plan| shortfalls(p, &book).iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&p), vec!["rw", "tb"], "小さな攻撃は対象外");
    p.add_placement("m1", "rampart", 58.0); // ランパート 20%（自己）→ T強は足りる
    p.add_placement("m1", "reprisal", 18.0); // リプライザル 10% → 全体はまだ足りない
    assert_eq!(ids(&p), vec!["rw"]);
    p.add_placement("m1", "pld_divine_veil", 19.0); // バリアがあれば足りるとみなす
    assert!(ids(&p).is_empty());
}

#[test]
fn survival_counts_mitigation_barriers_and_invulns() {
    use crate::plan::BossEvent;
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    let mut mt = Member::with_job("m1", "MT", "PLD");
    mt.max_hp = Some(200_000);
    let mut h1 = Member::with_job("m2", "H1", "SCH");
    h1.max_hp = Some(100_000);
    p.members.push(mt);
    p.members.push(h1);
    p.members.push(Member::with_job("m3", "H2", "WHM")); // HP はログにない → 同じロールの H1 の値
    p.members.push(Member::with_job("m4", "D1", "")); // 空き枠 → 判定しない
    let ev = |id: &str, time: f32, rw: bool, tb: bool, dmg: Option<u64>| BossEvent {
        id: id.into(),
        time,
        name: id.into(),
        damage_type: DamageType::Magic,
        raidwide: rw,
        tankbuster: tb,
        memo: String::new(),
        hits: None,
        max_damage: dmg,
        party_damage: None,
        tank_damage: None,
        takers: Vec::new(),
        autos: None,
        logged: None,
    };
    p.events.push(ev("rw", 20.0, true, false, Some(120_000)));
    p.events.push(ev("tb", 60.0, false, true, Some(300_000)));
    p.events.push(ev("manual", 80.0, true, false, None));
    let get = |p: &Plan, id: &str| survival(p, &book, p.event(id).unwrap());
    let rw = get(&p, "rw");
    assert_eq!(rw.len(), 3, "空き枠は出さない");
    let h2 = rw.iter().find(|s| s.member_id == "m3").unwrap();
    assert_eq!(h2.max_hp, 100_000);
    assert!(h2.lethal());
    assert_eq!(lethal_events(&p, &book).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["rw", "tb"]);
    assert!(get(&p, "manual").is_empty(), "ダメージの分からない攻撃は判定しない");
    // タンク以外・タンクのダメージがログで分かれば、そちらを使う
    p.event_mut("rw").unwrap().party_damage = Some(90_000);
    p.event_mut("rw").unwrap().tank_damage = Some(250_000);
    let rw = get(&p, "rw");
    assert!(!rw.iter().find(|s| s.member_id == "m3").unwrap().lethal());
    assert!(rw.iter().find(|s| s.member_id == "m1").unwrap().lethal());
    p.event_mut("rw").unwrap().party_damage = None;
    p.event_mut("rw").unwrap().tank_damage = None;
    // ギミックで決まる一撃（9,999,999）は判定しない
    p.event_mut("tb").unwrap().max_damage = Some(SCRIPTED_DAMAGE);
    assert!(get(&p, "tb").is_empty());
    p.event_mut("tb").unwrap().max_damage = Some(300_000);

    // リプライザル 10%: 108,000 → まだ 100,000 を超える。必要な軽減は約 7.4%
    p.add_placement("m1", "reprisal", 18.0);
    let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
    assert_eq!(h2.damage, 108_000);
    let need = h2.needed_mitigation().unwrap();
    assert!((need - 0.0741).abs() < 0.001, "{need}");
    // ディヴァインヴェール（スキル定義の目安: 最大 HP の 10%）で生き残るが、余裕がない
    p.add_placement("m1", "pld_divine_veil", 19.0);
    let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
    assert_eq!(h2.barrier, 10_000);
    assert_eq!(h2.remaining, 2_000);
    assert!(!h2.lethal() && h2.risky());
    // ログで測ったバリアの量が優先
    p.barriers.insert("pld_divine_veil".into(), 30_000);
    let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
    assert_eq!(h2.remaining, 22_000);
    assert!(!h2.risky());
    // 量の分からないバリアは数えず、名前を返す
    p.add_placement("m2", "sch_succor", 15.0);
    let h2 = get(&p, "rw").into_iter().find(|s| s.member_id == "m3").unwrap();
    assert_eq!(h2.unknown_barriers, vec!["sch_succor".to_string()]);

    // 最大 HP が増える効果（スリル・オブ・バトル +20%）
    let mut war = p.clone();
    war.members[0].job = "WAR".into();
    war.add_placement("m1", "war_thrill", 55.0);
    let tb = get(&war, "tb");
    assert_eq!(tb[0].max_hp, 240_000);
    // T強はタンクだけ。無敵なら死なない
    let tb = get(&p, "tb");
    assert_eq!(tb.len(), 1);
    assert!(tb[0].lethal());
    p.add_placement("m1", "pld_hallowed", 58.0);
    assert!(!get(&p, "tb")[0].lethal());
    assert!(lethal_events(&p, &book).is_empty());
}

#[test]
fn replacing_events_takes_max_hp_and_barriers_from_the_log() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member::with_job("t1", "MT", "PLD"));
    p.add_member(Some(crate::plan::SlotRole::Dps));
    let mut log = Plan::default();
    let mut a = Member::with_job("x1", "MT", "PLD");
    a.max_hp = Some(230_000);
    let mut b = Member::with_job("x2", "D1", "NIN");
    b.max_hp = Some(150_000);
    log.members = vec![a, b];
    log.barriers.insert("pld_divine_veil".into(), 25_000);
    replace_events(&mut p, &book, log);
    assert_eq!(p.members[0].max_hp, Some(230_000));
    assert_eq!(p.members[1].max_hp, Some(150_000), "ロールだけの枠も、結べた人の HP");
    assert_eq!(p.barriers.get("pld_divine_veil"), Some(&25_000));
}

#[test]
fn tank_limit_break_counts_as_party_mitigation() {
    let book = SkillBook::bundled();
    let mut p = plan_with("DRK");
    assert!(book.for_job("DRK").iter().any(|s| s.id == "drk_lb3" && s.name == "ダークフォース"));
    assert!(!book.for_job("PLD").iter().any(|s| s.id == "drk_lb3"), "LB3 はジョブごと");
    p.add_placement("m1", "drk_lb3", 10.0);
    assert!((coverage_at(&p, &book, 15.0).magic - 0.8).abs() < 1e-4);
    assert_eq!(coverage_at(&p, &book, 18.7).magic, 0.0, "8秒（と効果が付くまでの遅れ）で切れる");
    // リキャストの判定はしない（ゲージ次第なので続けて置いても競合にしない）
    p.add_placement("m1", "drk_lb3", 12.0);
    assert!(conflicts(&p, &book).is_empty());
}

fn plan_with(job: &str) -> Plan {
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "A", job));
    p.members.push(Member::with_job("m2", "B", job));
    p
}

#[test]
fn simple_recast() {
    let book = SkillBook::bundled();
    let mut p = plan_with("GNB");
    p.add_placement("m1", "reprisal", 10.0);
    let bad = p.add_placement("m1", "reprisal", 50.0);
    p.add_placement("m1", "reprisal", 75.0); // 10+60=70 以降なのでOK…ではなく、50が不成立扱いなので 70 以降でOK
    let c = conflicts(&p, &book);
    assert_eq!(c, vec![Conflict { placement_id: bad, why: Unusable::Recasting(70.0) }]);
}

#[test]
fn members_are_independent() {
    let book = SkillBook::bundled();
    let mut p = plan_with("GNB");
    p.add_placement("m1", "reprisal", 10.0);
    p.add_placement("m2", "reprisal", 20.0);
    assert!(conflicts(&p, &book).is_empty());
}

#[test]
fn charges() {
    let book = SkillBook::bundled();
    let mut p = plan_with("DRK");
    // オブレーション: 60秒 2チャージ
    p.add_placement("m1", "drk_oblation", 0.0);
    p.add_placement("m1", "drk_oblation", 5.0);
    let bad = p.add_placement("m1", "drk_oblation", 30.0);
    p.add_placement("m1", "drk_oblation", 60.0); // 1チャージ戻る
    let c = conflicts(&p, &book);
    assert_eq!(c, vec![Conflict { placement_id: bad, why: Unusable::Recasting(60.0) }]);
}

#[test]
fn shared_group() {
    let book = SkillBook::bundled();
    let mut p = plan_with("WAR");
    // 原初の血気と原初の猛りはリキャスト共有
    p.add_placement("m1", "war_bloodwhetting", 0.0);
    let bad = p.add_placement("m1", "war_nascent_flash", 10.0);
    let c = conflicts(&p, &book);
    assert_eq!(c, vec![Conflict { placement_id: bad, why: Unusable::Recasting(25.0) }]);
}

#[test]
fn availability_checks() {
    let book = SkillBook::bundled();
    let mut p = plan_with("GNB");
    p.add_placement("m1", "reprisal", 100.0);
    assert_eq!(availability(&p, &book, "m1", "reprisal", 120.0, None), Availability::Recasting { ready_at: 160.0 });
    assert_eq!(availability(&p, &book, "m1", "reprisal", 60.0, None), Availability::BreaksLater { later_use: 100.0 });
    assert!(matches!(availability(&p, &book, "m1", "reprisal", 30.0, None), Availability::Ready { .. }));
    assert!(matches!(availability(&p, &book, "m2", "reprisal", 120.0, None), Availability::Ready { .. }));
}

#[test]
fn coverage_stacks_multiplicatively_and_dedupes() {
    let book = SkillBook::bundled();
    let mut p = plan_with("GNB");
    p.add_placement("m1", "reprisal", 0.0);
    p.add_placement("m2", "reprisal", 0.0); // 重複は無効
    p.add_placement("m1", "gnb_heart_of_light", 0.0);
    let c = coverage_at(&p, &book, 5.0);
    assert!((c.physical - (1.0 - 0.9 * 0.95)).abs() < 1e-4);
    assert!((c.magic - (1.0 - 0.9 * 0.9)).abs() < 1e-4);
    assert_eq!(c.mitigations.len(), 2);
    // 効果時間外
    let c2 = coverage_at(&p, &book, 20.0);
    assert_eq!(c2.mitigations.len(), 0);
}

/// ブルワークは、ブロックの分の 20% を本人だけに、物理にも魔法にも数える
#[test]
fn bulwark_counts_as_twenty_percent() {
    let book = SkillBook::bundled();
    let mut p = plan_with("PLD");
    p.add_placement("m1", "pld_bulwark", 0.0);
    let c = member_coverage_at(&p, &book, "m1", 5.0);
    assert!((c.physical - 0.2).abs() < 1e-4 && (c.magic - 0.2).abs() < 1e-4);
    assert_eq!(member_coverage_at(&p, &book, "m2", 5.0).physical, 0.0, "本人だけ");
    assert_eq!(coverage_at(&p, &book, 5.0).physical, 0.0, "全体の軽減には入らない");
    p.add_placement("m1", "pld_sheltron", 4.0);
    let c = member_coverage_at(&p, &book, "m1", 5.0);
    assert!((c.physical - (1.0 - 0.8 * 0.85)).abs() < 1e-4, "ほかの軽減とは掛け合わせる");
}

#[test]
fn member_coverage_includes_self_and_targeted() {
    let book = SkillBook::bundled();
    let mut p = plan_with("GNB");
    p.add_placement("m1", "rampart", 0.0); // m1 自己 20%
    let cor = p.add_placement("m2", "gnb_corundum", 0.0); // m2 → m1 に単体 15%
    p.placement_mut(&cor).unwrap().target = Some("m1".into());
    p.add_placement("m2", "gnb_camouflage", 0.0); // m2 自己（m1 には効かない）
    p.add_placement("m2", "reprisal", 0.0); // 全体 10%
    let c = member_coverage_at(&p, &book, "m1", 3.0);
    let expect = 1.0 - 0.8 * 0.85 * 0.9;
    assert!((c.physical - expect).abs() < 1e-4, "{}", c.physical);
    let c2 = member_coverage_at(&p, &book, "m2", 3.0);
    assert!((c2.physical - (1.0 - 0.9 * 0.9)).abs() < 1e-4);
    p.add_placement("m1", "gnb_superbolide", 2.0);
    assert!(member_coverage_at(&p, &book, "m1", 3.0).invuln);
}

/// ジョブが決まっていない枠は、ログの同じロールの人と照合する
#[test]
fn compare_matches_undecided_slots_by_role() {
    let mut plan = Plan::default();
    plan.add_member(Some(crate::plan::SlotRole::Caster));
    plan.add_member(Some(crate::plan::SlotRole::Dps));
    plan.add_member(None);
    let mut log = Plan::default();
    log.members.push(Member::with_job("a1", "x", "RDM"));
    log.members.push(Member::with_job("a2", "y", "DRG"));
    let r = compare_with_log(&plan, &log);
    // キャスターの枠は赤魔、DPS の枠は竜騎士と結ばれる。空き枠は結ばない
    assert_eq!(r.unmatched_members, vec![plan.members[2].id.clone()]);
}

fn boss(plan: &mut Plan, name: &str, time: f32) {
    plan.add_event(name, time, DamageType::Magic);
}

/// 後半のフェーズが丸ごと4秒遅れたログでも、攻撃に合わせて使っていれば予定どおり
#[test]
fn a_later_phase_is_not_a_late_use() {
    let mut plan = Plan::default();
    plan.members.push(Member::with_job("m1", "MT", "PLD"));
    let mut log = plan.clone();
    for i in 0..6 {
        boss(&mut plan, &format!("前半{i}"), 10.0 + 10.0 * i as f32);
        boss(&mut log, &format!("前半{i}"), 10.0 + 10.0 * i as f32);
        boss(&mut plan, &format!("後半{i}"), 110.0 + 10.0 * i as f32);
        boss(&mut log, &format!("後半{i}"), 114.0 + 10.0 * i as f32);
    }
    plan.add_placement("m1", "reprisal", 19.0);
    plan.add_placement("m1", "reprisal", 129.0);
    plan.add_placement("m1", "rampart", 139.0);
    log.add_placement("m1", "reprisal", 19.0);
    log.add_placement("m1", "reprisal", 133.0); // 4秒遅れた攻撃に合わせた → 予定どおり
    log.add_placement("m1", "rampart", 148.0); // 攻撃に対しても5秒遅い
    let r = compare_with_log(&plan, &log);
    assert_eq!(r.deviations.len(), 1, "{:?}", r.deviations);
    assert_eq!(r.deviations[0].skill_id, "rampart");
    assert_eq!(r.deviations[0].kind, DeviationKind::Late(5.0));
}

#[test]
fn habits_count_misses_over_pulls() {
    let mut plan = Plan::default();
    plan.members.push(Member::with_job("m1", "MT", "PLD"));
    boss(&mut plan, "全体", 30.0);
    boss(&mut plan, "最後", 200.0);
    let early = plan.add_placement("m1", "reprisal", 29.0);
    let deep = plan.add_placement("m1", "rampart", 199.0);
    // 使った時刻（None なら使わない）と、ログの終わりを決めて1回ぶんを作る
    let pull = |reprisal: Option<f32>, end: f32| {
        let mut log = Plan { members: plan.members.clone(), ..Default::default() };
        boss(&mut log, "全体", 30.0);
        boss(&mut log, "おわり", end);
        if let Some(t) = reprisal {
            log.add_placement("m1", "reprisal", t);
        }
        Pull { plan: log, ..Default::default() }
    };
    let mut dead = pull(None, 60.0);
    dead.downs.push(Down { member_id: "m1".into(), from: 20.0, to: Some(50.0) });
    let pulls = [pull(None, 60.0), pull(Some(35.0), 60.0), pull(Some(29.5), 210.0), dead, pull(Some(29.0), 20.0)];
    let summary = summarize_practice(&plan, &pulls);
    assert_eq!((summary.pulls, summary.deepest), (5, Some(210.0)));
    assert!(summary.unmatched_members.is_empty());
    let h = summary.habits;
    // 200秒まで進んだのは1回だけ。1回の未使用は「よくずれる」に入れない
    assert_eq!(h.iter().map(|h| h.placement_id.clone()).collect::<Vec<_>>(), vec![early]);
    assert!(!h.iter().any(|h| h.placement_id == deep));
    assert_eq!((h[0].reached, h[0].missing, h[0].late.len(), h[0].down), (4, 1, 1, 1));
    assert_eq!(h[0].off(), 2);
}

#[test]
fn suggests_moving_the_plan_only_when_it_still_covers_the_attack() {
    let book = SkillBook::bundled();
    let mut plan = Plan::default();
    plan.members.push(Member::with_job("m1", "MT", "PLD"));
    boss(&mut plan, "全体", 30.0);
    plan.events[0].raidwide = true;
    let id = plan.add_placement("m1", "reprisal", 20.0);
    let habit = |early: Vec<f32>, late: Vec<f32>, missing: usize, reached: usize| Habit {
        placement_id: id.clone(),
        member_id: "m1".into(),
        skill_id: "reprisal".into(),
        time: 20.0,
        reached,
        missing,
        early,
        late,
        down: 0,
    };
    let times = |plan: &Plan, h: Habit| suggest_times(plan, &book, &[h]).into_iter().map(|r| (r.time, r.on_time)).collect::<Vec<_>>();
    // 5回中4回が5秒ほど遅い。25秒なら30秒の攻撃にまだ間に合う
    assert_eq!(times(&plan, habit(vec![], vec![5.0, 4.5, 5.5, 5.0], 0, 5)), [(25.0, 4)]);
    // 遅れて攻撃の後になっている・ばらばら・ほとんど使っていないときは、予定のほうを動かさない
    assert!(times(&plan, habit(vec![], vec![12.0, 12.0, 12.0], 0, 3)).is_empty());
    assert!(times(&plan, habit(vec![9.0, 4.0], vec![3.0, 8.0], 0, 4)).is_empty());
    assert!(times(&plan, habit(vec![], vec![5.0, 5.0], 4, 6)).is_empty());
    // 動かすと次の使用のリキャストが間に合わなくなる
    let recast = book.get("reprisal").unwrap().recast;
    plan.add_placement("m1", "reprisal", 20.0 + recast);
    assert!(times(&plan, habit(vec![], vec![5.0; 5], 0, 5)).is_empty());
}

#[test]
fn practice_days_compare_with_the_day_before() {
    const DAY: f64 = 86_400_000.0;
    let mut plan = Plan::default();
    plan.members.push(Member::with_job("m1", "MT", "PLD"));
    let ids: Vec<String> = [10.0, 70.0, 130.0, 190.0].iter().map(|t| plan.add_placement("m1", "rampart", *t)).collect();
    let counts = |v: [(usize, usize); 4]| -> Vec<PlacementCount> {
        ids.iter().zip(v).map(|(id, (off, reached))| PlacementCount { placement_id: id.clone(), off, reached }).collect()
    };
    let day = |report: &str, start_ms: f64, pulls: usize, v| PracticeDay { report: report.into(), start_ms, pulls, counts: counts(v) };

    let mut days = Vec::new();
    record_practice(&mut days, day("b", 3.0 * DAY, 10, [(5, 10), (5, 10), (5, 10), (0, 10)]));
    record_practice(&mut days, day("a", DAY, 5, [(1, 5); 4]));
    assert_eq!(days.iter().map(|d| d.report.as_str()).collect::<Vec<_>>(), ["a", "b"], "あとから古い日を足しても、日付の順");
    // 同じレポートは、戦闘が増えたときだけ入れ替える
    record_practice(&mut days, day("b", 3.0 * DAY, 10, [(0, 10); 4]));
    assert_eq!(days[1].counts[0].off, 5);
    record_practice(&mut days, day("b", 3.0 * DAY, 12, [(6, 12), (6, 12), (6, 12), (0, 12)]));
    assert_eq!((days.len(), days[1].counts[0].off), (2, 6));

    let before = previous_practice(&days, 5.0 * DAY).unwrap();
    assert_eq!(before.report, "b");
    // 同じ日に取り直したレポートとは比べず、その前の日と比べる
    assert_eq!(previous_practice(&days, 3.0 * DAY + 3_600_000.0).unwrap().report, "a");
    assert!(previous_practice(&days, DAY).is_none());

    // 直った（1回だけのずれは、4回以上進んでいれば許す）・1回しか進まず分からない・まだずれる・前からずれていない
    let now = |v| PracticeSummary { counts: counts(v), ..Default::default() };
    let fixed = |v| fixed_since(&plan, before, &now(v)).into_iter().map(|c| c.placement_id).collect::<Vec<_>>();
    assert_eq!(fixed([(1, 8), (0, 1), (3, 8), (0, 8)]), [ids[0].clone()]);
    assert_eq!(fixed([(1, 3), (0, 2), (2, 9), (0, 8)]), [ids[1].clone()]);
    // 前の日のずれが14回中2回だけなら、もともとの癖とは言えない
    let rare = day("c", 4.0 * DAY, 14, [(2, 14); 4]);
    assert!(fixed_since(&plan, &rare, &now([(0, 20); 4])).is_empty());
}

fn attack(id: &str, time: f32, raidwide: bool, damage: Option<u64>) -> BossEvent {
    BossEvent {
        id: id.into(),
        time,
        name: id.into(),
        damage_type: DamageType::Magic,
        raidwide,
        tankbuster: !raidwide,
        memo: String::new(),
        hits: None,
        max_damage: damage,
        party_damage: damage,
        tank_damage: damage,
        takers: Vec::new(),
        autos: None,
        logged: None,
    }
}

#[test]
fn exactly_fifteen_percent_is_enough() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "D3", "BRD"));
    p.events = vec![attack("a", 20.0, true, None)];
    p.add_placement("m1", "brd_troubadour", 19.0);
    assert!(shortfalls(&p, &book).is_empty());
}

/// 自分に使えないスキルは、対象を選んでいなくても（自分になっていても）、自分の軽減に数えない
#[test]
fn skills_for_others_never_count_for_the_user() {
    let book = SkillBook::bundled();
    for (job, skill) in [("PLD", "pld_intervention"), ("WAR", "war_nascent_flash")] {
        let members = vec![Member::with_job("m1", "MT", job), Member::with_job("m2", "ST", "DRK"), Member::with_job("m3", "H1", "WHM")];
        let mut p = Plan { members, ..Default::default() };
        let id = p.add_placement("m1", skill, 10.0);
        let on = |p: &Plan| -> Vec<bool> {
            ["m1", "m2", "m3"].iter().map(|m| member_coverage_at(p, &book, m, 12.0).for_type(DamageType::Magic) > 0.0).collect()
        };
        assert_eq!(on(&p), [false, true, false], "{skill}: 選んでいなければ相方のタンク");
        p.placement_mut(&id).unwrap().target = Some("m1".into());
        assert_eq!(on(&p), [false, true, false], "{skill}: 前の版で自分になっていたもの");
        p.placement_mut(&id).unwrap().target = Some("m3".into());
        assert_eq!(on(&p), [false, false, true], "{skill}: 選んだ人");
        p.placement_mut(&id).unwrap().target = None;
        p.members[1] = Member::with_job("m2", "H2", "SCH");
        assert_eq!(on(&p), [false; 3], "{skill}: 相方のタンクがいなければ、選ぶまで数えない");
    }
    // 自分にも使えるものは、これまでどおり自分
    let members = vec![Member::with_job("m1", "MT", "GNB"), Member::with_job("m2", "ST", "DRK")];
    let mut p = Plan { members, ..Default::default() };
    p.add_placement("m1", "gnb_corundum", 10.0);
    assert!(member_coverage_at(&p, &book, "m1", 12.0).for_type(DamageType::Magic) > 0.0);
}

#[test]
fn candidates_respect_skills_that_need_another_skill_first() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.members.push(Member::with_job("m2", "H1", "SCH"));
    p.events = vec![attack("a", 60.0, true, None), attack("tb", 80.0, false, None)];
    let ids = |p: &Plan, e: usize| candidates(p, &book, &p.events[e]).into_iter().map(|c| c.skill_id).collect::<Vec<_>>();
    assert!(!ids(&p, 0).contains(&"sch_consolation".to_string()), "セラフィムを呼んでいない");
    p.add_placement("m2", "sch_seraph", 45.0);
    assert!(ids(&p, 0).contains(&"sch_consolation".to_string()));
    assert!(!ids(&p, 1).contains(&"pld_intervention".to_string()), "自分には使えない");
    p.events[0].damage_type = DamageType::Physical;
    assert!(!ids(&p, 0).contains(&"sch_fey_illumination".to_string()), "魔法だけに効く軽減は、物理の攻撃には出さない");
    for s in book.all().iter().filter_map(|s| s.after.as_ref()) {
        assert!(book.get(&s.skill).is_some(), "先に使うスキルの ID が間違っている: {}", s.skill);
    }
}

#[test]
fn replacing_attacks_from_another_party_takes_hp_by_role() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.members.push(Member::with_job("m2", "ST", "WAR"));
    p.members.push(Member::with_job("m3", "H1", "WHM"));
    let mut log = Plan::default();
    log.members.push(Member { max_hp: Some(300_000), ..Member::with_job("a", "MT", "PLD") });
    log.members.push(Member { max_hp: Some(290_000), ..Member::with_job("b", "ST", "DRK") });
    replace_events(&mut p, &book, log);
    let hp: Vec<_> = p.members.iter().map(|m| m.max_hp).collect();
    assert_eq!(hp, vec![Some(300_000), Some(290_000), None], "同じジョブ、同じロール、手がかりなし");
}

/// MT（ナイト）と ST（戦士）に、60秒の T強が1つ
fn buster_plan(hits: Option<u32>) -> Plan {
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.members.push(Member::with_job("m2", "ST", "WAR"));
    p.events.push(BossEvent { hits, ..attack("tb", 60.0, false, None) });
    p
}

#[test]
fn a_buster_on_both_tanks_is_short_when_one_of_them_has_nothing() {
    let book = SkillBook::bundled();
    let mut p = buster_plan(Some(2));
    p.add_placement("m1", "rampart", 58.0);
    assert_eq!(shortfalls(&p, &book).len(), 1);
    p.add_placement("m2", "rampart", 58.0);
    assert!(shortfalls(&p, &book).is_empty());
}

#[test]
fn a_buster_is_judged_by_the_tanks_who_take_it() {
    let book = SkillBook::bundled();
    let short = |p: &Plan| !shortfalls(p, &book).is_empty();
    // 分からなければ、軽減を入れた人が受ける前提
    let mut p = buster_plan(Some(1));
    p.add_placement("m1", "rampart", 58.0);
    assert!(p.takers(&p.events[0]).is_none() && !short(&p));
    let id = p.events[0].id.clone();
    // ST が受けるなら、MT のランパートでは足りない
    p.toggle_taker(&id, "m2");
    assert!(short(&p));
    assert_eq!(event_coverage(&p, &book, &p.events[0]).0, 0.0);
    // ST もランパートを使えば足りる。2人とも受けても足りている
    p.add_placement("m2", "rampart", 58.0);
    p.toggle_taker(&id, "m1");
    assert_eq!(p.takers(&p.events[0]).unwrap().len(), 2);
    assert!(!short(&p));
    // 全員外すと、決めていないのと同じ
    p.toggle_taker(&id, "m1");
    p.toggle_taker(&id, "m2");
    assert!(p.events[0].takers.is_empty() && p.takers(&p.events[0]).is_none());
    // 受ける人の枠を消す・タンクでなくすと、決めていないことに戻る
    p.toggle_taker(&id, "m2");
    let mut dps = p.clone();
    dps.set_member_job(&book, "m2", "SAM");
    assert!(dps.takers(&dps.events[0]).is_none());
    assert_eq!(dps.takers_moved(&p).len(), 1);
    let before = p.clone();
    p.remove_member("m2");
    assert!(p.takers(&p.events[0]).is_none());
    assert_eq!(p.takers_moved(&before).len(), 1);
    // ログで2人とも受けていた攻撃は、タンクが3人になると分からなくなる
    let before = buster_plan(Some(2));
    let mut p = before.clone();
    p.members.push(Member::with_job("m3", "D1", "DRK"));
    assert_eq!(p.takers_moved(&before).len(), 1);
    // 選び直したものは、知らせない
    p.events[0].takers = vec!["m3".into()];
    assert!(p.takers_moved(&before).is_empty());
}

/// 受ける2人のうち1人の枠が入れ替わっても、残った1人だけで「足りている」と言わない
#[test]
fn a_buster_on_both_tanks_stays_short_after_replacing_one_of_them() {
    let book = SkillBook::bundled();
    let mut p = buster_plan(Some(2));
    p.events[0].takers = vec!["m1".into(), "m2".into()];
    p.add_placement("m1", "rampart", 58.0);
    assert_eq!(shortfalls(&p, &book).len(), 1);
    p.remove_member("m2");
    p.members.push(Member::with_job("m3", "ST", "DRK"));
    assert_eq!(shortfalls(&p, &book).len(), 1);
}

#[test]
fn usable_skills_for_a_buster_leave_out_the_tank_who_does_not_take_it() {
    let book = SkillBook::bundled();
    let mut p = buster_plan(Some(1));
    let of = |p: &Plan, m: &str| -> Vec<String> {
        candidates(p, &book, &p.events[0]).into_iter().filter(|c| c.member_id == m).map(|c| c.skill_id).collect()
    };
    assert!(of(&p, "m1").contains(&"rampart".to_string()) && of(&p, "m2").contains(&"rampart".to_string()));
    let id = p.events[0].id.clone();
    p.toggle_taker(&id, "m1");
    assert!(of(&p, "m1").contains(&"rampart".to_string()));
    let st = of(&p, "m2");
    assert!(!st.contains(&"rampart".to_string()) && st.contains(&"reprisal".to_string()), "全体に効くものだけ: {st:?}");
}

#[test]
fn hp_check_of_a_buster_looks_at_the_tanks_who_take_it() {
    let book = SkillBook::bundled();
    let mut p = buster_plan(Some(2));
    p.events[0].max_damage = Some(250_000);
    for m in &mut p.members {
        m.max_hp = Some(200_000);
    }
    p.add_placement("m1", "pld_hallowed", 58.0);
    assert_eq!(worst_survival(&p, &book, &p.events[0]).unwrap().member_id, "m2");
    assert_eq!(lethal_events(&p, &book).len(), 1, "無敵のない ST が倒れる");
    p.events[0].hits = Some(1);
    assert!(lethal_events(&p, &book).is_empty(), "だれが受けるか分からなければ、無敵を入れた人が受ける前提");
    let id = p.events[0].id.clone();
    p.toggle_taker(&id, "m2");
    assert_eq!(survival(&p, &book, &p.events[0]).len(), 1);
    assert_eq!(lethal_events(&p, &book).len(), 1);
}

#[test]
fn replacing_events_keeps_or_maps_who_takes_a_buster() {
    let book = SkillBook::bundled();
    // ログのメンバーの ID は、プランとは別の並び
    let mut log = Plan::default();
    log.members.push(Member::with_job("m1", "キャラ1", "WAR"));
    log.members.push(Member::with_job("m2", "キャラ2", "PLD"));
    let id = log.add_event("強攻撃", 61.0, DamageType::Magic);
    log.event_mut(&id).unwrap().tankbuster = true;
    log.toggle_taker(&id, "m1");
    let mut p = buster_plan(None);
    replace_events(&mut p, &book, log.clone());
    assert_eq!(p.events[0].takers, vec!["m2"], "ログの戦士は、プランの ST");
    // 人が決めてあれば、そのまま
    p.events[0].takers = vec!["m1".into()];
    replace_events(&mut p, &book, log.clone());
    assert_eq!(p.events[0].takers, vec!["m1"]);
    // 決めてあった人がタンクでなくなっていれば、ログの値に直す
    p.members.push(Member::with_job("m3", "D1", "SAM"));
    p.events[0].takers = vec!["m3".into()];
    replace_events(&mut p, &book, log.clone());
    assert_eq!(p.events[0].takers, vec!["m2"]);
    // 結べない人がいれば、決めていないことにする
    log.members[0].job = "GNB".into();
    let mut p = buster_plan(None);
    replace_events(&mut p, &book, log);
    assert!(p.events[0].takers.is_empty());
}

/// 先に使うスキルがないもの（サンサインなど）は知らせて、軽減率・バリア・HP の判定に数えない
#[test]
fn skills_without_the_one_they_need_are_told_and_not_counted() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    for (id, job) in [("m1", "AST"), ("m2", "AST"), ("m3", "SCH"), ("m4", "WHM")] {
        p.members.push(Member::with_job(id, id, job));
    }
    p.events = vec![attack("a", 60.0, true, None)];
    let sun = p.add_placement("m1", "ast_sun_sign", 59.0);
    let magic = |p: &Plan| coverage_at(p, &book, 60.0).magic;
    let needs = |p: &Plan| -> Vec<String> {
        conflicts(p, &book).into_iter().filter(|c| matches!(c.why, Unusable::NeedsFirst(_))).map(|c| c.placement_id).collect()
    };
    assert_eq!((magic(&p), member_coverage_at(&p, &book, "m3", 60.0).magic), (0.0, 0.0));
    assert_eq!(needs(&p), [sun.as_str()]);
    assert_eq!(shortfalls(&p, &book).len(), 1);
    // ほかの人のもの・30秒より前・あとに使ったものでは使えない
    p.add_placement("m2", "ast_neutral_sect", 50.0);
    let sect = p.add_placement("m1", "ast_neutral_sect", 27.0);
    assert_eq!(needs(&p), [sun.as_str()]);
    p.placement_mut(&sect).unwrap().time = 59.5;
    assert_eq!(needs(&p), [sun.as_str()]);
    for time in [29.0, 59.0] {
        p.placement_mut(&sect).unwrap().time = time;
        assert!(needs(&p).is_empty() && (magic(&p) - 0.1).abs() < 1e-4, "{time}");
    }
    // バリアも同じ。先のスキルがある人の分は数える
    for (member, skill, first) in
        [("m3", "sch_consolation", "sch_seraph"), ("m3", "sch_accession", "sch_seraphism"), ("m4", "whm_divine_caress", "whm_temperance")]
    {
        let id = p.add_placement(member, skill, 58.0);
        assert!(!coverage_at(&p, &book, 60.0).barriers.contains(&skill.to_string()), "{skill}");
        assert_eq!(needs(&p), [id], "{skill}");
        p.add_placement(member, first, 50.0);
        assert!(coverage_at(&p, &book, 60.0).barriers.contains(&skill.to_string()) && needs(&p).is_empty(), "{skill}");
    }
}

/// ゲームの説明文（パッチ7.5）にある軽減・最大 HP の上昇が、定義から抜けていない
#[test]
fn mitigation_in_the_game_text_is_counted() {
    let book = SkillBook::bundled();
    for (job, id, physical, magic) in [
        ("WHM", "whm_plenary", 0.10, 0.10),
        ("DRK", "drk_missionary", 0.05, 0.10),
        ("GNB", "gnb_heart_of_light", 0.05, 0.10),
        ("MNK", "mnk_riddle_of_earth", 0.20, 0.20),
    ] {
        let mut p = plan_with(job);
        p.add_placement("m1", id, 0.0);
        let c = member_coverage_at(&p, &book, "m1", 5.0);
        assert!((c.physical - physical).abs() < 1e-4 && (c.magic - magic).abs() < 1e-4, "{id}");
        assert_eq!(coverage_at(&p, &book, 5.0).magic > 0.0, job != "MNK", "{id}: 全体に効くか");
    }
    for (id, pct) in [("gnb_great_nebula", 20.0), ("sch_protraction", 10.0), ("war_thrill", 20.0)] {
        assert_eq!(book.get(id).unwrap().max_hp_pct, Some(pct), "{id}");
    }
}
