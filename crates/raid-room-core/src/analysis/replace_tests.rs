//! 「攻撃だけ差し替え」で、人が直したもの・足したものが残ること（U71）。

use super::*;
use crate::plan::{CommentTarget, Phase};

/// ログから取り込んだ形のプラン（名前, 時刻, 全体か）
fn log(attacks: &[(&str, f32, bool)]) -> Plan {
    let mut p = Plan::default();
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    for (name, t, raidwide) in attacks {
        let id = p.add_event(name, *t, DamageType::Magic);
        let e = p.event_mut(&id).unwrap();
        (e.raidwide, e.hits) = (*raidwide, Some(8));
        e.mark_logged();
    }
    p
}

fn phase(id: &str, name: &str, start: f32, logged: Option<&str>) -> Phase {
    Phase { id: id.into(), name: name.into(), start, logged: logged.map(Into::into) }
}

fn swap(p: &mut Plan, log: Plan) -> Replaced {
    replace_events(p, &SkillBook::bundled(), log)
}

const THREE: [(&str, f32, bool); 3] = [("嵐", 20.0, true), ("連撃", 50.0, false), ("終わり", 80.0, true)];

/// 3つの攻撃が2秒遅いログ
fn late() -> Plan {
    log(&THREE.map(|(n, t, rw)| (n, t + 2.0, rw)))
}

#[test]
fn edited_names_marks_and_types_stay() {
    let mut p = log(&THREE);
    let id = p.events[1].id.clone();
    let e = p.event_mut(&id).unwrap();
    (e.name, e.damage_type, e.tankbuster, e.memo) = ("タンク交代".into(), DamageType::Physical, true, "先に MT".into());
    p.add_comment(CommentTarget::Event(id.clone()), "MT", "ここで無敵");
    // 同じログでも、取り直したログでも、何度差し替えても残る
    for (log, t) in [(log(&THREE), 50.0), (late(), 52.0), (log(&THREE), 50.0)] {
        assert_eq!(swap(&mut p, log), Replaced::default());
        let e = p.event(&id).unwrap();
        assert_eq!((e.name.as_str(), e.damage_type, e.raidwide, e.tankbuster), ("タンク交代", DamageType::Physical, false, true));
        assert_eq!((e.time, e.memo.as_str(), p.comments.len(), p.events.len()), (t, "先に MT", 1, 3));
    }
}

/// 直していない印は、ログの値に直る（前のログで倒れた人が多く、全体攻撃と分からなかったとき）
#[test]
fn untouched_marks_follow_the_new_log() {
    let mut p = log(&[("嵐", 20.0, true), ("連撃", 50.0, false)]);
    swap(&mut p, log(&[("嵐", 20.0, true), ("連撃", 50.0, true)]));
    assert!(p.events[1].raidwide);
}

/// 直した印がたまたまログと同じになった回をはさんでも、次のログで戻らない
#[test]
fn an_edit_is_remembered_after_a_log_agrees_with_it() {
    let mut p = log(&THREE);
    p.events[1].raidwide = true;
    let mut agrees = THREE;
    agrees[1].2 = true;
    swap(&mut p, log(&agrees));
    swap(&mut p, log(&THREE));
    assert!(p.events[1].raidwide);
}

#[test]
fn added_attacks_stay_and_move_with_their_neighbours() {
    let mut p = log(&THREE);
    let own = p.add_event("散開", 49.0, DamageType::Unknown);
    let skill = p.add_placement("m1", "reprisal", 49.0);
    p.placement_mut(&skill).unwrap().event = Some(own.clone());
    p.add_comment(CommentTarget::Event(own.clone()), "MT", "北へ");
    assert_eq!(swap(&mut p, late()), Replaced { moved: 1, kept: 1, ..Default::default() });
    assert_eq!((p.event(&own).unwrap().time, p.placement(&skill).unwrap().time, p.comments.len()), (51.0, 51.0, 1));
    assert_eq!(p.placement(&skill).unwrap().event.as_deref(), Some(own.as_str()));
}

