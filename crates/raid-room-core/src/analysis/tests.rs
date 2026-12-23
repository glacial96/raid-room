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
    };
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.events.push(ev("e1", "全体A", 20.0));
    p.events.push(ev("e2", "全体B", 60.0));
    let a = p.add_placement("m1", "reprisal", 18.0); // 全体A の2秒前
    let b = p.add_placement("m1", "rampart", 59.0); // 全体B の1秒前
    // 取り直したログ: 全体A は2秒遅く、全体B はなくなった
    let mut new = Plan::default();
    new.events.push(ev("x1", "全体A", 22.0));
    let (moved, orphaned) = replace_events(&mut p, &book, new);
    assert_eq!((moved, orphaned), (1, 1));
    assert_eq!(p.placement(&a).unwrap().time, 20.0, "ずれ（-2秒）を保って動く");
    assert_eq!(p.placement(&b).unwrap().time, 59.0, "攻撃が消えた割り当てはそのまま");
    assert_eq!(p.events.len(), 1);
    assert_eq!(p.events[0].id, "e1", "ID を引き継ぐ");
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
    p.add_member("D1", Some(crate::plan::SlotRole::Dps));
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
    assert_eq!(c, vec![Conflict { placement_id: bad, available_at: 70.0 }]);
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
    assert_eq!(c, vec![Conflict { placement_id: bad, available_at: 60.0 }]);
}

#[test]
fn shared_group() {
    let book = SkillBook::bundled();
    let mut p = plan_with("WAR");
    // 原初の血気と原初の猛りはリキャスト共有
    p.add_placement("m1", "war_bloodwhetting", 0.0);
    let bad = p.add_placement("m1", "war_nascent_flash", 10.0);
    let c = conflicts(&p, &book);
    assert_eq!(c, vec![Conflict { placement_id: bad, available_at: 25.0 }]);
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
    assert!((c.physical - 0.10).abs() < 1e-4);
    assert!((c.magic - (1.0 - 0.9 * 0.9)).abs() < 1e-4);
    assert_eq!(c.mitigations.len(), 2);
    // 効果時間外
    let c2 = coverage_at(&p, &book, 20.0);
    assert_eq!(c2.mitigations.len(), 0);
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
    plan.add_member("D1", Some(crate::plan::SlotRole::Caster));
    plan.add_member("D2", Some(crate::plan::SlotRole::Dps));
    plan.add_member("D3", None);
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
        Pull { plan: log, downs: vec![] }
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
    }
}

/// 下書きをプランに置く
fn apply(p: &mut Plan, fill: &Fill) {
    for c in fill.filled.iter().flat_map(|f| &f.placements) {
        p.add_placement(&c.member_id, &c.skill_id, c.time);
    }
}

#[test]
fn filling_gaps_covers_weak_attacks_without_touching_existing_uses() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.members.push(Member::with_job("m2", "H1", "SCH"));
    p.events = vec![attack("a", 20.0, true, None), attack("tb", 60.0, false, None), attack("b", 100.0, true, None)];
    // 90秒のリキャスト。100秒の攻撃に置くと、この使用が間に合わなくなる
    let kept = p.add_placement("m1", "pld_divine_veil", 120.0);
    let fill = fill_gaps(&p, &book, false);
    assert!(fill.left.is_empty(), "{fill:?}");
    assert_eq!(fill.filled.iter().map(|f| f.event_id.as_str()).collect::<Vec<_>>(), vec!["a", "tb", "b"], "時刻順");
    apply(&mut p, &fill);
    assert!(shortfalls(&p, &book).is_empty());
    assert!(conflicts(&p, &book).is_empty());
    assert_eq!(p.placement(&kept).unwrap().time, 120.0);
    let used: Vec<&str> = fill.filled.iter().flat_map(|f| &f.placements).map(|c| c.skill_id.as_str()).collect();
    assert!(!used.contains(&"pld_hallowed") && !used.contains(&"sch_succor"), "無敵と GCD のバリアは、ほかで足りるなら使わない: {used:?}");
    // もう足りているので、2回目は何も置かない
    assert_eq!(fill_gaps(&p, &book, false), Fill::default());
}

#[test]
fn filling_gaps_adds_nothing_to_attacks_it_cannot_solve() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    p.members.push(Member { max_hp: Some(100_000), ..Member::with_job("m1", "D1", "SAM") });
    p.events = vec![attack("a", 20.0, true, None)];
    let fill = fill_gaps(&p, &book, false);
    assert_eq!(fill.left, vec!["a"], "牽制だけでは魔法 5% にしかならない");
    assert!(fill.filled.is_empty(), "足りないままなら無駄に置かない");
    // 倒れる見込みが消せなくても、軽減率は 15% に届かせる。足りないことは left で分かる
    p.members.push(Member { max_hp: Some(100_000), ..Member::with_job("m2", "D3", "BRD") });
    p.events = vec![attack("a", 20.0, true, Some(900_000))];
    let fill = fill_gaps(&p, &book, true);
    assert_eq!(fill.left, vec!["a"]);
    assert_eq!(fill.filled[0].placements.iter().map(|c| c.skill_id.as_str()).collect::<Vec<_>>(), vec!["brd_troubadour"]);
}

#[test]
fn filling_gaps_uses_enough_to_survive_when_hp_is_known() {
    let book = SkillBook::bundled();
    let mut p = Plan::default();
    for (id, name, job) in [("m1", "MT", "PLD"), ("m2", "H1", "WHM"), ("m3", "D3", "BRD")] {
        p.members.push(Member { max_hp: Some(100_000), ..Member::with_job(id, name, job) });
    }
    p.events = vec![attack("a", 20.0, true, Some(125_000))];
    let mut low = p.clone();
    apply(&mut low, &fill_gaps(&p, &book, false));
    assert!(!lethal_events(&low, &book).is_empty(), "15% では倒れる");
    let fill = fill_gaps(&p, &book, true);
    apply(&mut p, &fill);
    assert!(fill.left.is_empty() && lethal_events(&p, &book).is_empty());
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
