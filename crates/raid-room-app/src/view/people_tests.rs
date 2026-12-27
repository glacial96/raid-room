//! 部屋の人と軽減表の枠の結び付き（改名・交代・枠の削除）のテスト（docs/specs/sheet-sync.md の 5.12）

use gpui_kit::TestAppContext;
use raid_room_sheets::RoomReport;
use raid_room_store::SyncedState;

use super::room_tests::{set_text, synced};
use super::sheets::{Sent, SentPlan};
use super::tests::{click, frame, has, in_room, open, small_plan};
use super::{PlannerView, Selection};

fn person(id: &str, name: &str, job: &str) -> raid_room_core::Person {
    raid_room_core::Person { id: id.into(), name: name.into(), job: job.into() }
}

/// 部屋には MT・H1・D1 がいて、開いている軽減表には MT と H1 が入っている。MT は出欠に答えている
fn room_of_three(v: &mut PlannerView) {
    in_room(v);
    v.room.people = vec![person("a", "MT", "暗黒騎士"), person("b", "H1", "白魔道士"), person("c", "D1", "忍者")];
    let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
    v.room.schedule.set_reply(&day, "MT", Some(raid_room_core::Attend::Yes));
    v.save_room();
    v.follow_room();
    let synced = SyncedState { spreadsheet_id: "sheet".into(), plan_json: v.plan.to_json() };
    v.meta.synced = Some(synced);
    v.storage.save_meta(&v.plan_id, &v.meta);
    v.refresh_plan_list();
}

/// 枠の人は、部屋のほかのメンバーと入れ替えられる。前の人の名前が変わったことにはしない
#[gpui_kit::test]
fn a_seat_is_given_to_another_member_of_the_room(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        room_of_three(v);
        v.ui.me.insert("sheet".into(), "MT".into());
        v.selection = Selection::Member("m1".into());
    });
    frame(cx, window);
    assert!(!has(cx, window, "swap-H1"), "もう入っている人は出さない");
    click(cx, window, "swap-D1");
    frame(cx, window);
    assert!(has(cx, window, "swap-MT") && !has(cx, window, "swap-D1"), "替わった人を戻せる");
    view.update(cx, |v, cx| {
        assert_eq!((v.plan.members[0].name.as_str(), v.plan.members[0].job.as_str()), ("D1", "NIN"));
        assert_eq!(v.schedule_members(), ["MT", "H1", "D1"]);
        assert_eq!(v.my_name(), Some("MT"));
        assert!(v.room.schedule.sessions[0].replies.contains_key("MT"));
        // 同期しても、MT が D1 になったことにはならない
        let sent = SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true };
        let report = RoomReport {
            title: "固定A".into(),
            schedule: Some(v.room.schedule.clone()),
            people: Some(v.room.people.clone()),
            ..Default::default()
        };
        synced(v, "sheet", vec![sent], report, cx);
        assert_eq!(v.my_name(), Some("MT"));
        assert!(v.room.schedule.sessions[0].replies.contains_key("MT"));
    });
}

/// 名前の欄に、部屋のほかの人の名前を入れたら交代。いない名前なら、その人の名前が変わる
#[gpui_kit::test]
fn typing_a_name_is_a_swap_only_for_a_known_member(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| room_of_three(v));
    let rename = |cx: &mut TestAppContext, name: &'static str| {
        view.update(cx, |v, _| v.selection = Selection::Member("m1".into()));
        frame(cx, window);
        let input = view.read_with(cx, |v, _| v.member_name.input.clone());
        set_text(cx, window, input, name);
        view.update(cx, |v, cx| {
            v.commit_member_name(cx);
            assert_eq!(v.status.contains("部屋のメンバー「MT」の名前を"), name == "ST", "{}", v.status);
            let replies = &v.room.schedule.sessions[0].replies;
            (replies.keys().cloned().collect::<Vec<_>>(), v.schedule_members())
        })
    };
    assert_eq!(rename(cx, "D1"), (vec!["MT".to_string()], vec!["MT".to_string(), "H1".into(), "D1".into()]));
    view.update(cx, |v, cx| v.undo(cx));
    assert_eq!(rename(cx, "ST"), (vec!["ST".to_string()], vec!["ST".to_string(), "H1".into(), "D1".into()]));
}

