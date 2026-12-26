//! 交代・改名・途中で止まる同期を、でたらめな順に重ねる。出欠は同じ人に付いたまま、消していない人は部屋にいる
//! （docs/specs/sheet-sync.md の 5.12）。

use raid_room_core::{Attend, CommentTarget, Reply};

use super::fake::FakeSheets;
use super::room_tests::Pc;
use super::roster_tests::{assert_quiet, people, pick, plan, set_member, two_groups};
use super::*;
use crate::layout::KEY_ROW;

/// 決まった順のでたらめ
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
}

/// 1回の同期。`dies` 回目の通信で途切れる（None なら最後まで）。ぶつかったら、どちらかを選ぶ
fn sync_once(s: &FakeSheets, pc: &mut Pc, dice: &mut Dice, dies: Option<usize>) {
    let mut n = 0;
    s.on_request(dies.map(|at| -> Box<dyn FnMut(&FakeSheets) -> bool + Send> {
        Box::new(move |_| {
            n += 1;
            n <= at
        })
    }));
    let mut choices = None;
    for _ in 0..6 {
        let r = pc.try_sync(s, choices.take());
        match r.map(|r| r.stop) {
            Ok(Some(RoomStop::Conflicts { key, conflicts })) => {
                let pick = |c: Conflict| (c.key, [Choice::Local, Choice::Remote][dice.roll(2)]);
                choices = Some((key, conflicts.into_iter().map(pick).collect()));
            }
            Ok(None) => break,
            other => {
                assert!(dies.is_some(), "{other:?}");
                break;
            }
        }
    }
    s.on_request(None);
    // 途中で終わったアプリの印は、時間が切れたことにする
    s.edit(|b| b.tab(canon::META).cells.retain(|r| r[0] != "lock"));
}

fn play(seed: u64) {
    let (s, mut a, mut b) = two_groups();
    // 一言に、その人の ID を書いておく
    let day = a.schedule.sessions[0].id.clone();
    let all: Vec<String> = a.people.iter().map(|p| p.id.clone()).collect();
    for p in &a.people {
        let i = a.schedule.sessions.iter().position(|x| x.id == day).unwrap();
        a.schedule.sessions[i].replies.insert(p.name.clone(), Reply { status: Attend::Yes, note: p.id.clone() });
    }
    a.ok(&s);
    b.ok(&s);
    let mut pcs = [a, b];
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) + 1);
    let (mut log, mut notes) = (Vec::new(), 0);
    for turn in 0..14 {
        let k = dice.roll(2);
        let (what, plan_id) = (dice.roll(10), ["p1", "p2"][dice.roll(2)]);
        // 2人が同じ人を別の枠に入れてぶつかると、枠は1つにまとまる
        let at = dice.roll(pcs[k].plan(plan_id).members.len());
        let shown = pcs[k].shown();
        let who = shown[dice.roll(shown.len())].clone();
        match what {
            0 | 1 => {
                // 空いた名前を、ほかの人に付けることもある
                let free = ["MT", "ST", "H1"].into_iter().find(|n| shown.iter().all(|p| p.name != *n));
                let new = free.filter(|_| dice.roll(2) == 0).map_or_else(|| format!("N{turn}"), str::to_string);
                log.push(format!("{turn}: PC{k} で {} を {new} に改名", who.name));
                pcs[k].rename(&who.name, &new);
            }
            2 | 3 => {
                let pc = &mut pcs[k];
                if pc.plan(plan_id).members.iter().all(|m| m.person != who.id) {
                    log.push(format!("{turn}: PC{k} の {plan_id} の {at} 番目を {} と交代", who.name));
                    pc.swap(plan_id, at, &who.name);
                }
            }
            4 => {
                let sheet = people(&s);
                let (name, _) = &sheet[dice.roll(sheet.len())];
                log.push(format!("{turn}: シートで {name} を N{turn} に改名"));
                set_member(&s, name, crate::roster::R_NAME, &format!("N{turn}"));
            }
            5 => {
                let sheet = people(&s);
                let (name, job) = &sheet[dice.roll(sheet.len())];
                let slot = pcs[k].plan(plan_id).members[at].id.clone();
                log.push(format!("{turn}: シートの {plan_id} の {slot} を {name} に"));
                let there = s.book().tab(["1組", "2組"][(plan_id == "p2") as usize]).cells[KEY_ROW]
                    .iter()
                    .any(|c| c.as_str().is_some_and(|c| c.starts_with(&format!("{slot}|"))));
                if there {
                    pick(&s, ["1組", "2組"][(plan_id == "p2") as usize], &slot, &format!("{name} {job}"));
                }
            }
            6 => {
                notes += 1;
                let member = pcs[k].plan(plan_id).members[at].id.clone();
                let target = CommentTarget::Member { member, time: 10.0 + turn as f32 };
                pcs[k].plan(plan_id).add_comment(target, "app", &format!("<{notes}>"));
            }
            7 if pcs[k].plans.len() < 4 => {
                // まだ同期していない、新しい軽減表
                let jobs = shown.iter().take(4).map(|p| (p.name.as_str(), "PLD")).collect::<Vec<_>>();
                let id = format!("x{turn}");
                log.push(format!("{turn}: PC{k} で {id} を追加"));
                let mut new = plan(&id, &jobs);
                new.follow_people(&shown);
                pcs[k].plans.push((id.clone(), new, None, id));
            }
            _ => {
                let dies = (dice.roll(3) > 0).then(|| dice.roll(14));
                log.push(format!("{turn}: PC{k} を同期 {dies:?}"));
                let pc = &mut pcs[k];
                sync_once(&s, pc, &mut dice, dies);
            }
        }
    }
    let [mut a, mut b] = pcs;
    for _ in 0..2 {
        sync_once(&s, &mut a, &mut dice, None);
        sync_once(&s, &mut b, &mut dice, None);
    }
    let story = || format!("seed {seed}\n{}\n", log.join("\n"));
    let replies = &a.schedule.sessions[0].replies;
    for id in &all {
        let p = a.people.iter().find(|p| p.id == *id).unwrap_or_else(|| panic!("{id} が部屋にいない: {:?}\n{}", a.people, story()));
        let note = replies.get(&p.name).map(|r| r.note.as_str());
        assert_eq!(note, Some(id.as_str()), "{} の出欠\n{replies:?}\n{:?}\n{}", p.name, a.people, story());
    }
    assert_eq!((replies.len(), a.people.len()), (all.len(), all.len()), "{replies:?}\n{:?}\n{}", a.people, story());
    let bodies: usize = a.plans.iter().map(|p| p.1.comments.len()).sum();
    assert_eq!(bodies, notes, "コメントの数\n{}", story());
    for (_, p, ..) in &a.plans {
        for m in &p.members {
            assert!(a.people.iter().any(|x| x.id == m.person && x.name == m.name), "{m:?} {:?}\n{}", a.people, story());
            assert_eq!(p.members.iter().filter(|x| x.person == m.person).count(), 1, "{:?}\n{}", p.members, story());
        }
    }
    assert_eq!((&a.schedule, &a.people), (&b.schedule, &b.people), "{}", story());
    // もう変わらない（前の名前で選ばれた見出しは、直されるまで知らせが残る）
    let state = |pc: &Pc| (pc.people.clone(), pc.schedule.clone(), pc.plans.iter().map(|p| p.1.to_json()).collect::<Vec<_>>());
    let last = state(&a);
    a.ok(&s);
    b.ok(&s);
    a.ok(&s);
    assert!(state(&a) == last, "{}", story());
}

