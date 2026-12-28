//! 部屋のメンバーの画面と、名前の変わり方（出欠・「自分」・2つのウィンドウ・同期）のテスト

use gpui_kit::{AppContext, TestAppContext};
use raid_room_core::{Attend, Person};
use raid_room_sheets::RoomReport;

use super::room_tests::{set_text, synced};
use super::sheets::Sent;
use super::tests::{click, frame, has, in_room, open, small_plan};
use super::{Mode, PlannerView, Selection};

pub(super) fn person(id: &str, name: &str, jobs: &[&str]) -> Person {
    let mut p = Person { id: id.into(), name: name.into(), ..Default::default() };
    p.set_jobs(jobs.iter().map(|j| j.to_string()).collect());
    p
}

fn names(v: &PlannerView) -> Vec<&str> {
    v.room.members().iter().map(|p| p.name.as_str()).collect()
}

fn answered(v: &PlannerView) -> Vec<&str> {
    v.room.schedule.sessions[0].replies.keys().map(String::as_str).collect()
}

/// 部屋には MT・H1・D1 がいる。MT は出欠に答えていて、この PC の「自分」
fn room_of_three(v: &mut PlannerView) {
    in_room(v);
    v.room.people = vec![person("a", "MT", &["暗黒騎士", "ナイト"]), person("b", "H1", &["白魔道士"]), person("c", "D1", &["忍者"])];
    let day = v.room.schedule.add("2090-01-08", "21:00", "", "t");
    v.room.schedule.set_reply(&day, "MT", Some(Attend::Yes));
    v.room.synced_schedule = Some(v.room.schedule.clone());
    v.ui.me.insert("sheet".into(), "MT".into());
    v.save_room();
}

fn rename(v: &mut PlannerView, id: &str, name: &str, cx: &mut gpui_kit::Context<PlannerView>) {
    v.edit_people(cx, |list| list.iter_mut().find(|p| p.id == id).unwrap().name = name.into());
}

/// 名前を足し、ジョブを3つまで選び、メインを変え、外して、元に戻す
#[gpui_kit::test]
fn members_are_registered_with_their_jobs(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    frame(cx, window);
    click(cx, window, "mode-members");
    let input = view.read_with(cx, |v, _| v.members.add.clone());
    for name in ["MT", "H1", " MT "] {
        set_text(cx, window, input.clone(), name);
        cx.update_window(window.into(), |_, window, cx| view.update(cx, |v, cx| v.add_person(window, cx))).unwrap();
    }
    let id = view.update(cx, |v, _| {
        assert_eq!((names(v), v.schedule_members()), (vec!["MT", "H1"], vec!["MT".to_string(), "H1".into()]));
        assert!(v.status.contains("もういます"), "{}", v.status);
        v.room.members()[0].id.clone()
    });
    frame(cx, window);
    click(cx, window, format!("person-{id}"));
    frame(cx, window);
    for job in ["RDM", "BLM", "SMN", "NIN"] {
        click(cx, window, format!("pjob-{job}"));
        frame(cx, window);
    }
    let jobs = |v: &PlannerView| v.room.members()[0].jobs().cloned().collect::<Vec<_>>();
    view.read_with(cx, |v, _| {
        assert_eq!(jobs(v), ["赤魔道士", "黒魔道士", "召喚士"]);
        assert!(v.status.contains("3つまで"), "{}", v.status);
    });
    click(cx, window, "main-BLM");
    frame(cx, window);
    click(cx, window, "pjob-SMN");
    view.read_with(cx, |v, _| assert_eq!(jobs(v), ["黒魔道士", "赤魔道士"]));
    frame(cx, window);
    click(cx, window, "person-remove");
    view.update(cx, |v, cx| {
        assert_eq!((names(v), v.selection.clone()), (vec!["H1"], Selection::None));
        v.undo_here(cx);
        assert_eq!((names(v), jobs(v).len()), (vec!["MT", "H1"], 2));
        v.undo_here(cx);
        assert_eq!(jobs(v).len(), 3);
        v.redo_here(cx);
        assert_eq!(jobs(v).len(), 2);
        assert_eq!(v.storage.load_room(&v.room_id).members(), v.room.members(), "ファイルにも残る");
        // 軽減表の列は変わらない
        assert_eq!(v.plan.members.len(), 2);
    });
}