/// 名前の欄で交代しても、交代のボタンと同じ（ジョブはその人のもの、前の人の最大 HP は消す）。
/// まだ同期していない人とも交代できる
#[gpui_kit::test]
fn typing_a_known_name_is_the_same_as_the_swap_button(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        room_of_three(v);
        v.plan.members[0].max_hp = Some(200_000);
        v.room_people.push(person("", "助っ人", "賢者"));
        v.selection = Selection::Member("m1".into());
    });
    frame(cx, window);
    assert!(has(cx, window, "swap-D1") && has(cx, window, "swap-助っ人"));
    let input = view.read_with(cx, |v, _| v.member_name.input.clone());
    set_text(cx, window, input, "D1");
    view.update(cx, |v, cx| {
        v.commit_member_name(cx);
        let m = &v.plan.members[0];
        assert_eq!((m.name.as_str(), m.job.as_str(), m.max_hp), ("D1", "NIN", None));
    });
}

/// ログで置き換えた軽減表には、部屋の人の名前が入る。枠は前のものの改名にならない
#[gpui_kit::test]
fn a_log_that_replaces_the_plan_keeps_the_people(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mut log = small_plan();
        for (m, (name, job)) in log.members.iter_mut().zip([("ログの人", "NIN"), ("ログの人2", "WHM")]) {
            (m.name, m.job) = (name.into(), job.into());
        }
        let old = v.plan.clone();
        v.apply_import(log, super::ImportMode::Replace, cx);
        assert_eq!((v.plan.members[0].name.as_str(), v.plan.members[1].name.as_str()), ("D1", "H1"));
        assert!(old.renames_to(&v.plan).is_empty());
        assert!(v.plan.placements.iter().all(|p| v.plan.member(&p.member_id).is_some()));
    });
}

/// ログを取り込み直しても、メンバーが前の攻撃に書いたメモは、同じ番号の別の攻撃に付かない
#[gpui_kit::test]
fn a_memo_does_not_move_to_another_attack_when_a_log_is_imported_again(cx: &mut TestAppContext) {
    use raid_room_core::CommentTarget;
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.apply_import(small_plan(), super::ImportMode::Replace, cx);
        let before = v.plan.clone();
        // メンバーが攻撃にメモを書くあいだに、別のログを取り込む
        let mut theirs = before.clone().with_id_salt("s");
        theirs.add_comment(CommentTarget::Event(before.events[0].id.clone()), "H1", "散開");
        let mut log = small_plan();
        log.events[0].name = "別の攻撃".into();
        v.apply_import(log.clone(), super::ImportMode::Replace, cx);
        let (merged, _) = raid_room_sheets::rebase_plan(&v.skills, &before, &v.plan, &theirs).unwrap();
        assert_eq!(merged.events.len(), log.events.len());
        assert_eq!(merged.comments.iter().map(|c| (c.body.as_str(), &c.target)).collect::<Vec<_>>(), [("散開", &CommentTarget::Plan)]);
        // 「元に戻す」のあとに取り込み直しても、前の取り込みと同じ番号にならない
        let ids = |v: &PlannerView| v.plan.events.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        let second = ids(v);
        v.undo(cx);
        v.apply_import(log, super::ImportMode::Replace, cx);
        assert!(ids(v).iter().all(|id| !second.contains(id)));
    });
}

/// 同期を待つあいだに直した「自分」の名前は、取り込んだあとも直したまま。次の同期で書く
#[gpui_kit::test]
fn a_name_changed_during_a_sync_is_kept(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.ui.me.insert("sheet".into(), "MT".into());
        let there = v.room.schedule.clone();
        let sent = Sent {
            sheet: "sheet".into(),
            schedule: there.clone(),
            plans: vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: true }],
            ..Default::default()
        };
        v.name_seat("m1", "まあ".into(), cx);
        let mut people = v.room.people.clone();
        people[1].name = "H9".into();
        let report = RoomReport { title: "固定A".into(), schedule: Some(there), people: Some(people), ..Default::default() };
        v.room_synced(report, sent, cx);
        assert_eq!(v.my_name(), Some("まあ"));
        assert_eq!(v.room.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["まあ"]);
        assert_eq!(v.plan.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["まあ", "H9"]);
        assert_eq!(v.schedule_members(), ["まあ", "H9", "D1"]);
        assert!(v.room.names.len() == 1 && v.room_dirty());
    });
}