/// 足した攻撃がログの攻撃と結べても、足したものなのを忘れない（次のログになくても消さない）。印は、決めていなければログから
#[test]
fn an_added_attack_found_in_one_log_survives_the_next() {
    let mut p = log(&THREE);
    let own = p.add_event("隕石", 65.0, DamageType::Unknown);
    let mut with = THREE.to_vec();
    with.push(("隕石", 66.0, true));
    assert_eq!(swap(&mut p, log(&with)).kept, 0);
    let e = p.event(&own).unwrap();
    assert_eq!((e.time, e.raidwide, e.damage_type, e.hits), (66.0, true, DamageType::Magic, Some(8)));
    assert_eq!(swap(&mut p, log(&THREE)).kept, 1);
    assert!(p.event(&own).is_some());
}

/// 手で並べた表にログを当て、そのあと名前を直しても、同じ攻撃と分かる（二重にならず、違うボスとも言わない）
#[test]
fn added_attacks_renamed_after_a_swap_are_still_matched() {
    let mut p = Plan::default();
    THREE.iter().for_each(|(name, t, _)| {
        p.add_event(name, *t, DamageType::Magic);
    });
    swap(&mut p, log(&THREE));
    for (i, e) in p.events.iter_mut().enumerate() {
        e.name = format!("直した{i}");
    }
    assert_ne!(same_boss(&p, &late()), Some(false));
    for log in [log(&THREE), late()] {
        assert_eq!(swap(&mut p, log), Replaced::default());
        assert_eq!(p.events.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["直した0", "直した1", "直した2"]);
    }
    assert_eq!(swap(&mut p, log(&THREE[..1])).kept, 2, "足したものなのも忘れない");
}

/// 片方の印だけ直したら、もう片方は新しいログの値になる
#[test]
fn each_mark_is_kept_on_its_own() {
    let mut p = log(&THREE);
    p.events[1].tankbuster = true;
    let mut raidwide = THREE;
    raidwide[1].2 = true;
    swap(&mut p, log(&raidwide));
    assert_eq!((p.events[1].raidwide, p.events[1].tankbuster), (true, true));
}

/// 控えを持つ前に取り込んだ軽減表は、どこを直したか分からないので、軽減表の値を残す
#[test]
fn plans_from_before_the_record_keep_their_values() {
    let mut p = log(&THREE);
    p.events.iter_mut().for_each(|e| e.logged = None);
    p.events[1].tankbuster = true;
    p = Plan::from_json(&p.to_json()).unwrap();
    // 「終わり」はログのものなので、なくなれば消える
    assert_eq!(swap(&mut p, log(&THREE[..2])), Replaced::default());
    assert_eq!(p.events.len(), 2);
    swap(&mut p, log(&THREE));
    assert!(p.events[1].tankbuster);
}

/// 直した・コメントを付けた攻撃は、ログにない日も残り、次のログで元どおり結べる。手の入っていないものは消えて、次に戻る
#[test]
fn attacks_people_touched_outlive_a_log_without_them() {
    let mut p = log(&THREE);
    p.events[1].name = "タンク交代".into();
    let last = p.events[2].id.clone();
    p.add_comment(CommentTarget::Event(last.clone()), "MT", "忘れがち");
    assert_eq!(swap(&mut p, log(&THREE[..1])), Replaced { kept: 2, ..Default::default() });
    assert_eq!(swap(&mut p, late()), Replaced::default());
    assert_eq!(
        p.events.iter().map(|e| (e.name.as_str(), e.time)).collect::<Vec<_>>(),
        [("嵐", 22.0), ("タンク交代", 52.0), ("終わり", 82.0)]
    );
    assert_eq!(p.comments[0].target, CommentTarget::Event(last));
}

/// 攻撃に合わせて足したフェーズは、まわりと違う動き方をした攻撃とも一緒に動く
#[test]
fn an_added_phase_starts_with_its_attack() {
    let mut p = log(&THREE);
    p.phases = vec![phase("a", "中盤", 50.0, None)];
    swap(&mut p, log(&[("嵐", 23.0, true), ("連撃", 50.0, false), ("終わり", 83.0, true)]));
    assert_eq!(p.phases[0].start, 50.0);
}