/// 名前の欄で直すと、出欠と「自分」も変わる。もういる名前にはできない。元に戻すと戻る
#[gpui_kit::test]
fn a_renamed_member_keeps_the_replies(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, _| {
        room_of_three(v);
        v.mode = Mode::Members;
        v.selection = Selection::Person("a".into());
    });
    frame(cx, window);
    let type_name = |cx: &mut TestAppContext, name: &'static str| {
        let input = view.read_with(cx, |v, _| v.members.name.input.clone());
        set_text(cx, window, input, name);
        view.update(cx, |v, cx| v.commit_person_name(cx));
        frame(cx, window);
    };
    type_name(cx, "D1");
    view.read_with(cx, |v, cx| {
        assert_eq!((names(v), v.members.name.input.read(cx).value().to_string()), (vec!["MT", "H1", "D1"], "MT".into()));
        assert!(v.status.contains("もういる"), "{}", v.status);
    });
    type_name(cx, "まあ");
    view.update(cx, |v, cx| {
        assert_eq!((names(v), answered(v), v.my_name()), (vec!["まあ", "H1", "D1"], vec!["まあ"], Some("まあ")));
        assert!(v.room_dirty());
        v.undo_here(cx);
        assert_eq!((names(v), answered(v), v.my_name()), (vec!["MT", "H1", "D1"], vec!["MT"], Some("MT")));
        assert!(!v.room.unsynced());
    });
}

/// 「自分」の列は、日程で選んだ人のジョブから決まる（メイン、サブの順）。軽減表で選べば、その列
#[gpui_kit::test]
fn my_column_follows_my_jobs(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mine = |v: &PlannerView| v.my_member().map(|m| m.id.clone());
        assert_eq!(mine(v).as_deref(), Some("m1"));
        v.set_member_job("m1", "PLD", cx);
        assert_eq!(mine(v).as_deref(), Some("m1"), "サブのジョブ");
        v.set_member_job("m1", "WAR", cx);
        assert_eq!(mine(v), None);
        v.set_member_job("m1", "DRK", cx);
        v.set_member_job("m2", "DRK", cx);
        assert_eq!(mine(v), None, "同じジョブが2つなら、どちらか分からない");
        v.ui.my_seat.insert(v.plan_id.clone(), "m2".into());
        assert_eq!(mine(v).as_deref(), Some("m2"));
    });
}

/// 同期を待つあいだに直した名前とジョブは、取り込んだあとも直したまま。次の同期で書く
#[gpui_kit::test]
fn members_changed_during_a_sync_are_kept(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let there = v.room.schedule.clone();
        let sent = Sent { sheet: "sheet".into(), schedule: there.clone(), people: v.room.members().to_vec(), ..Default::default() };
        rename(v, "a", "まあ", cx);
        let mut people = v.room.people.clone();
        people[1].name = "H9".into();
        people.push(person("d", "D2", &[]));
        let report = RoomReport { title: "固定A".into(), schedule: Some(there), people: Some(people), ..Default::default() };
        v.room_synced(report, sent, cx);
        assert_eq!((names(v), answered(v), v.my_name()), (vec!["まあ", "H9", "D1", "D2"], vec!["まあ"], Some("まあ")));
        assert!(v.room_dirty() && v.room.people[0].name == "MT");
    });
}