/// 直した名前は、元に戻すと、出欠と「自分」も戻る。替わった人の枠は、その人の今の名前になる
#[gpui_kit::test]
fn undoing_a_rename_or_a_swap_follows_the_person(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.ui.me.insert("sheet".into(), "MT".into());
        let reply = |v: &PlannerView| v.room.schedule.sessions[0].replies.keys().cloned().collect::<Vec<_>>();
        v.name_seat("m1", "まあ".into(), cx);
        assert_eq!((reply(v), v.my_name()), (vec!["まあ".to_string()], Some("まあ")));
        // 直したあとに交代しても、直した名前と出欠は本人のもの
        v.name_seat("m1", "D1".into(), cx);
        assert_eq!((reply(v), v.schedule_members()), (vec!["まあ".into()], vec!["まあ".into(), "H1".into(), "D1".into()]));
        v.undo(cx);
        assert_eq!((v.plan.members[0].name.as_str(), reply(v)), ("まあ", vec!["まあ".into()]));
        v.undo(cx);
        assert_eq!((v.plan.members[0].name.as_str(), reply(v), v.my_name()), ("MT", vec!["MT".into()], Some("MT")));
        assert!(v.room.names.is_empty());
        v.redo(cx);
        v.redo(cx);
        assert_eq!((v.plan.members[0].name.as_str(), reply(v), v.my_name()), ("D1", vec!["まあ".into()], Some("まあ")));
    });
}

/// 枠を消した人は、ほかの軽減表にもいなければ、部屋のメンバーからも外れる。元に戻せば戻る。交代しただけなら残る
#[gpui_kit::test]
fn a_removed_seat_takes_the_person_out_of_the_room(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.remove_member("m2", cx);
        v.refresh_plan_list();
        assert_eq!((v.schedule_members(), v.room.left.clone()), (vec!["MT".to_string(), "D1".into()], vec!["b".to_string()]));
        assert!(v.room_dirty());
        v.undo(cx);
        v.refresh_plan_list();
        assert_eq!((v.schedule_members().len(), v.room.left.len()), (3, 0));
        v.name_seat("m2", "D1".into(), cx);
        assert_eq!((v.schedule_members().len(), v.room.left.len()), (3, 0));
        // もう入っている人の名前にはできない
        v.name_seat("m2", "MT".into(), cx);
        assert_eq!(v.plan.members[1].name, "D1");
        assert!(v.status.contains("もうこの軽減表に参加"), "{}", v.status);
    });
}

/// シートでメンバーの名前が変わったら、出欠と「自分」も変わる。どの軽減表にも入っていない人でも
#[gpui_kit::test]
fn a_member_renamed_in_the_sheet_keeps_the_replies(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let day = v.room.schedule.sessions[0].id.clone();
        v.room.schedule.set_reply(&day, "D1", Some(raid_room_core::Attend::No));
        v.ui.me.insert("sheet".into(), "D1".into());
        let mut there = v.room.schedule.clone();
        there.rename_members(&[("D1".into(), "D9".into())]);
        let mut people = v.room.people.clone();
        people[2].name = "D9".into();
        let report = RoomReport { title: "固定A".into(), schedule: Some(there), people: Some(people), ..Default::default() };
        synced(v, "sheet", Vec::new(), report, cx);
        assert_eq!(v.my_name(), Some("D9"));
        assert_eq!(v.schedule_members(), ["MT", "H1", "D9"]);
        assert_eq!(v.room.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["D9", "MT"]);
        assert_eq!(v.storage.load_room("sheet").people[2].name, "D9", "次に開いても覚えている");
    });
}

/// 新しい軽減表には、部屋のメンバーがロールに合わせて入る。「自分だけ」はひな形のまま
#[gpui_kit::test]
fn a_new_plan_starts_with_the_members_of_the_room(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.new_plan(4, cx);
        assert_eq!(v.plan.members, raid_room_core::blank_plan(4, "").members);
        assert!(v.open_plan(v.plan_list.iter().find(|p| p.title == "テスト").unwrap().id.clone(), small_plan(), cx));
        room_of_three(v);
        v.new_plan(4, cx);
        let seats: Vec<_> = v.plan.members.iter().map(|m| (m.name.as_str(), m.job.as_str())).collect();
        assert_eq!(seats, [("MT", "DRK"), ("H1", "WHM"), ("D1", "NIN"), ("D2", "")]);
    });
}