/// 時刻と人に付けたコメントも、攻撃と一緒に動く
#[test]
fn comments_on_times_move_with_the_attacks() {
    let mut p = log(&THREE);
    p.add_comment(CommentTarget::Time(49.5), "MT", "a");
    p.add_comment(CommentTarget::Member { member: "m1".into(), time: 30.0 }, "MT", "b");
    p.add_comment(CommentTarget::Plan, "MT", "c");
    // 「連撃」だけ4秒遅い。連撃に重なるコメントは連撃と、離れたコメントは近くの攻撃と動く
    swap(&mut p, log(&[("嵐", 22.0, true), ("連撃", 54.0, false), ("終わり", 82.0, true)]));
    let targets: Vec<_> = p.comments.iter().map(|c| c.target.clone()).collect();
    assert_eq!(targets, [CommentTarget::Time(53.5), CommentTarget::Member { member: "m1".into(), time: 32.0 }, CommentTarget::Plan]);
}

#[test]
fn renamed_and_added_phases_stay() {
    let mut p = log(&THREE);
    p.phases = vec![phase("a", "前半", 0.0, Some("P1")), phase("b", "散開から", 48.0, None), phase("c", "P2", 70.0, Some("P2"))];
    let mut new = late();
    new.phases = vec![phase("a", "P1", 0.0, None), phase("b", "P2", 72.0, None), phase("c", "P3", 200.0, None)];
    assert_eq!(swap(&mut p, new).kept, 1);
    let got: Vec<_> = p.phases.iter().map(|x| (x.id.as_str(), x.name.as_str(), x.start)).collect();
    assert_eq!(got[..3], [("a", "前半", 0.0), ("b", "散開から", 50.0), ("c", "P2", 72.0)]);
    assert_eq!((got[3].1, got.len()), ("P3", 4));
    assert!(!["a", "b", "c"].contains(&got[3].0), "ID は重ならない");
    // 次のログが P1 で終われば、手の入っていない P2・P3 は消える
    let mut short = log(&THREE[..1]);
    short.phases = vec![phase("a", "P1", 0.0, None)];
    assert_eq!(swap(&mut p, short).lost_edits, 0);
    assert_eq!(p.phases.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["前半", "散開から"]);
}

/// 控えのないフェーズは、名前が違っても、始まりが近ければ同じフェーズ（控えを持つ前に名前を直したもの）
#[test]
fn an_unrecorded_phase_is_matched_by_its_start() {
    let mut p = log(&THREE);
    p.phases = vec![phase("a", "後半", 70.0, None)];
    let mut new = late();
    new.phases = vec![phase("x", "P2", 73.0, None)];
    assert_eq!(swap(&mut p, new).kept, 0);
    assert_eq!((p.phases[0].name.as_str(), p.phases[0].start, p.phases.len()), ("後半", 73.0, 1));
}

/// 違うボスのログ（アプリは先に確かめる）では、足した攻撃も残さず、数を返す
#[test]
fn another_boss_takes_everything() {
    let mut p = log(&THREE);
    p.add_event("散開", 49.0, DamageType::Unknown);
    p.phases = vec![phase("a", "前半", 0.0, None)];
    let new = log(&[("別の嵐", 20.0, true), ("別の終わり", 80.0, true)]);
    assert_eq!(same_boss(&p, &new), Some(false));
    assert_eq!(swap(&mut p, new), Replaced { lost_edits: 2, ..Default::default() });
    assert_eq!((p.events.len(), p.phases.len()), (2, 0));
}

/// 3つの攻撃と、オートアタックの区間（始まり, 終わり）
fn with_autos(late: f32, runs: &[(f32, f32)]) -> Plan {
    let mut p = log(&THREE.map(|(n, t, rw)| (n, t + late, rw)));
    for (from, to) in runs {
        let id = p.add_event(crate::AUTO_ATTACK, *from, DamageType::Physical);
        let e = p.event_mut(&id).unwrap();
        (e.autos, e.hits) = (Some(crate::Autos { secs: to - from, count: 5 }), Some(1));
        e.mark_logged();
    }
    p
}

