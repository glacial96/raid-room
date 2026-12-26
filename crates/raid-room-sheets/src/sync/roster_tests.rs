//! 部屋に1つの「メンバー」と、軽減表の見出しで選ぶ参加者、1人のメモの列（docs/specs/sheet-sync.md の 4・5.2・5.12）。

use raid_room_core::{Attend, CommentTarget, DamageType, Member};

use super::fake::{Book, FakeSheets};
use super::people_tests::{copy_row, row_of};
use super::room_tests::Pc;
use super::unsort_blocks_tests::old_comments;
use super::*;
use crate::layout::{ADD_KEY, COL_MEMO, FIXED_KEYS, KEY_ROW, note_key};
use crate::member_view::tests::to_grid;
use crate::roster::{R_JOB, R_NAME};

fn plan(title: &str, members: &[(&str, &str)]) -> Plan {
    let mut p = Plan { title: title.into(), ..Default::default() }.with_id_salt("a");
    for (i, (name, job)) in members.iter().enumerate() {
        p.members.push(Member::with_job(format!("m{i}"), *name, *job));
    }
    p.add_event("全体攻撃", 20.0, DamageType::Magic);
    p.add_event("強攻撃", 60.0, DamageType::Physical);
    p
}

const G1: [(&str, &str); 4] = [("MT", "PLD"), ("H1", "WHM"), ("D1", "NIN"), ("D3", "BRD")];
const G2: [(&str, &str); 4] = [("ST", "WAR"), ("H2", "SCH"), ("D2", "DRG"), ("D4", "BLM")];

/// 8人の固定が、4人の討滅戦を2グループで進める部屋。2台目はリンクから入った PC
fn two_groups() -> (FakeSheets, Pc, Pc) {
    let s = FakeSheets::default();
    let mut a = Pc::new("a");
    for (id, title, g) in [("p1", "1組", &G1), ("p2", "2組", &G2)] {
        a.plans.push((id.into(), plan(title, g), None, id.into()));
    }
    a.schedule.add("2027-01-08", "21:00", "", "a");
    a.ok(&s);
    let mut b = Pc::new("b");
    b.ok(&s);
    (s, a, b)
}

/// `i` 番目の枠の、名前とジョブ
fn seat(p: &Plan, i: usize) -> (&str, &str) {
    (&p.members[i].name, &p.members[i].job)
}

fn names(p: &Plan) -> Vec<&str> {
    p.members.iter().map(|m| m.name.as_str()).collect()
}

/// 参加者の見出しの列（空なら「＋ 参加者」）
fn head_col(b: &mut Book, tab: &str, member: &str) -> usize {
    let mine =
        |k: &str| if member.is_empty() { k == ADD_KEY } else { k.split_once('|').is_some_and(|k| k.0 == member) || k == note_key(member) };
    b.tab(tab).cells[KEY_ROW].iter().position(|k| k.as_str().is_some_and(mine)).unwrap()
}

/// 見出しで選ぶ
fn pick(s: &FakeSheets, tab: &str, member: &str, text: &str) {
    s.edit(|b| {
        let c = head_col(b, tab, member);
        b.tab(tab).put(0, c, json!(text));
    });
}

fn head(s: &FakeSheets, tab: &str, member: &str) -> String {
    let mut b = s.book();
    let c = head_col(&mut b, tab, member);
    crate::layout::cell_str(&b.tab(tab).cells[0][c])
}

fn people(s: &FakeSheets) -> Vec<(String, String)> {
    let text = |r: &Vec<Value>, c: usize| r.get(c).map(crate::layout::cell_str).unwrap_or_default();
    let rows: Vec<_> = s.book().tab("メンバー").cells.iter().skip(1).map(|r| (text(r, R_NAME), text(r, R_JOB))).collect();
    rows.into_iter().filter(|r| !r.0.is_empty()).collect()
}

fn set_member(s: &FakeSheets, name: &str, col: usize, v: &str) {
    s.edit(|b| {
        let r = row_of(b, "メンバー", name);
        b.tab("メンバー").put(r, col, json!(v));
    });
}

/// もう一度同期しても、だれも何も書かない
fn assert_quiet(s: &FakeSheets, pcs: [&mut Pc; 2]) {
    let n = s.batches().len();
    for pc in pcs {
        let r = pc.ok(s);
        assert!(r.plans.is_empty() && r.room_notices.is_empty(), "{r:?}");
    }
    assert_eq!(s.batches().len(), n);
}