/// 同期を直したら、種を 200 くらいまで広げて1度確かめる（ふだんは時間がかかるので少しだけ）
#[test]
fn replies_follow_the_person_under_random_swaps_and_renames() {
    (1..=5).for_each(play);
}

#[test]
fn replies_follow_the_person_under_more_random_swaps() {
    // 前に見つかった、同じ人を2つの枠に入れるのと、途中で止まるのが重なる順
    [25, 34, 68, 72].into_iter().for_each(play);
}

/// アプリとシートで、同じ人を違う名前に直した。どちらを選んでも、出欠は選んだ名前で1つ残る
#[test]
fn a_rename_on_both_sides_keeps_the_reply_under_the_chosen_name() {
    for (choice, name) in [(Choice::Local, "アプリ"), (Choice::Remote, "シート")] {
        let (s, mut a, mut b) = two_groups();
        let day = a.schedule.sessions[0].id.clone();
        a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
        a.ok(&s);
        a.rename("MT", "アプリ");
        set_member(&s, "MT", crate::roster::R_NAME, "シート");
        let Some(RoomStop::Conflicts { key, conflicts }) = a.try_sync(&s, None).unwrap().stop else { panic!("ぶつからない") };
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        let r = a.try_sync(&s, Some((key, HashMap::from([(conflicts[0].key.clone(), choice)])))).unwrap();
        assert!(r.stop.is_none(), "{r:?}");
        b.ok(&s);
        for pc in [&mut a, &mut b] {
            assert_eq!(pc.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), [name]);
            assert_eq!(pc.plan("p1").members[0].name, name);
        }
    }
}

