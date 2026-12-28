use raid_room_core::{DamageType, Member, Phase, SkillLibrary, SlotRole};
use serde_json::json;

use super::*;

/// 小技 1:35・大技 1:45・連撃 2:05 に、MT と H1 の軽減
fn plan() -> Plan {
    let mut p = Plan { title: "1層".into(), game_version: "7.5".into(), ..Default::default() };
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.members.push(Member::with_job("m2", "H1", "WHM"));
    p.phases.push(Phase { id: "ph1".into(), name: "前半".into(), start: 0.0, logged: None });
    for (name, t) in [("小技", 95.0), ("大技", 105.0), ("連撃", 125.0)] {
        p.add_event(name, t, DamageType::Magic);
    }
    p
}

fn event(p: &Plan, name: &str) -> String {
    p.events.iter().find(|e| e.name == name).unwrap().id.clone()
}

fn texts(before: &Plan, after: &Plan) -> Vec<String> {
    let skills = SkillLibrary::bundled();
    plan_changes(before, after, skills.latest()).iter().map(Change::text).collect()
}

/// どの項目が、どう変わっても1行は出る。項目を足したときに、知らせのない変化を作らないための番人
#[test]
fn every_field_that_changes_is_told() {
    let mut p = plan();
    let (small, big) = (event(&p, "小技"), event(&p, "大技"));
    let x = p.add_placement_for("m1", "reprisal", &big).unwrap();
    p.placement_mut(&x).unwrap().target = Some("m2".into());
    p.members[0].max_hp = Some(200_000);
    p.members[1].slot_role = Some(SlotRole::Healer);
    p.barriers.insert("reprisal".into(), 1000);
    let e = p.event_mut(&small).unwrap();
    (e.hits, e.max_damage, e.party_damage, e.tank_damage) = (Some(8), Some(1), Some(2), Some(3));
    (e.takers, e.memo) = (vec!["m1".into()], "散開".into());
    e.autos = Some(raid_room_core::Autos { secs: 5.0, count: 3 });
    let c = p.add_comment(CommentTarget::Event(small), "MT", "北");
    let mut reply = p.comments[0].clone();
    (reply.id, reply.reply_to) = ("c9".into(), Some(c));
    p.comments.push(reply);

    let whole = json(&p);
    let same: Plan = serde_json::from_value(whole.clone()).unwrap();
    assert_eq!(texts(&p, &same), Vec::<String>::new());
    // 値を、読める別の値に替える
    let others = [
        json!("北へ"),
        json!("physical"),
        json!("tank"),
        json!(777),
        json!(true),
        json!(false),
        json!(["m2"]),
        json!({ "type": "plan" }),
        json!({ "secs": 9.0, "count": 4 }),
        json!({ "rampart": 5 }),
    ];
    let mut tried = 0;
    let mut check = |path: &str, set: &dyn Fn(&mut Value, Value)| {
        let changed = others.iter().find_map(|v| {
            let mut out = whole.clone();
            set(&mut out, v.clone());
            let plan: Plan = serde_json::from_value(out).ok()?;
            (json(&plan) != whole).then_some(plan)
        });
        let after = changed.unwrap_or_else(|| panic!("{path}: 替える値がない（`others` に足す）"));
        assert!(!texts(&p, &after).is_empty(), "{path} が変わっても、何も出ない");
        tried += 1;
    };
    for (key, v) in whole.as_object().unwrap() {
        if !["members", "phases", "events", "placements", "comments", "next_id"].contains(&key.as_str()) {
            check(key, &|out, v| out[key] = v);
        }
        for (i, item) in v.as_array().into_iter().flatten().enumerate() {
            for field in item.as_object().unwrap().keys().filter(|f| !SILENT.contains(&f.as_str()) && (key != "members" || *f != "name")) {
                check(&format!("{key}.{field}"), &|out, v| out[key][i][field] = v);
            }
        }
    }
    assert!(tried > 40, "{tried}");
    // 消えた・足されたものも
    for key in ["members", "phases", "events", "placements", "comments"] {
        let mut less = whole.clone();
        less[key].as_array_mut().unwrap().remove(0);
        let less: Plan = serde_json::from_value(less).unwrap();
        assert!(!texts(&p, &less).is_empty() && !texts(&less, &p).is_empty(), "{key}");
    }
}

/// 攻撃を動かすと1行。一緒に動いた軽減は使う人だけで、使う人には「自分に関わるもの」になる
#[test]
fn a_skill_that_only_followed_its_attack_is_counted() {
    let mut a = plan();
    let big = event(&a, "大技");
    a.add_placement_for("m1", "reprisal", &big);
    a.add_placement("m2", "whm_temperance", 97.0);
    let mut b = a.clone();
    b.move_event(&big, 115.0);
    assert_eq!(texts(&a, &b), ["時刻 大技 1:45 → 1:55 MT の軽減も一緒に"]);
    assert_eq!(plan_changes(&a, &b, SkillLibrary::bundled().latest())[0].who, ["MT"]);
    // 攻撃だけが動いて軽減が残ったら、軽減も1行
    let mut c = a.clone();
    c.event_mut(&big).unwrap().time = 115.0;
    assert_eq!(texts(&a, &c), ["時刻 大技 1:45 → 1:55", "時刻 MT リプライザル 1:44 のまま 大技 1:55"]);
    // 攻撃が消えたら、残った軽減は件数で
    let mut d = a.clone();
    d.remove_event(&big);
    assert_eq!(texts(&a, &d), ["削除 大技 1:45 軽減 1件は残る"]);
}