/// メンバーのシートは部屋に1つで、2グループの全員が並ぶ。軽減表には、そのグループの人だけがいる
#[test]
fn one_member_sheet_serves_two_groups() {
    let (s, mut a, mut b) = two_groups();
    let all: Vec<String> = people(&s).into_iter().map(|p| p.0).collect();
    assert_eq!(all, ["MT", "H1", "D1", "D3", "ST", "H2", "D2", "D4"]);
    assert_eq!(names(b.plan("p1")), ["MT", "H1", "D1", "D3"]);
    assert_eq!(names(b.plan("p2")), ["ST", "H2", "D2", "D4"]);
    let visible: Vec<String> = s.book().tabs.into_iter().filter(|t| !t.hidden).map(|t| t.title).collect();
    assert_eq!(visible, ["1組", "2組", "日程", "メンバー"]);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 見出しで選び直すと、その枠に入る人だけが変わる。出欠・ほかの軽減表・メンバーのシートは変わらない
#[test]
fn choosing_someone_else_in_the_head_replaces_only_that_seat() {
    let (s, mut a, mut b) = two_groups();
    a.plan("p1").add_placement("m0", "reprisal", 19.0);
    a.plan("p1").add_placement("m0", "pld_divine_veil", 19.0);
    let day = a.schedule.sessions[0].id.clone();
    a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
    a.schedule.set_reply(&day, "ST", Some(Attend::No));
    a.ok(&s);
    b.ok(&s);
    let room = people(&s);
    pick(&s, "1組", "m0", "ST 戦士");
    a.ok(&s);
    b.ok(&s);
    for pc in [&mut a, &mut b] {
        assert_eq!(names(pc.plan("p1")), ["ST", "H1", "D1", "D3"]);
        assert_eq!(pc.plan("p1").members[0].job, "WAR");
        let left: Vec<&str> = pc.plan("p1").placements.iter().map(|p| p.skill_id.as_str()).collect();
        assert_eq!(left, ["reprisal"], "新しいジョブでも使えるものだけ残る");
        assert_eq!(names(pc.plan("p2")), ["ST", "H2", "D2", "D4"]);
        let r = &pc.schedule.sessions[0].replies;
        assert_eq!((r["MT"].status, r["ST"].status), (Attend::Yes, Attend::No));
    }
    assert_eq!(people(&s), room);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 2人の枠を同時に入れ替えられる。名前だけを書けば、ふだんのジョブになる
#[test]
fn two_seats_can_be_swapped_at_once() {
    let (s, mut a, mut b) = two_groups();
    pick(&s, "1組", "m2", "D3 吟遊詩人");
    pick(&s, "1組", "m3", "D1");
    a.ok(&s);
    b.ok(&s);
    let got: Vec<_> = b.plan("p1").members.iter().map(|m| (m.name.as_str(), m.job.as_str())).collect();
    assert_eq!(got[2..], [("D3", "BRD"), ("D1", "NIN")]);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 右端の「＋ 参加者」で足し、見出しを消すと外れる。外れても部屋には残る
#[test]
fn people_join_and_leave_a_plan_from_the_sheet() {
    let (s, mut a, mut b) = two_groups();
    pick(&s, "1組", "", "D2 竜騎士");
    let r = a.ok(&s);
    assert!(r.plans.iter().all(|p| p.report.sheet_edits.warnings.is_empty()), "{r:?}");
    assert_eq!(names(a.plan("p1")), ["MT", "H1", "D1", "D3", "D2"]);
    assert_eq!(head(&s, "1組", ""), crate::layout::ADD_LABEL, "続けて足せる");
    pick(&s, "1組", "m1", "");
    a.ok(&s);
    b.ok(&s);
    assert_eq!(names(b.plan("p1")), ["MT", "D1", "D3", "D2"]);
    assert_eq!(people(&s).len(), 8);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 部屋にいない人・もう参加している人は入れず、書かれたものを残して知らせる
#[test]
fn an_unknown_or_repeated_name_in_the_head_is_reported() {
    let (s, mut a, _) = two_groups();
    pick(&s, "1組", "m0", "助っ人");
    pick(&s, "1組", "", "H1 白魔道士");
    let r = a.ok(&s);
    let warnings: Vec<String> = r.plans.iter().flat_map(|p| notice_texts(&p.report.sheet_edits.warnings)).collect();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert_eq!(names(a.plan("p1")), ["MT", "H1", "D1", "D3"]);
    assert_eq!(head(&s, "1組", "m0"), "助っ人");
    // メンバーのシートに足せば、入る
    s.edit(|b| {
        let r = b.tab("メンバー").below();
        b.tab("メンバー").put(r, R_NAME, json!("助っ人"));
        b.tab("メンバー").put(r, R_JOB, json!("ガンブレイカー"));
    });
    a.ok(&s);
    assert_eq!(seat(a.plan("p1"), 0), ("助っ人", "GNB"));
    assert_eq!(head(&s, "1組", "m0"), "助っ人 ガンブレイカー");
}

/// メンバーのシートの直しは、1回の同期で、出ているすべての軽減表に届く。1つの軽減表だけのジョブは、そのまま残る
#[test]
fn member_edits_reach_every_plan_in_one_sync() {
    let (s, mut a, mut b) = two_groups();
    pick(&s, "1組", "", "ST 暗黒騎士"); // この軽減表だけ、暗黒騎士
    a.ok(&s);
    b.ok(&s);
    let day = b.schedule.sessions[0].id.clone();
    b.schedule.set_reply(&day, "ST", Some(Attend::Maybe)); // まだ前の名前で答えている PC
    set_member(&s, "ST", R_NAME, "サブ");
    set_member(&s, "サブ", R_JOB, "ナイト");
    a.ok(&s);
    let st = |p: &Plan| p.members.iter().find(|m| m.name == "サブ").map(|m| m.job.clone());
    assert_eq!((st(a.plan("p1")), st(a.plan("p2"))), (Some("DRK".into()), Some("PLD".into())));
    b.ok(&s);
    assert_eq!(b.schedule.sessions[0].replies.keys().collect::<Vec<_>>(), ["サブ"]);
    a.ok(&s);
    assert_eq!(a.schedule.sessions[0].replies["サブ"].status, Attend::Maybe);
    assert_quiet(&s, [&mut a, &mut b]);
    // 名前を消すと、すべての軽減表から外れる
    set_member(&s, "サブ", R_NAME, "");
    a.ok(&s);
    b.ok(&s);
    for id in ["p1", "p2"] {
        assert!(!names(b.plan(id)).contains(&"サブ"), "{id}");
    }
    assert_eq!(people(&s).len(), 7);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// アプリで変えた名前は、同じ人のほかの軽減表と、メンバーのシートにも届く。部屋にいる人の名前にしたら、交代
#[test]
fn names_changed_in_the_app_reach_the_room() {
    let (s, mut a, mut b) = two_groups();
    pick(&s, "1組", "", "ST 戦士");
    a.ok(&s);
    a.plan("p2").members[0].name = "サブ".into();
    a.plan("p1").members[0].name = "D4".into();
    a.ok(&s);
    b.ok(&s);
    assert_eq!(names(b.plan("p1")), ["D4", "H1", "D1", "D3", "サブ"]);
    let room = people(&s);
    let has = |n: &str| room.iter().filter(|p| p.0 == n).count();
    assert_eq!((has("サブ"), has("ST"), has("D4"), has("MT")), (1, 0, 1, 1), "{room:?}");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// アプリで MT の枠を ST と交代する（同期はまだ）
fn swap_in_app(pc: &mut Pc) {
    pc.plan("p1").change_person("m0", "ST");
    pc.plan("p1").members[0].job = "WAR".into();
}

/// 交代した相手の名前が、その間に（シートか、ほかの PC で）直されていても、改名した本人と交代する。前からの人は部屋に残る
#[test]
fn a_swap_in_the_app_follows_a_rename_by_others() {
    for by_sheet in [true, false] {
        let (s, mut a, mut b) = two_groups();
        let day = a.schedule.sessions[0].id.clone();
        a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
        a.schedule.set_reply(&day, "ST", Some(Attend::No));
        a.ok(&s);
        b.ok(&s);
        if by_sheet {
            set_member(&s, "ST", R_NAME, "サブ");
        } else {
            a.plan("p2").members[0].name = "サブ".into();
            a.schedule.rename_members(&[("ST".into(), "サブ".into())]);
            a.ok(&s);
        }
        swap_in_app(&mut b);
        // 前の名簿で作った、新しい軽減表
        b.plans.push(("p3".into(), plan("3組", &[("ST", "WAR"), ("H1", "WHM")]), None, "p3".into()));
        b.ok(&s);
        a.ok(&s);
        for pc in [&mut a, &mut b] {
            assert_eq!(names(pc.plan("p1")), ["サブ", "H1", "D1", "D3"], "{by_sheet}");
            for id in ["p2", "p3"] {
                assert_eq!(seat(pc.plan(id), 0).0, "サブ");
            }
            let r = &pc.schedule.sessions[0].replies;
            assert_eq!((r["MT"].status, r["サブ"].status, r.len()), (Attend::Yes, Attend::No, 2));
        }
        let all: Vec<String> = people(&s).into_iter().map(|p| p.0).collect();
        assert_eq!(all, ["MT", "H1", "D1", "D3", "サブ", "H2", "D2", "D4"]);
        assert_quiet(&s, [&mut a, &mut b]);
    }
}

/// 交代で外れた人の名前が直されていても、ぶつからない。交代した相手が部屋から外されていたら、また足す
#[test]
fn a_swap_in_the_app_meets_other_edits_of_the_members() {
    let (s, mut a, mut b) = two_groups();
    set_member(&s, "MT", R_NAME, "メイン");
    swap_in_app(&mut b);
    b.ok(&s);
    a.ok(&s);
    assert_eq!(names(a.plan("p1")), ["ST", "H1", "D1", "D3"]);
    let has = |s: &FakeSheets, n: &str| people(s).iter().filter(|p| p.0 == n).count();
    assert_eq!((has(&s, "メイン"), has(&s, "MT"), has(&s, "ST")), (1, 0, 1));

    let (s, mut a, mut b) = two_groups();
    set_member(&s, "ST", R_NAME, "");
    swap_in_app(&mut b);
    b.ok(&s);
    a.ok(&s);
    assert_eq!(names(a.plan("p1")), ["ST", "H1", "D1", "D3"]);
    assert_eq!(names(a.plan("p2")), ["H2", "D2", "D4"]);
    assert_eq!((has(&s, "MT"), has(&s, "ST")), (1, 1));
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 交代した相手が、シートでもう同じ軽減表のほかの枠に入っていたら、交代をやめて知らせる
#[test]
fn a_swap_with_someone_already_seated_is_taken_back() {
    let (s, mut a, mut b) = two_groups();
    pick(&s, "1組", "", "ST 戦士");
    swap_in_app(&mut b);
    let r = b.ok(&s);
    a.ok(&s);
    assert_eq!(names(a.plan("p1")), ["MT", "H1", "D1", "D3", "ST"]);
    assert_eq!(seat(a.plan("p1"), 0), ("MT", "PLD"));
    assert!(r.plans.iter().flat_map(|p| &p.report.notes).any(|n| n.contains("交代をやめました")), "{r:?}");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 開いていない軽減表で名前を直し、その間にほかの人がその人の出欠を変えても、答えは1つのまま
#[test]
fn a_rename_in_another_plan_keeps_one_reply() {
    let (s, mut a, mut b) = two_groups();
    let day = a.schedule.sessions[0].id.clone();
    a.schedule.set_reply(&day, "ST", Some(Attend::Yes));
    a.ok(&s);
    b.ok(&s);
    a.schedule.set_reply(&day, "ST", Some(Attend::No));
    a.ok(&s);
    // 先に同期するのは p1。名前を直したのは p2
    b.plan("p2").members[0].name = "サブ".into();
    b.schedule.rename_members(&[("ST".into(), "サブ".into())]);
    b.ok(&s);
    a.ok(&s);
    for pc in [&a, &b] {
        let r = &pc.schedule.sessions[0].replies;
        assert_eq!((r.len(), r["サブ"].status), (1, Attend::No), "{r:?}");
    }
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 部屋から外した人の出欠の列は、答えがなければ「日程」からも消える
#[test]
fn a_member_who_left_has_no_column_in_the_schedule() {
    let head = |s: &FakeSheets| s.book().tab("日程").cells[0].iter().map(crate::layout::cell_str).collect::<Vec<_>>();
    let (s, mut a, mut b) = two_groups();
    // シートで足し、2つの軽減表に入れてから、名前を消す
    s.edit(|b| {
        let r = b.tab("メンバー").below();
        b.tab("メンバー").put(r, R_NAME, json!("追加T"));
        b.tab("メンバー").put(r, R_JOB, json!("戦士"));
    });
    a.ok(&s);
    pick(&s, "1組", "", "追加T");
    pick(&s, "2組", "", "追加T");
    a.ok(&s);
    assert!(head(&s).contains(&"追加T".to_string()));
    set_member(&s, "追加T", R_NAME, "");
    a.ok(&s);
    b.ok(&s);
    assert!(!head(&s).contains(&"追加T".to_string()), "{:?}", head(&s));
    // アプリで足して、同期してから消す
    let id = a.plan("p1").add_member("新ST", None);
    a.ok(&s);
    assert!(head(&s).contains(&"新ST".to_string()));
    a.plan("p1").remove_member(&id);
    a.ok(&s);
    b.ok(&s);
    assert!(!head(&s).contains(&"新ST".to_string()), "{:?}", head(&s));
    // シートの見出しで外し、「メンバー」で名前を直してから消す
    set_member(&s, "D4", R_NAME, "D9");
    a.ok(&s);
    pick(&s, "2組", "m3", "");
    set_member(&s, "D9", R_NAME, "");
    a.ok(&s);
    b.ok(&s);
    let left = head(&s);
    assert!(!left.iter().any(|n| n == "D4" || n == "D9"), "{left:?}");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 軽減表を部屋から消しても、そこだけに参加していた人は部屋に残る。最後の1つを消したら、新しい軽減表にその人たちが入る
#[test]
fn removing_a_plan_keeps_its_people() {
    let (s, mut a, _) = two_groups();
    for id in ["p2", "p1"] {
        let at = a.plans.iter().position(|p| p.3 == id).unwrap();
        let gone = a.plans.remove(at);
        a.removed.push((gone.3, gone.1));
        a.ok(&s);
        assert_eq!(people(&s).len(), 8, "{:?}", people(&s));
    }
    assert_eq!(a.plans.len(), 1);
    let mut in_plan = names(&a.plans[0].1);
    in_plan.sort();
    assert_eq!(in_plan, ["D1", "D2", "D3", "D4", "H1", "H2", "MT", "ST"]);
}

/// 全部の枠を入れ替えても（ログでの置き換え）、前にいた人は部屋に残り、名前も変わらない
#[test]
fn replacing_every_seat_keeps_the_people() {
    let (s, mut a, mut b) = two_groups();
    let old = a.plan("p1").clone();
    *a.plan("p1") = plan("1組", &[("MT", "PLD"), ("助っ人", "SGE")]);
    a.plan("p1").game_version = old.game_version.clone();
    a.plan("p1").renew_members(&old);
    a.ok(&s);
    b.ok(&s);
    assert_eq!(names(b.plan("p1")), ["MT", "助っ人"]);
    let all: Vec<String> = people(&s).into_iter().map(|p| p.0).collect();
    assert_eq!(all.len(), 9, "{all:?}");
    assert_eq!(all.iter().filter(|n| *n == "MT").count(), 1);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 見出しで人が替わったら、前の人の最大 HP は消す。外れたスキルは、だれからだれに替わったかで知らせる
#[test]
fn the_hp_of_the_previous_member_is_dropped() {
    let (s, mut a, _) = two_groups();
    a.plan("p1").members[0].max_hp = Some(200_000);
    a.plan("p1").add_placement("m0", "pld_divine_veil", 19.0);
    a.ok(&s);
    pick(&s, "1組", "m0", "ST 戦士");
    let r = a.ok(&s);
    assert_eq!(a.plan("p1").members[0].max_hp, None);
    let said = format!("{r:?}");
    assert!(said.contains("「MT」") && said.contains("「ST（戦士）」に替") && !said.contains("「ST」のジョブが"), "{said}");
}

/// メモのある行をコピーして時間か名前を直すと、メモも新しい攻撃のものになる。元のメモは残る。
/// 1人のメモは時刻に付くので、名前だけを直したときは二重にしない
#[test]
fn memos_of_a_copied_row_are_kept() {
    for time in [None, Some(90.0)] {
        let (s, mut a, mut b) = two_groups();
        let at = |b: &mut Book, v: &str| b.tab("1組").cells.iter().position(|r| r.iter().any(|x| x == v)).unwrap();
        s.edit(|b| {
            let r = at(b, "全体攻撃");
            memo_in(b, "1組", r, None, "北へ");
            memo_in(b, "1組", r, Some("m1"), "ここで使う");
        });
        a.ok(&s);
        s.edit(|b| {
            let r = at(b, "全体攻撃");
            copy_row(b, "1組", r, r + 1);
            b.tab("1組").put(r + 1, crate::layout::COL_NAME, json!("連続攻撃"));
            if let Some(t) = time {
                b.tab("1組").put(r + 1, crate::layout::COL_TIME, json!(t / 1440.0));
            }
        });
        a.ok(&s);
        b.ok(&s);
        let count = |t: &str| b.plans[0].1.comments.iter().filter(|c| c.body == t).count();
        assert_eq!((count("北へ"), count("ここで使う")), (2, if time.is_some() { 2 } else { 1 }));
        assert_quiet(&s, [&mut a, &mut b]);
    }
}

/// 1人が見出しで交代させ、もう1人がアプリで同じ軽減表を直しても、両方残る
#[test]
fn a_swap_and_app_edits_by_two_people_both_survive() {
    let (s, mut a, mut b) = two_groups();
    pick(&s, "1組", "m2", "D2 竜騎士");
    b.plan("p1").add_placement("m1", "whm_temperance", 18.0);
    b.ok(&s);
    a.ok(&s);
    for pc in [&mut a, &mut b] {
        assert_eq!(names(pc.plan("p1")), ["MT", "H1", "D2", "D3"]);
        assert_eq!(pc.plan("p1").placements.len(), 1);
    }
}

/// 空き枠だけの軽減表でも、見出しが見えていて、人を選べる。人を選んだあとは、メモの列が閉じる
#[test]
fn an_empty_seat_can_be_filled_from_the_head() {
    let s = FakeSheets::default();
    let mut a = Pc::new("a");
    let mut p = plan("1層", &G1);
    let id = p.add_member("空き", None);
    a.plans.push(("p1".into(), p, None, "p1".into()));
    a.ok(&s);
    let mut b = s.book();
    let c = head_col(&mut b, "1層", &id);
    assert!(!b.tab("1層").hidden_cols.contains(&c));
    pick(&s, "1層", &id, "H1 学者");
    let r = a.ok(&s);
    assert_eq!(r.plans[0].report.sheet_edits.warnings.len(), 1, "H1 はもういる");
    s.edit(|b| {
        let r = b.tab("メンバー").below();
        b.tab("メンバー").put(r, R_NAME, json!("H2"));
        b.tab("メンバー").put(r, R_JOB, json!("学者"));
    });
    pick(&s, "1層", &id, "H2");
    a.ok(&s);
    assert_eq!(seat(a.plan("p1"), 4), ("H2", "SCH"));
    assert_eq!(shut(&s, "1層").len(), 5);
}

/// 閉じている（隠れている）メモの列の、枠の ID
fn shut(s: &FakeSheets, tab: &str) -> Vec<String> {
    let mut b = s.book();
    let t = b.tab(tab);
    let key = |c: &usize| t.cells[KEY_ROW][*c].as_str().unwrap().trim_start_matches("memo:").to_string();
    for (a, b, collapsed) in &t.groups {
        assert_eq!(b - a, 1);
        assert_eq!(t.hidden_cols.contains(a), *collapsed, "{a}");
    }
    let mut v: Vec<String> = t.groups.iter().filter(|g| g.2).map(|g| key(&g.0)).collect();
    v.sort();
    v
}

/// 1人のメモの列は、初めは閉じている。人が開いた・外したものは、行や列が変わる同期のあとも、そのまま
#[test]
fn opened_memo_columns_stay_open() {
    let (s, mut a, mut b) = two_groups();
    assert_eq!(shut(&s, "1組"), ["m0", "m1", "m2", "m3"]);
    s.edit(|b| {
        let c = |b: &mut Book, m: &str| b.tab("1組").cells[KEY_ROW].iter().position(|k| *k == note_key(m)).unwrap();
        let (open, free) = (c(b, "m1"), c(b, "m2"));
        let t = b.tab("1組");
        t.groups.iter_mut().filter(|g| g.0 == open).for_each(|g| g.2 = false);
        t.groups.retain(|g| g.0 != free);
        t.hidden_cols.retain(|c| ![open, free].contains(c));
    });
    pick(&s, "1組", "m0", "ST 戦士"); // スキルの数が変わり、列が動く
    a.plan("p1").add_event("足す攻撃", 90.0, DamageType::Magic);
    for _ in 0..2 {
        a.ok(&s);
        assert_eq!(shut(&s, "1組"), ["m0", "m3"]);
        assert_eq!(s.book().tab("1組").groups.len(), 3);
        a.plan("p1").add_event("また足す攻撃", 100.0, DamageType::Magic);
    }
    // 人の作ったほかのグループがあっても、同期できる
    s.edit(|b| b.tab("1組").groups.push((3, 5, true)));
    pick(&s, "1組", "", "D2");
    a.ok(&s);
    b.ok(&s);
    assert_eq!(names(b.plan("p1")), ["ST", "H1", "D1", "D3", "D2"]);
    assert!(s.book().tab("1組").groups.contains(&(3, 5, true)));
}

/// メモの列に書いたものは、その行・その人へのコメントになる。改行もそのまま。直す・消すこともでき、残りと返信は消えない
#[test]
fn memos_are_comments() {
    let (s, mut a, mut b) = two_groups();
    s.edit(|b| {
        let r = b.tab("1組").cells.iter().position(|r| r.iter().any(|v| v == "全体攻撃")).unwrap();
        memo_in(b, "1組", r, None, "MT：北\n・ST：南");
        memo_in(b, "1組", r, Some("m1"), "2:15");
        memo_in(b, "1組", crate::layout::HEADER_ROWS, None, "今日は後半から");
    });
    a.ok(&s);
    let event = a.plan("p1").events[0].id.clone();
    let got: Vec<_> = a.plan("p1").comments.iter().map(|c| (c.body.clone(), c.target.clone())).collect();
    let want = [
        ("今日は後半から", CommentTarget::Plan),
        ("MT：北\n・ST：南", CommentTarget::Event(event.clone())),
        ("2:15", CommentTarget::Member { member: "m1".into(), time: 20.0 }),
    ];
    assert_eq!(got.len(), 3);
    for (body, target) in want {
        assert!(got.contains(&(body.to_string(), target)), "{body} {got:?}");
    }
    // 2件目と返信は、セルのメモに出る
    b.ok(&s);
    let first = b.plan("p1").comments.iter().find(|c| c.body.starts_with("MT")).unwrap().id.clone();
    b.plan("p1").add_reply(&first, "ST", "了解");
    b.plan("p1").add_comment(CommentTarget::Event(event), "H1", "外周へ");
    b.ok(&s);
    let mut book = s.book();
    let r = row_of(&mut book, "1組", "MT：北\n・ST：南");
    let note = book.tab("1組").paint(r, COL_MEMO).cell()["note"].as_str().unwrap().to_string();
    assert!(note.contains("了解") && note.contains("外周へ"), "{note}");
    s.edit(|b| memo_in(b, "1組", r, None, ""));
    a.ok(&s);
    let left: Vec<&str> = a.plan("p1").comments.iter().filter(|c| !c.is_removed()).map(|c| c.body.as_str()).collect();
    assert!(left.contains(&"了解") && left.contains(&"外周へ") && left.len() == 4, "{left:?}");
    b.ok(&s);
    assert_quiet(&s, [&mut a, &mut b]);
}

fn memo_in(b: &mut Book, tab: &str, row: usize, member: Option<&str>, text: &str) {
    let key = member.map_or(FIXED_KEYS[COL_MEMO].to_string(), note_key);
    let t = b.tab(tab);
    let c = t.cells[KEY_ROW].iter().position(|v| *v == key).unwrap();
    t.put(row, c, json!(text));
}

/// 前の版のシート（軽減表ごとに「軽減表」「コメント」「担当」「メンバー」）から上がる。
/// 上がる前に前のタブで直したものも取り込み、前のタブは消さずに隠す
#[test]
fn a_sheet_from_the_previous_version_is_brought_up_to_date() {
    let (s, mut a, mut b) = two_groups();
    let id = a.plan("p1").add_comment(CommentTarget::Member { member: "m0".into(), time: 60.0 }, "MT", "無敵");
    a.plan("p1").add_reply(&id, "ST", "了解");
    // 攻撃のない時刻の、1人のメモ
    a.plan("p1").add_comment(CommentTarget::Member { member: "m0".into(), time: 33.5 }, "MT", "移動");
    a.ok(&s);
    b.ok(&s);
    let plans: Vec<Plan> = ["p1", "p2"].iter().map(|id| a.plan(id).clone()).collect();
    s.edit(|b| {
        // 前の版の形に戻す
        b.tabs.retain(|t| t.title != "_people");
        let t = b.tab("_members");
        for col in ["person", "own_job"] {
            let c = t.cells[0].iter().position(|v| v == col).unwrap();
            t.resize(false, false, c, c + 1).unwrap();
        }
        b.tabs.retain(|t| t.title != "メンバー");
        let mark = |plan: &str, kind: &str, i: i64| vec![(i, VIEW_META_KEY.to_string(), format!("{plan}|{kind}|4|"))];
        for (i, (id, p)) in ["p1", "p2"].iter().zip(&plans).enumerate() {
            let t = b.tab(&p.title);
            t.title = format!("{} 軽減表", p.title);
            let keys = t.cells[KEY_ROW].clone();
            for c in (0..keys.len()).rev().filter(|c| keys[*c].as_str().is_some_and(|k| k.starts_with("memo") || k == ADD_KEY)) {
                t.resize(false, false, c, c + 1).unwrap();
            }
            t.groups.clear();
            t.metadata.iter_mut().for_each(|m| m.2 = format!("{id}|mitigation|4|"));
            let at = 5000 + 10 * i as i64;
            let mut c = old_comments(p);
            (c.id, c.title, c.metadata) = (at, format!("{} コメント", p.title), mark(id, "comments", at));
            let mut m = super::fake::Tab::empty(at + 1, &format!("{} メンバー", p.title), 20, 6);
            to_grid(p).into_iter().enumerate().for_each(|(r, x)| x.into_iter().enumerate().for_each(|(c, v)| m.put(r, c, v)));
            m.metadata = mark(id, "members", at + 1);
            let mut d = super::fake::Tab::empty(at + 2, &format!("{} 担当", p.title), 20, 6);
            d.metadata = mark(id, "duties", at + 2);
            b.tabs.extend([c, m, d]);
        }
        // 上がる前に、前のタブで直した
        let r = row_of(b, "1組 コメント", "無敵");
        b.tab("1組 コメント").put(r, crate::layout::C_BODY, json!("無敵は次に"));
        let r = row_of(b, "2組 メンバー", "ST");
        b.tab("2組 メンバー").put(r, crate::member_view::M_NAME, json!("サブ"));
    });
    let r = a.ok(&s);
    assert!(r.plans.iter().all(|p| p.report.sheet_edits.warnings.is_empty()), "{r:?}");
    assert!(!r.plans.iter().flat_map(|p| &p.report.notes).any(|n| n.contains("行を戻しました")), "{r:?}");
    b.ok(&s);
    for pc in [&mut a, &mut b] {
        let bodies: Vec<&str> = pc.plan("p1").comments.iter().map(|c| c.body.as_str()).collect();
        assert_eq!(bodies, ["無敵は次に", "了解", "移動"]);
        assert_eq!(names(pc.plan("p1")), ["MT", "H1", "D1", "D3"]);
        assert_eq!(names(pc.plan("p2")), ["サブ", "H2", "D2", "D4"]);
    }
    let book = s.book();
    let visible: Vec<&str> = book.tabs.iter().filter(|t| !t.hidden).map(|t| t.title.as_str()).collect();
    assert_eq!(visible, ["1組", "2組", "日程", "メンバー"]);
    assert_eq!(book.tabs.iter().filter(|t| t.hidden && t.title.contains("（前の版）")).count(), 6);
    assert_eq!(people(&s).len(), 8);
    assert_eq!(shut(&s, "1組").len(), 4);
    a.ok(&s);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 同じ人（同じ名前）が2つの軽減表に出ていれば、前の版から上がるときに1人にまとまる。ジョブが違えば、違うまま
#[test]
fn the_same_name_in_two_plans_is_one_person() {
    let s = FakeSheets::default();
    let mut a = Pc::new("a");
    let mut g = G1;
    g[0].1 = "WAR";
    a.plans.push(("p1".into(), plan("1層", &G1), None, "p1".into()));
    a.plans.push(("p2".into(), plan("2層", &g), None, "p2".into()));
    a.ok(&s);
    assert_eq!(people(&s).len(), 4);
    assert_eq!((seat(&a.plan("p1").clone(), 0), seat(&a.plan("p2").clone(), 0)), (("MT", "PLD"), ("MT", "WAR")));
    a.ok(&s);
    let n = s.batches().len();
    a.ok(&s);
    assert_eq!(s.batches().len(), n);
}

/// 同期が書いているあいだ（どの要求のあいだでも）に、見出しで交代・追加し、メンバーのシートを直しても、次の同期で取り込まれる
#[test]
fn choices_made_while_writing_survive() {
    let mut steps = 0;
    for at in (0..).step_by(7) {
        let (s, mut a, mut b) = two_groups();
        a.plan("p1").add_event("足す攻撃", 10.0, DamageType::Magic);
        a.plan("p1").add_comment(CommentTarget::Time(33.0), "app", "ここ");
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = count.clone();
        s.during_batch(move |b| {
            if n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) != at {
                return;
            }
            let c = head_col(b, "1組", "m2");
            b.tab("1組").put(0, c, json!("D2 竜騎士"));
            let c = head_col(b, "1組", "");
            b.tab("1組").put(0, c, json!("ST"));
            let r = row_of(b, "メンバー", "H2");
            b.tab("メンバー").put(r, R_NAME, json!("学者さん"));
        });
        a.ok(&s);
        a.ok(&s);
        b.ok(&s);
        steps = count.load(std::sync::atomic::Ordering::Relaxed);
        if at >= steps {
            break;
        }
        for pc in [&mut a, &mut b] {
            assert_eq!(names(pc.plan("p1")), ["MT", "H1", "D2", "D3", "ST"], "{at}");
            assert_eq!(names(pc.plan("p2")), ["ST", "学者さん", "D2", "D4"], "{at}");
        }
        assert_quiet(&s, [&mut a, &mut b]);
    }
    assert!(steps > 30, "{steps}");
}

/// 1人のメモのグループは、保護の警告なしに開ける（グループの列に、保護した範囲を重ねない）
#[test]
fn opening_the_memos_of_a_member_gives_no_warning() {
    let (s, ..) = two_groups();
    let mut b = s.book();
    for tab in ["1組", "2組"] {
        for m in ["m0", "m1", "m2", "m3"] {
            let t = b.tab(tab);
            let c = t.cells[KEY_ROW].iter().position(|k| *k == note_key(m)).unwrap();
            assert!(!t.protections.iter().any(|p| p.1.contains(&c)), "{tab} {m}");
        }
    }
}