fn autos(p: &Plan) -> Vec<(f32, f32)> {
    p.events.iter().filter(|e| e.is_autos()).map(|e| (e.time, e.end())).collect()
}

/// 区間の切れ目が違うログに差し替えても、同じ時間の区間が二重にならず、コメントと結び付きは重なる区間に移る
#[test]
fn autos_are_not_doubled_when_a_log_splits_them_differently() {
    let (one, two) = ([(22.0, 48.0)], [(24.0, 33.0), (42.0, 50.0)]);
    let mut p = with_autos(0.0, &two);
    let ids: Vec<String> = p.events.iter().filter(|e| e.is_autos()).map(|e| e.id.clone()).collect();
    for id in &ids {
        p.add_comment(CommentTarget::Event(id.clone()), "ST", "ここで交代");
    }
    let skill = p.add_placement_for("m1", "rampart", &ids[1]).unwrap();
    // 2つが1つに
    assert_eq!(swap(&mut p, with_autos(2.0, &one)).kept, 0);
    assert_eq!(autos(&p), one);
    let left = p.events.iter().find(|e| e.is_autos()).unwrap().id.clone();
    assert!(p.comments.len() == 2 && p.comments.iter().all(|c| c.target == CommentTarget::Event(left.clone())));
    let s = p.placement(&skill).unwrap();
    assert_eq!((s.time, s.event.as_ref()), (44.0, Some(&left)), "区間の始まりではなく、まわりの攻撃と同じだけ動く");
    // 1つが2つに。もう一度同じログでも増えない
    for _ in 0..2 {
        swap(&mut p, with_autos(0.0, &two));
        assert_eq!(autos(&p), two);
        assert_eq!((p.comments.len(), p.placement(&skill).unwrap().time), (2, 42.0));
    }
}

#[test]
fn edited_autos_stay_and_do_not_leave_a_twin() {
    let mut p = with_autos(0.0, &[(22.0, 48.0)]);
    let id = p.events.iter().find(|e| e.is_autos()).unwrap().id.clone();
    let e = p.event_mut(&id).unwrap();
    (e.name, e.autos) = ("通常攻撃".into(), Some(crate::Autos { secs: 20.0, count: 9 }));
    // 長さを直した区間は、始まりもログの区間に合わせない（まわりの攻撃と動く）
    for runs in [[(23.0, 47.0)], [(21.0, 49.0)]] {
        swap(&mut p, with_autos(0.0, &runs));
        assert_eq!(autos(&p), [(22.0, 42.0)]);
        let e = p.event(&id).unwrap();
        assert_eq!((e.name.as_str(), e.autos.unwrap().count), ("通常攻撃", 9));
    }
    // 区間を持たない前の版の軽減表には、足される
    let mut p = log(&THREE);
    swap(&mut p, with_autos(0.0, &[(22.0, 48.0)]));
    assert_eq!((autos(&p), p.events.len()), (vec![(22.0, 48.0)], 4));
}

/// 人が2つを1つにまとめた・長さを直した区間は、ログの切れ目がどう違っても動かず、中にある区間は足されない
#[test]
fn merged_autos_stay_where_they_are() {
    for logged in [vec![(22.0, 33.0), (42.0, 50.0)], vec![(22.0, 33.0), (42.0, 56.0)], vec![(22.0, 30.0), (39.0, 50.0)], vec![(40.0, 40.0)]]
    {
        let mut p = with_autos(0.0, &[(22.0, 48.0)]);
        let id = p.events.iter().find(|e| e.is_autos()).unwrap().id.clone();
        p.event_mut(&id).unwrap().autos = Some(crate::Autos { secs: 34.0, count: 12 });
        for late in [0.0, 3.0] {
            let runs: Vec<_> = logged.iter().map(|(a, b)| (a + late, b + late)).collect();
            swap(&mut p, with_autos(late, &runs));
            assert_eq!(autos(&p), [(22.0 + late, 56.0 + late)], "{logged:?}");
        }
        // 離れた区間は、足される
        swap(&mut p, with_autos(3.0, &[(25.0, 59.0), (70.0, 75.0)]));
        assert_eq!(autos(&p).len(), 2);
    }
}