/// 初めて人の ID が付く同期（作ったばかりの部屋）を待つあいだに直した名前・交代・消した枠は、そのまま残る
#[gpui_kit::test]
fn edits_during_the_first_sync_are_kept(cx: &mut TestAppContext) {
    for what in ["改名", "交代", "削除", "ジョブ", "前に改名"] {
        let (_, view) = open(cx, small_plan());
        view.update(cx, |v, cx| {
            in_room(v);
            let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
            v.room.schedule.set_reply(&day, "MT", Some(raid_room_core::Attend::Yes));
            v.ui.me.insert("sheet".into(), "MT".into());
            if what == "前に改名" {
                v.name_seat("m1", "まあ".into(), cx);
            }
            let there = v.room.schedule.clone();
            let sent = Sent {
                sheet: "sheet".into(),
                schedule: there.clone(),
                plans: vec![SentPlan { id: v.plan_id.clone(), plan: v.plan.clone(), had_base: false }],
                ..Default::default()
            };
            let people = vec![person("a", &v.plan.members[0].name, "暗黒騎士"), person("b", "H1", "白魔道士"), person("c", "D1", "忍者")];
            let mut done = v.plan.clone();
            assert!(done.follow_people(&people));
            match what {
                "改名" => v.name_seat("m1", "まあ".into(), cx),
                "交代" => v.replace_member("m1", &person("", "D1", "忍者"), cx),
                "削除" => v.remove_member("m2", cx),
                "ジョブ" => v.set_member_job("m2", "SGE", cx),
                _ => {}
            }
            let report = raid_room_sheets::SyncReport {
                plan_id: "p".into(),
                sheet_title: String::new(),
                plan: done,
                schedule: there.clone(),
                people: people.clone(),
                sheet_edits: Default::default(),
                notes: Vec::new(),
                pending: Vec::new(),
            };
            let report = RoomReport {
                title: "固定A".into(),
                plans: vec![raid_room_sheets::TakenPlan { key: Some(v.plan_id.clone()), report }],
                schedule: Some(there),
                people: Some(people),
                ..Default::default()
            };
            v.room_synced(report, sent, cx);
            assert!(v.sheets.warnings.is_empty(), "{what} {:?}", v.sheets.warnings);
            let seats: Vec<_> = v.plan.members.iter().map(|m| (m.person.as_str(), m.name.as_str(), m.job.as_str())).collect();
            let replies: Vec<_> = v.room.schedule.sessions[0].replies.keys().map(String::as_str).collect();
            let me = v.my_name().unwrap();
            match what {
                "改名" => assert_eq!((seats[0], replies, me), (("a", "まあ", "DRK"), vec!["まあ"], "まあ")),
                "交代" => assert_eq!((seats[0], replies, me), (("c", "D1", "NIN"), vec!["MT"], "MT")),
                "削除" => assert_eq!((seats.len(), v.room.left.clone()), (1, vec!["b".to_string()])),
                "ジョブ" => assert_eq!(seats[1], ("b", "H1", "SGE")),
                _ => {
                    // 同期の前に直した名前も、元に戻せる
                    v.undo(cx);
                    let seat = &v.plan.members[0];
                    assert_eq!((seat.person.as_str(), seat.name.as_str(), v.my_name()), ("a", "MT", Some("MT")));
                    assert_eq!(v.room.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["MT"]);
                }
            }
        });
    }
}

/// 枠を消したばかりの人の名前を、ほかの枠に書いたら、その人との交代
#[gpui_kit::test]
fn typing_the_name_of_someone_just_removed_is_a_swap(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.remove_member("m2", cx);
        v.refresh_plan_list();
        v.name_seat("m1", "H1".into(), cx);
        assert_eq!((v.plan.members[0].person.as_str(), v.plan.members[0].job.as_str()), ("b", "WHM"));
        assert!(v.room.names.is_empty() && v.room.left.is_empty());
        assert!(v.room.schedule.sessions[0].replies.contains_key("MT"));
    });
}

/// ログで置き換えて増えた枠を元に戻しても、その人は部屋から外れない
#[gpui_kit::test]
fn undoing_a_replace_keeps_the_people(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mut log = small_plan();
        log.members.push(raid_room_core::Member::with_job("m3", "だれか", "NIN"));
        v.apply_import(log, super::ImportMode::Replace, cx);
        assert_eq!(v.plan.members.len(), 3);
        v.undo(cx);
        assert_eq!((v.plan.members.len(), v.room.left.len()), (2, 0));
    });
}