/// 2人がその枠に違う人を入れたら、だれにするかを1度だけ選ぶ。選んだ人の名前・ジョブ・最大 HP が1組で残る
#[test]
fn a_seat_given_to_two_people_is_one_conflict() {
    for (choice, seat) in [(Choice::Local, ("ST", "WAR", Some(210_000))), (Choice::Remote, ("D4", "BLM", None))] {
        let (s, mut a, mut b) = two_groups();
        a.plan("p1").members[0].max_hp = Some(200_000);
        a.ok(&s);
        b.ok(&s);
        a.swap("p1", 0, "D4");
        a.plan("p1").members[0].job = "BLM".into();
        a.ok(&s);
        b.swap("p1", 0, "ST");
        (b.plan("p1").members[0].job, b.plan("p1").members[0].max_hp) = ("WAR".into(), Some(210_000));
        let Some(RoomStop::Conflicts { key, conflicts }) = b.try_sync(&s, None).unwrap().stop else { panic!("ぶつからない") };
        let shown: Vec<_> = conflicts.iter().map(|c| (c.local.as_str(), c.remote.as_str())).collect();
        assert_eq!(shown, [("ST", "D4")], "{conflicts:?}");
        let r = b.try_sync(&s, Some((key, HashMap::from([(conflicts[0].key.clone(), choice)])))).unwrap();
        assert!(r.stop.is_none(), "{r:?}");
        let m = &b.plan("p1").members[0];
        assert_eq!((m.name.as_str(), m.job.as_str(), m.max_hp), seat);
        assert_eq!(b.people.len(), 8, "外れた人も部屋には残る");
    }
}

/// 枠を消した人は、ほかの軽減表にいれば部屋に残り、どこにもいなければ外れる。中身を置き換えて外れただけなら残る
#[test]
fn only_a_removed_seat_takes_the_person_out_of_the_room() {
    let (s, mut a, mut b) = two_groups();
    a.swap("p2", 0, "MT");
    a.ok(&s);
    a.leavers = vec![a.id("MT"), a.id("H1")];
    for id in ["m0", "m1"] {
        a.plan("p1").remove_member(id);
    }
    a.ok(&s);
    b.ok(&s);
    assert_eq!(people(&s).into_iter().map(|p| p.0).collect::<Vec<_>>(), ["MT", "D1", "D3", "ST", "H2", "D2", "D4"]);
    // ログで置き換えた
    a.plan("p1").members.clear();
    a.plan("p1").members.push(raid_room_core::Member::with_job("m9", "D2", "DRG"));
    a.ok(&s);
    b.ok(&s);
    assert_eq!(people(&s).len(), 7);
    assert_eq!(b.plan("p1").members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["D2"]);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// だれも入れていない枠は、「メンバー」・「日程」・見出しの候補に出ない。前の作りで「メンバー」に出ていた行は消える
#[test]
fn empty_seats_are_not_listed_as_members() {
    let (s, mut a, mut b) = two_groups();
    let id = a.plan("p1").add_member("枠5", None);
    a.ok(&s);
    let all = |s: &FakeSheets| people(s).into_iter().map(|p| p.0).collect::<Vec<_>>();
    assert_eq!(all(&s).len(), 8, "{:?}", all(&s));
    // 人が入っていた行が空きの枠になっても、書く行の数がずれない（前の作りの「メンバー」と同じ形）
    set_member(&s, "ST", crate::roster::R_NAME, "枠9");
    set_member(&s, "枠9", crate::roster::R_JOB, "空き");
    b.ok(&s);
    a.ok(&s);
    assert_eq!(all(&s), ["MT", "H1", "D1", "D3", "H2", "D2", "D4"]);
    assert!(!s.book().tab("日程").cells[0].iter().any(|c| c.as_str().is_some_and(|c| c.starts_with('枠'))));
    // 人を入れれば出る
    a.plan("p1").members.iter_mut().filter(|m| m.id == id).for_each(|m| m.person.clear());
    a.swap("p1", 4, "D4");
    a.ok(&s);
    b.ok(&s);
    assert_eq!(b.plan("p1").members[4].name, "D4");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 控えにまだ人の ID がなくても、シートで外された枠は外れる（アプリの枠に ID が付いただけなのを、直したことにしない）
#[test]
fn a_seat_removed_in_the_sheet_leaves_even_without_ids_in_the_base() {
    let (s, mut a, mut b) = two_groups();
    for p in &mut b.plans {
        p.1.forget_people();
        p.2.as_mut().unwrap().forget_people();
    }
    pick(&s, "1組", "m1", "");
    a.ok(&s);
    let r = b.ok(&s);
    assert_eq!(b.plan("p1").members.len(), 3, "{r:?}");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 改名して空いた名前を、同じ同期で新しい枠に付けても、元の人と取り違えない（元の人が、その軽減表にいてもいなくても）
#[test]
fn a_freed_name_can_go_to_a_new_seat_in_the_same_sync() {
    for plan in ["p1", "p2"] {
        let (s, mut a, mut b) = two_groups();
        let mt = a.id("MT");
        a.rename("MT", "X");
        a.plan(plan).add_member("MT", None);
        let r = a.ok(&s);
        b.ok(&s);
        let new = b.plan(plan).members.last().unwrap().clone();
        assert_eq!(new.name, "MT", "{plan} {r:?}");
        assert!(new.person != mt && b.id("X") == mt, "{plan}");
        assert_quiet(&s, [&mut a, &mut b]);
    }
}