/// 延ばした区間が次の区間に届いていても、次の区間は消えない
#[test]
fn a_longer_run_does_not_take_the_next_one() {
    let runs = [(22.0, 24.0), (42.0, 78.0)];
    let mut p = with_autos(0.0, &runs);
    let id = p.events.iter().find(|e| e.is_autos()).unwrap().id.clone();
    p.event_mut(&id).unwrap().autos = Some(crate::Autos { secs: 26.0, count: 9 });
    for _ in 0..2 {
        swap(&mut p, with_autos(0.0, &runs));
        assert_eq!(autos(&p), [(22.0, 48.0), (42.0, 78.0)]);
        assert_eq!(p.event(&id).unwrap().time, 22.0);
    }
}

/// 区間は、照合・ボスの見分け・ずれの測り方に入らない
#[test]
fn autos_do_not_change_the_comparison() {
    let (mut plan, mut pull) = (log(&THREE), late());
    plan.add_placement("m1", "reprisal", 49.0);
    pull.add_placement("m1", "reprisal", 51.0);
    let plain = compare_with_log(&plan, &pull);
    let (mut plan2, mut pull2) = (with_autos(0.0, &[(22.0, 48.0)]), with_autos(2.0, &[(30.0, 45.0), (84.0, 99.0)]));
    plan2.add_placement("m1", "reprisal", 49.0);
    pull2.add_placement("m1", "reprisal", 51.0);
    let r = compare_with_log(&plan2, &pull2);
    assert_eq!((r.deviations, r.until), (plain.deviations, plain.until));
    assert_eq!(same_boss(&with_autos(0.0, &[(22.0, 48.0)]), &log(&[("別", 20.0, true), ("技", 80.0, true)])), Some(false));
    assert!(shortfalls(&plan2, &SkillBook::bundled()).iter().all(|e| !e.is_autos()));
}

/// 前半でワイプしたログで決めた表に、最後までのログを入れる: 決めたところはそのまま、後半は攻撃だけが増える
#[test]
fn a_log_that_goes_further_only_adds_the_attacks_after_it() {
    let book = SkillBook::bundled();
    let mut p = log(&THREE[..2]);
    // 自分たちのジョブに替えて、軽減とコメントを決めた
    p.set_member_job(&book, "m1", "WAR");
    let skill = p.add_placement("m1", "reprisal", 49.0);
    p.add_comment(CommentTarget::Placement(skill), "MT", "ここで");
    let mut full = late();
    full.members[0].job = "DRK".into();
    full.add_placement("m1", "reprisal", 81.0);
    assert_eq!(swap(&mut p, full), Replaced { moved: 1, ..Default::default() });
    let jobs: Vec<_> = p.members.iter().map(|m| (m.job.as_str(), m.name.as_str())).collect();
    assert_eq!(jobs, [("WAR", "戦士")]);
    let placed: Vec<_> = p.placements.iter().map(|x| (x.skill_id.as_str(), x.time)).collect();
    assert_eq!((placed, p.comments.len()), (vec![("reprisal", 51.0)], 1), "ログの人の軽減は入らない");
    assert_eq!(p.events.iter().map(|e| e.time).collect::<Vec<_>>(), [22.0, 52.0, 82.0]);
}

/// ジョブを替えて外れているスキルも、外していないときと同じに動く
#[test]
fn parked_skills_move_with_the_attacks() {
    let book = SkillBook::bundled();
    let mut placed = log(&THREE);
    let skill = placed.add_placement("m1", "pld_hallowed", 49.0);
    placed.add_comment(CommentTarget::Placement(skill), "MT", "ここで");
    let mut off = placed.clone();
    off.set_member_job(&book, "m1", "WAR");
    assert!(off.placements.is_empty());
    assert_eq!(swap(&mut placed, late()), swap(&mut off, late()));
    assert!(off.placements.is_empty(), "戦士のあいだは外れたまま");
    off.set_member_job(&book, "m1", "PLD");
    assert_eq!(off.placements[0].time, 51.0);
    assert_eq!((&off.placements, &off.comments), (&placed.placements, &placed.comments));
}