/// ウィンドウが2つのとき: 1つが同期するあいだに、もう1つで同じ人の名前をまた直した。前の名前のまま答えた出欠も、同じ人のもの
#[gpui_kit::test]
fn names_changed_in_two_windows_meet(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        v.name_seat("m1", "X".into(), cx);
        // もう1つのウィンドウが X を Z に直す
        let mut other = v.storage.load_room("sheet");
        other.names.insert("a".into(), "Z".into());
        other.schedule.rename_members(&[("X".into(), "Z".into())]);
        v.storage.save_room("sheet", &other).unwrap();
        // このウィンドウは X を書き終えて、X のまま答えを直す
        v.room.people[0].name = "X".into();
        v.room.names.clear();
        let day = v.room.schedule.sessions[0].id.clone();
        v.room.schedule.set_reply(&day, "X", Some(raid_room_core::Attend::No));
        v.save_room();
        let replies = &v.room.schedule.sessions[0].replies;
        assert_eq!((replies.len(), replies["Z"].status), (1, raid_room_core::Attend::No));
        assert_eq!((v.shown_people()[0].name.as_str(), v.plan.members[0].name.as_str()), ("Z", "Z"));
    });
}

/// もう1つのウィンドウが改名したあとに枠を消しても・交代しても・改名しても、元に戻せる
#[gpui_kit::test]
fn edits_after_a_rename_in_another_window_can_be_undone(cx: &mut TestAppContext) {
    for what in ["削除", "交代", "改名"] {
        let (_, view) = open(cx, small_plan());
        view.update(cx, |v, cx| {
            room_of_three(v);
            let mut other = v.storage.load_room("sheet");
            other.names.insert("a".into(), "X".into());
            other.schedule.rename_members(&[("MT".into(), "X".into())]);
            v.storage.save_room("sheet", &other).unwrap();
            let (seats, placed) = (v.plan.members.clone(), v.plan.placements.len());
            match what {
                "削除" => v.remove_member("m2", cx),
                "交代" => v.replace_member("m2", &person("c", "D1", "忍者"), cx),
                _ => v.name_seat("m2", "Y".into(), cx),
            }
            assert_eq!(v.schedule_members().iter().filter(|n| *n == "MT").count(), 0, "{what}");
            v.undo(cx);
            assert_eq!((v.plan.members[1].clone(), v.plan.placements.len()), (seats[1].clone(), placed), "{what}");
            assert_eq!(v.plan.members[0].name, "X");
            assert!(v.room.left.is_empty() && !v.room.names.contains_key("b"), "{what}");
        });
    }
}

/// もう1つのウィンドウが初めて同期したあと、こちらの交代は交代のまま・消した枠は消えたまま合わさる
#[gpui_kit::test]
fn a_first_sync_in_another_window_keeps_the_swap(cx: &mut TestAppContext) {
    for what in ["交代", "削除", "改名"] {
        let (_, view) = open(cx, small_plan());
        view.update(cx, |v, cx| {
            in_room(v);
            let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
            v.room.schedule.set_reply(&day, "D1", Some(raid_room_core::Attend::No));
            v.changed(cx);
            v.save_room();
            let mut other = v.storage.load_room("sheet");
            other.people = vec![person("a", "MT", "暗黒騎士"), person("b", "H1", "白魔道士"), person("c", "D1", "忍者")];
            let mut there = v.plan.clone();
            there.follow_people(&other.people);
            v.storage.save_room("sheet", &other).unwrap();
            v.storage.save_plan_file(&v.plan_id, &there).unwrap();
            match what {
                "交代" => v.replace_member("m1", &person("", "D1", "忍者"), cx),
                "削除" => v.remove_member("m2", cx),
                _ => v.name_seat("m1", "Y".into(), cx),
            }
            let notes = v.merge_disk(cx).unwrap();
            assert!(notes.is_empty(), "{what} {notes:?}");
            let seats: Vec<_> = v.plan.members.iter().map(|m| (m.person.as_str(), m.name.as_str())).collect();
            assert!(v.room.schedule.sessions[0].replies.contains_key("D1"));
            match what {
                "交代" => assert_eq!((seats[0], v.room.names.len()), (("c", "D1"), 0)),
                "削除" => assert_eq!((seats, v.room.left.clone()), (vec![("a", "MT")], vec!["b".to_string()])),
                _ => assert_eq!((seats[0], v.room.names["a"].as_str()), (("a", "Y"), "Y")),
            }
        });
    }
}

/// 「自分だけ」から出した軽減表に部屋の人と同じ名前の枠があり、それを直しても、本人の出欠は本人のまま
#[gpui_kit::test]
fn renaming_a_seat_with_a_borrowed_name_leaves_the_replies(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mut twin = raid_room_core::Member::with_job("m9", "MT", "NIN");
        twin.person.clear();
        v.plan.members.push(twin);
        v.name_seat("m9", "助っ人".into(), cx);
        assert_eq!(v.plan.members[2].name, "助っ人");
        assert_eq!(v.room.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["MT"]);
    });
}