/// 受けるタンクが関わるT強は、受ける人に関わるものになる
#[test]
fn a_moved_buster_concerns_its_takers() {
    let mut a = plan();
    let big = event(&a, "大技");
    let e = a.event_mut(&big).unwrap();
    (e.tankbuster, e.hits) = (true, Some(2));
    let mut b = a.clone();
    b.move_event(&big, 115.0);
    let rows = plan_changes(&a, &b, SkillLibrary::bundled().latest());
    assert!(rows.len() == 1 && rows[0].who.contains(&"MT".to_string()) && !rows[0].who.contains(&"H1".to_string()), "{rows:?}");
}

/// 自分に向けた軽減は、使うのがほかの人でも、自分に関わるもの
#[test]
fn a_skill_aimed_at_someone_concerns_them() {
    let a = plan();
    let mut b = a.clone();
    let id = b.add_placement("m2", "whm_aquaveil", 100.0);
    b.placement_mut(&id).unwrap().target = Some("m1".into());
    let rows = plan_changes(&a, &b, SkillLibrary::bundled().latest());
    assert!(rows[0].owner == "H1" && rows[0].who.contains(&"MT".to_string()), "{rows:?}");
}

/// チェックを別の行に付け替える（消えて足される）と「移動」の1行。いくつもあれば、近いものどうし
#[test]
fn a_check_put_on_another_row_reads_as_a_move() {
    let mut a = plan();
    let mut b = a.clone().with_id_salt("s");
    let (small, big, combo) = (event(&a, "小技"), event(&a, "大技"), event(&a, "連撃"));
    a.add_placement_for("m1", "reprisal", &big);
    b.add_placement_for("m1", "reprisal", &combo);
    assert_eq!(texts(&a, &b), ["移動 MT リプライザル 大技 1:45 → 連撃 2:05"]);
    b.add_placement_for("m1", "reprisal", &small);
    assert_eq!(texts(&a, &b), ["移動 MT リプライザル 大技 1:45 → 小技 1:35", "追加 MT リプライザル 連撃 2:05"]);
}

/// 枠・ジョブと一緒になくなったものは、その行に件数で出る
#[test]
fn things_lost_with_a_member_are_counted() {
    let mut a = plan();
    a.add_placement("m1", "pld_divine_veil", 100.0);
    a.add_placement("m1", "reprisal", 100.0);
    a.add_comment(CommentTarget::Member { member: "m1".into(), time: 5.0 }, "H1", "南");
    let mut b = a.clone();
    b.remove_member("m1");
    assert_eq!(texts(&a, &b), ["削除 MT 軽減 2件・メモ 1件"]);
    let mut c = a.clone();
    c.members[0].job = "WAR".into();
    c.placements.retain(|p| p.skill_id == "reprisal");
    assert_eq!(texts(&a, &c), ["ジョブ ナイト → 戦士 使えない軽減 1件は外れた"]);
}

/// ID だけが付け直されたものは、変わったことにしない
#[test]
fn new_ids_alone_are_not_changes() {
    let mut a = plan();
    let big = event(&a, "大技");
    let x = a.add_placement_for("m1", "reprisal", &big).unwrap();
    a.add_comment(CommentTarget::Placement(x), "MT", "忘れずに");
    let mut b = serde_json::to_string(&a).unwrap();
    for id in a.events.iter().map(|e| &e.id).chain(a.placements.iter().map(|p| &p.id)).chain(["m1".to_string()].iter()) {
        b = b.replace(&format!("\"{id}\""), &format!("\"{id}new\""));
    }
    assert_eq!(texts(&a, &serde_json::from_str(&b).unwrap()), Vec::<String>::new());
}

#[test]
fn days_and_answers_are_told() {
    let mut a = Schedule::default();
    let (x, y) = (a.add("2027-01-08", "21:00", "", ""), a.add("2027-01-09", "21:00", "", ""));
    a.set_reply(&y, "MT", Some(Attend::Yes));
    let mut b = a.clone();
    b.set_reply(&x, "H2", Some(Attend::Yes));
    b.get_mut(&x).unwrap().memo = "2層から".into();
    b.get_mut(&y).unwrap().start = "22:00".into();
    let z = b.add("2027-01-15", "21:00", "", "");
    b.set_reply(&z, "MT", Some(Attend::Yes));
    b.set_reply(&z, "D1", Some(Attend::No));
    let texts: Vec<String> = schedule_changes(&a, &b).iter().map(Change::text).collect();
    assert_eq!(
        texts,
        [
            "メモ 1/8（金） 21:00〜 なし → 2層から",
            "出欠 H2 1/8（金） 21:00〜 未回答 → ○",
            "日時 1/9（土） 21:00〜 → 22:00〜",
            "追加 1/15（金） 21:00〜 ○ MT  × D1",
        ]
    );
    assert_eq!(schedule_changes(&b, &b), []);
}

#[test]
fn people_outside_the_plans_are_told() {
    let p = |id: &str, name: &str, job: &str| Person { id: id.into(), name: name.into(), job: job.into(), subs: Vec::new() };
    let (a, b) = ([p("1", "MT", "ナイト"), p("2", "D1", "侍")], [p("1", "ST", "戦士"), p("3", "D2", "竜騎士")]);
    let texts: Vec<String> = people_changes(&a, &b).iter().map(Change::text).collect();
    assert_eq!(texts, ["名前 MT → ST", "ジョブ ST ナイト → 戦士", "削除 D1", "追加 D2 竜騎士"]);
}