/// シートで名前が変わったら、出欠と「自分」も変わる。アプリで直しかけたものを元に戻しても、ほかの人の直しは残る
#[gpui_kit::test]
fn a_member_renamed_in_the_sheet_keeps_the_replies(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        rename(v, "b", "H2", cx);
        let mut there = v.room.schedule.clone();
        there.rename_members(&[("MT".into(), "M9".into())]);
        let mut people = v.room.members().to_vec();
        people[0].name = "M9".into();
        let report = RoomReport { title: "固定A".into(), schedule: Some(there), people: Some(people), ..Default::default() };
        synced(v, "sheet", Vec::new(), report, cx);
        assert_eq!((names(v), answered(v), v.my_name()), (vec!["M9", "H2", "D1"], vec!["M9"], Some("M9")));
        assert_eq!(v.storage.load_room("sheet").people[0].name, "M9", "次に開いても覚えている");
        v.mode = Mode::Members;
        v.undo_here(cx);
        assert_eq!(names(v), ["M9", "H1", "D1"]);
    });
}

/// もう1つのウィンドウで直したメンバーは、こちらの直しと合わさる。前の名前のまま答えた出欠も、同じ人のもの
#[gpui_kit::test]
fn two_windows_meet(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mut other = v.storage.load_room("sheet");
        let mut there = other.members().to_vec();
        there[0].name = "Z".into();
        there.push(person("d", "D2", &["侍"]));
        other.set_members(there);
        other.schedule.rename_members(&[("MT".into(), "Z".into())]);
        v.storage.save_room("sheet", &other).unwrap();
        let day = v.room.schedule.sessions[0].id.clone();
        v.room.schedule.set_reply(&day, "MT", Some(Attend::No));
        rename(v, "c", "D9", cx);
        assert_eq!((names(v), answered(v), v.my_name()), (vec!["Z", "H1", "D9", "D2"], vec!["Z"], Some("Z")));
        assert_eq!(v.room.schedule.sessions[0].replies["Z"].status, Attend::No);
        v.undo_people(cx);
        assert_eq!(names(v), ["Z", "H1", "D1", "D2"], "元に戻るのは、こちらで直した分だけ");
    });
}

/// 部屋を作る前に登録したメンバーは、作った部屋に連れていく
#[gpui_kit::test]
fn members_come_along_to_a_new_room(cx: &mut TestAppContext) {
    let (_, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        v.edit_people(cx, |list| list.push(person("a", "MT", &["ナイト"])));
        v.enter_new_room("new", "固定A".into(), cx);
        assert_eq!((v.room_id.as_str(), names(v)), ("new", vec!["MT"]));
        assert!(v.room.unsynced());
    });
}

/// ログで取り込んでも・列を消しても、部屋のメンバーは変わらない。列の軽減は、ジョブを戻すと戻る
#[gpui_kit::test]
fn columns_and_members_are_separate(cx: &mut TestAppContext) {
    let (window, view) = open(cx, small_plan());
    view.update(cx, |v, cx| {
        room_of_three(v);
        let mut log = small_plan();
        log.members.push(raid_room_core::Member::with_job("m3", "", "NIN"));
        v.apply_import(log, super::ImportMode::Replace, cx);
        assert_eq!((v.plan.members.len(), names(v).len()), (3, 3));
        let id = v.plan.members[2].id.clone();
        v.remove_member(&id, cx);
        assert_eq!((v.plan.members.len(), names(v).len()), (2, 3));
        let id = v.plan.members[0].id.clone();
        v.plan.add_placement(&id, "drk_vigil", 100.0);
        v.changed(cx);
        let n = v.plan.placements.len();
        v.set_member_job(&id, "NIN", cx);
        assert!(v.plan.placements.len() < n && v.status.contains("戻すと戻ります"), "{}", v.status);
        v.set_member_job(&id, "DRK", cx);
        assert_eq!(v.plan.placements.len(), n);
        v.selection = Selection::Member(id);
    });
    frame(cx, window);
    assert!(has(cx, window, "job-NIN"));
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
