//! 部屋に1つの「メンバー」と、軽減表の見出しで選ぶジョブ、枠ごとのメモの列（docs/specs/sheet-sync.md の 4・5.2・5.12）。

use raid_room_core::{Attend, CommentTarget, DamageType, Member};

use super::fake::{Book, FakeSheets};
use super::people_tests::{copy_row, row_of};
use super::room_tests::Pc;
use super::unsort_blocks_tests::old_comments;
use super::*;
use crate::layout::{ADD_KEY, ADD_LABEL, COL_MEMO, FIXED_KEYS, KEY_ROW, note_key};
use crate::roster::{R_JOB, R_NAME, R_SNAP};

pub(super) fn plan(title: &str, jobs: &[&str]) -> Plan {
    let mut p = Plan { title: title.into(), ..Default::default() }.with_id_salt("a");
    p.members = jobs.iter().enumerate().map(|(i, job)| Member::with_job(format!("m{i}"), "", *job)).collect();
    p.label_members();
    p.add_event("全体攻撃", 20.0, DamageType::Magic);
    p.add_event("強攻撃", 60.0, DamageType::Physical);
    p
}

const G1: [&str; 4] = ["PLD", "WHM", "NIN", "BRD"];
const G2: [&str; 4] = ["WAR", "SCH", "DRG", "BLM"];

fn person(id: &str, name: &str, jobs: &[&str]) -> Person {
    let mut p = Person { id: id.into(), name: name.into(), ..Default::default() };
    p.set_jobs(jobs.iter().map(|j| j.to_string()).collect());
    p
}

/// 8人の固定が、4人の討滅戦を2グループで進める部屋。2台目はリンクから入った PC
pub(super) fn two_groups() -> (FakeSheets, Pc, Pc) {
    let s = FakeSheets::default();
    let mut a = Pc::new("a");
    for (id, title, g) in [("p1", "1組", &G1), ("p2", "2組", &G2)] {
        a.plans.push((id.into(), plan(title, g), None, id.into()));
    }
    a.people = vec![person("u1", "MT", &["ナイト"]), person("u2", "ST", &["戦士", "暗黒騎士"]), person("u3", "H1", &[])];
    a.schedule.add("2027-01-08", "21:00", "", "a");
    a.ok(&s);
    let mut b = Pc::new("b");
    b.ok(&s);
    (s, a, b)
}

fn names(p: &Plan) -> Vec<&str> {
    p.members.iter().map(|m| m.name.as_str()).collect()
}

/// ジョブの見出しの列（空なら「＋ ジョブ」）
fn head_col(b: &mut Book, tab: &str, member: &str) -> usize {
    let mine =
        |k: &str| if member.is_empty() { k == ADD_KEY } else { k.split_once('|').is_some_and(|k| k.0 == member) || k == note_key(member) };
    b.tab(tab).cells[KEY_ROW].iter().position(|k| k.as_str().is_some_and(mine)).unwrap()
}

/// 見出しで選ぶ
pub(super) fn pick(s: &FakeSheets, tab: &str, member: &str, text: &str) {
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

pub(super) fn people(s: &FakeSheets) -> Vec<(String, String)> {
    let text = |r: &Vec<Value>, c: usize| r.get(c).map(crate::layout::cell_str).unwrap_or_default();
    let jobs = |r: &Vec<Value>| (R_JOB..R_JOB + 3).map(|c| text(r, c)).filter(|j| !j.is_empty()).collect::<Vec<_>>().join("・");
    let rows: Vec<_> = s.book().tab("メンバー").cells.iter().skip(1).map(|r| (text(r, R_NAME), jobs(r))).collect();
    rows.into_iter().filter(|r| !r.0.is_empty()).collect()
}

pub(super) fn set_member(s: &FakeSheets, name: &str, col: usize, v: &str) {
    s.edit(|b| {
        let r = row_of(b, "メンバー", name);
        b.tab("メンバー").put(r, col, json!(v));
    });
}

/// もう一度同期しても、だれも何も書かない
pub(super) fn assert_quiet(s: &FakeSheets, pcs: [&mut Pc; 2]) {
    let n = s.batches().len();
    for pc in pcs {
        let r = pc.ok(s);
        assert!(r.plans.is_empty() && r.room_notices.is_empty(), "{r:?}");
    }
    assert_eq!(s.batches().len(), n);
}
/// 軽減表は、ジョブの列だけでできている。ログの人も、軽減表の列も、部屋のメンバーを増やさない
#[test]
fn plans_do_not_add_people_to_the_room() {
    let (s, mut a, mut b) = two_groups();
    let of = |v: &[(&str, &str)]| v.iter().map(|(n, j)| (n.to_string(), j.to_string())).collect::<Vec<_>>();
    assert_eq!(people(&s), of(&[("MT", "ナイト"), ("ST", "戦士・暗黒騎士"), ("H1", "")]));
    assert_eq!(names(b.plan("p1")), ["ナイト", "白魔道士", "忍者", "吟遊詩人"]);
    assert_eq!((head(&s, "1組", "m0"), head(&s, "2組", "m3")), ("ナイト".into(), "黒魔道士".into()));
    assert_eq!(b.people, a.people);
    let visible: Vec<String> = s.book().tabs.into_iter().filter(|t| !t.hidden).map(|t| t.title).collect();
    assert_eq!(visible, ["1組", "2組", "日程", "メンバー"]);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 見出しで選び直すと、その列のジョブだけが変わる。使えないスキルとそのメモは外れ、戻すと戻る。もう1人がアプリで直したものも残る
#[test]
fn a_job_chosen_in_the_head_changes_only_that_column() {
    let (s, mut a, mut b) = two_groups();
    let veil = a.plan("p1").add_placement("m0", "pld_divine_veil", 19.0);
    a.plan("p1").add_placement("m0", "reprisal", 19.0);
    a.plan("p1").add_comment(CommentTarget::Placement(veil.clone()), "MT", "早めに");
    a.ok(&s);
    b.ok(&s);
    pick(&s, "1組", "m0", "忍者");
    b.plan("p1").add_placement("m1", "whm_temperance", 18.0);
    b.plan("p1").add_placement("m0", "pld_passage", 40.0);
    let r = b.ok(&s);
    let told = format!("{r:?}");
    assert!(told.contains("「ナイト」を「忍者」に変えたので") && told.contains("元のジョブに戻すと戻ります"), "{told}");
    a.ok(&s);
    for pc in [&mut a, &mut b] {
        let p = pc.plan("p1");
        assert_eq!(names(p), ["忍者", "白魔道士", "忍者2", "吟遊詩人"]);
        assert_eq!((p.placements.len(), p.members[0].parked.len(), p.comments.len()), (1, 3, 0));
    }
    assert_eq!(head(&s, "1組", "m2"), "忍者2", "番号も、見出しに書く");
    assert_eq!(names(a.plan("p2")), ["戦士", "学者", "竜騎士", "黒魔道士"]);
    assert_eq!(people(&s).len(), 3);
    assert_quiet(&s, [&mut a, &mut b]);
    // 外れているあいだに、アプリで攻撃を動かす。もう1台が戻す
    let e = a.plan("p1").events[0].id.clone();
    a.plan("p1").placements.clear();
    a.plan("p1").event_mut(&e).unwrap().time = 21.0;
    pick(&s, "1組", "m0", "ナイト");
    a.ok(&s);
    b.ok(&s);
    for pc in [&mut a, &mut b] {
        let p = pc.plan("p1");
        assert_eq!(p.placements.iter().filter(|x| x.member_id == "m0").count(), 3);
        assert!(p.members[0].parked.is_empty() && p.comments_for(&CommentTarget::Placement(veil.clone())).count() == 1);
    }
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 右端の「＋ ジョブ」で列を足し、見出しを空にすると列が消える。読めない字は、残して知らせる。部屋のメンバーは変わらない
#[test]
fn columns_are_added_and_removed_from_the_sheet() {
    let (s, mut a, mut b) = two_groups();
    a.schedule.set_reply(&a.schedule.sessions[0].id.clone(), "MT", Some(Attend::Yes));
    pick(&s, "1組", "", "忍者");
    pick(&s, "1組", "m0", "");
    pick(&s, "1組", "m1", "だれか");
    pick(&s, "2組", "m1", "ヒーラー");
    let r = a.ok(&s);
    b.ok(&s);
    for pc in [&mut a, &mut b] {
        assert_eq!(names(pc.plan("p1")), ["白魔道士", "忍者", "吟遊詩人", "忍者2"]);
        assert_eq!(names(pc.plan("p2")), ["戦士", "ヒーラー", "竜騎士", "黒魔道士"]);
        assert_eq!((pc.people.len(), pc.schedule.sessions[0].replies.len()), (3, 1));
    }
    assert!(format!("{r:?}").contains("「だれか」というジョブはない"), "{r:?}");
    assert_eq!(head(&s, "1組", "m1"), "だれか");
    pick(&s, "1組", "m1", "占星術師");
    a.ok(&s);
    b.ok(&s);
    assert_eq!(names(b.plan("p1"))[0], "占星術師");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 2人が同じ列を違うジョブにしたら、どちらにするかを1度だけ選ぶ
#[test]
fn a_column_given_two_jobs_is_one_conflict() {
    for (choice, want) in [(Choice::Local, "暗黒騎士"), (Choice::Remote, "タンク")] {
        let (s, mut a, _) = two_groups();
        let book = raid_room_core::SkillBook::bundled();
        a.plan("p1").set_member_job(&book, "m0", "DRK");
        pick(&s, "1組", "m0", "タンク");
        let r = a.try_sync(&s, None).unwrap();
        let Some(RoomStop::Conflicts { key, conflicts }) = r.stop else { panic!("{r:?}") };
        let said: Vec<_> = conflicts.iter().map(|c| (c.label.as_str(), c.local.as_str(), c.remote.as_str())).collect();
        assert_eq!(said, [("「ナイト」の列のジョブ", "暗黒騎士", "タンク（未定）")]);
        let choices = conflicts.into_iter().map(|c| (c.key, choice)).collect();
        assert!(a.try_sync(&s, Some((key, choices))).unwrap().stop.is_none());
        assert_eq!(names(a.plan("p1"))[0], want);
        assert_eq!(head(&s, "1組", "m0"), want);
    }
}

/// メンバーは、アプリとシートのどちらで足しても、直しても、消してもよい。出欠は名前に付いてくる。軽減表は変わらない
#[test]
fn people_are_edited_on_both_sides() {
    let (s, mut a, mut b) = two_groups();
    let day = a.schedule.sessions[0].id.clone();
    a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
    a.schedule.set_reply(&day, "ST", Some(Attend::No));
    a.ok(&s);
    b.ok(&s);
    let plans = (a.plan("p1").to_json(), a.plan("p2").to_json());
    // アプリ: MT の名前、H1 のジョブ、D1 を足す。シート: MT のサブ、ST の名前、行を足す、略称で書く
    a.rename("MT", "タンク1");
    a.people[2].toggle_job("学者");
    a.people.push(person("x9", "D1", &["赤魔道士", "黒魔道士"]));
    set_member(&s, "MT", R_JOB + 1, "ガンブレイカー");
    set_member(&s, "ST", R_NAME, "タンク2");
    s.edit(|b| b.tab("メンバー").type_row(0, &[(R_NAME, "D2"), (R_JOB, "NIN"), (R_JOB + 2, "侍")]));
    let r = a.ok(&s);
    b.ok(&s);
    let want = [
        ("タンク1", "ナイト・ガンブレイカー"),
        ("タンク2", "戦士・暗黒騎士"),
        ("H1", "学者"),
        ("D1", "赤魔道士・黒魔道士"),
        ("D2", "忍者・侍"),
    ];
    assert_eq!(people(&s), want.map(|(n, j)| (n.to_string(), j.to_string())), "{r:?}");
    assert_eq!(b.people, a.people);
    for pc in [&a, &b] {
        let answers: Vec<_> = pc.schedule.sessions[0].replies.iter().map(|(n, r)| (n.as_str(), r.status)).collect();
        assert_eq!(answers, [("タンク1", Attend::Yes), ("タンク2", Attend::No)]);
    }
    assert_quiet(&s, [&mut a, &mut b]);
    // 消す。同じ人の名前を両方で直したら、シートにそろえて知らせる
    a.people.retain(|p| p.name != "D1");
    a.rename("タンク1", "あ");
    set_member(&s, "D2", R_NAME, "");
    set_member(&s, "タンク1", R_NAME, "い");
    let r = a.ok(&s);
    b.ok(&s);
    assert!(notice_texts(&r.room_notices).iter().any(|n| n.contains("シートの「い」にそろえました")), "{r:?}");
    assert_eq!(people(&s).into_iter().map(|p| p.0).collect::<Vec<_>>(), ["い", "タンク2", "H1"]);
    assert_eq!(b.schedule.sessions[0].replies["い"].status, Attend::Yes);
    assert_eq!((a.plan("p1").to_json(), a.plan("p2").to_json()), plans);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 読めないジョブは、書かれたまま残して理由を書く。一覧から選び直せば消える
#[test]
fn an_unreadable_job_of_a_person_stays_until_fixed() {
    let (s, mut a, mut b) = two_groups();
    set_member(&s, "H1", R_JOB, "ヒラ");
    let r = a.ok(&s);
    let told = notice_texts(&r.room_notices);
    assert_eq!(told.iter().filter(|n| n.contains("「H1」のジョブ「ヒラ」が読めません")).count(), 1, "{r:?}");
    b.ok(&s);
    let note = |s: &FakeSheets| {
        let mut book = s.book();
        let r = row_of(&mut book, "メンバー", "H1");
        book.tab("メンバー").paint(r, R_JOB).cell()["note"].as_str().map(str::to_string)
    };
    assert!(note(&s).is_some_and(|n| n.contains("一覧から選んで")));
    assert_eq!((people(&s)[2].1.as_str(), a.people[2].jobs().count()), ("ヒラ", 0));
    b.people[2].toggle_job("学者");
    b.ok(&s);
    a.ok(&s);
    assert_eq!((people(&s)[2].1.as_str(), note(&s)), ("学者", None));
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 部屋から外した人の出欠の列は、答えがなければ「日程」からも消える
#[test]
fn a_member_who_left_has_no_column_in_the_schedule() {
    let head = |s: &FakeSheets| s.book().tab("日程").cells[0].iter().map(crate::layout::cell_str).collect::<Vec<_>>();
    let (s, mut a, mut b) = two_groups();
    set_member(&s, "ST", R_NAME, "");
    a.people.retain(|p| p.name != "H1");
    a.ok(&s);
    b.ok(&s);
    let left = head(&s);
    assert!(left.contains(&"MT".to_string()) && !left.iter().any(|n| n == "ST" || n == "H1"), "{left:?}");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 「参加」は、今日からの練習日なら、まだ答えていない人の数も出す。助っ人の空きは数えない
#[test]
fn the_count_tells_how_many_members_have_not_answered() {
    let (s, mut a, _) = two_groups();
    let day = a.schedule.sessions[0].id.clone();
    a.schedule.set_reply(&day, "助っ人", Some(Attend::Yes));
    a.ok(&s);
    let mut book = s.book();
    let t = book.tab("日程");
    let head: Vec<String> = t.cells[0].iter().map(crate::layout::cell_str).collect();
    let n = a.people.len();
    assert_eq!(head[SCHEDULE_HEADERS.len() + n], "助っ人", "{head:?}");
    let col = |i: usize| crate::sync::request::col_name(SCHEDULE_HEADERS.len() + i);
    let (first, member, guest) = (col(0), col(n - 1), col(n));
    let got = crate::layout::cell_str(&t.cells[1][S_COUNT]);
    let yes = format!("COUNTIF({first}2:{guest}2,\"○*\")");
    let m = format!("{first}2:{member}2");
    let left = format!("(COLUMNS({m})-COUNTIF({m},\"○*\")-COUNTIF({m},\"△*\")-COUNTIF({m},\"×*\"))");
    assert_eq!(got, format!("=IF($C2=\"\",\"\",IF(AND($C2>=TODAY(),{left}>0),{yes}&\"（未回答 \"&{left}&\"）\",{yes}))"));
}

/// 前の版のシート（枠に人の名前があり、見出しは「名前 ジョブ」）から上がる。上がる前に前のシートで直したものも取り込み、
/// 部屋の人と出欠は残る。だれも入っていなかった枠の人は、残さない
#[test]
fn a_sheet_with_names_on_the_seats_is_brought_up_to_date() {
    let (s, mut a, mut b) = two_groups();
    let day = a.schedule.sessions[0].id.clone();
    a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
    a.plan("p1").add_placement("m1", "whm_aquaveil", 19.0);
    let id = a.plan("p1").placements[0].id.clone();
    a.plan("p1").placement_mut(&id).unwrap().target = Some("m0".into());
    a.people.push(person("u8", "枠9", &[]));
    a.people.push(person("u9", "D4", &["黒魔道士"]));
    a.ok(&s);
    b.ok(&s);
    let old = ["だれか", "H1", "D1", "D3"];
    s.edit(|b| {
        let t = b.tab("_meta");
        let r = t.cells.iter().position(|r| r[0] == "schema").unwrap();
        t.put(r, 1, json!("2"));
        let t = b.tab("_members");
        let c = t.cells[0].iter().position(|v| v == "name").unwrap();
        for (i, name) in old.iter().enumerate() {
            t.put(i + 1, c, json!(name));
        }
        let t = b.tab("_people");
        let r = t.cells.iter().position(|r| r.contains(&json!("枠9"))).unwrap();
        t.put(r, 3, json!("空き"));
        for c in [5, 4] {
            t.resize(false, false, c, c + 1).unwrap();
        }
        // 前の版の「メンバー」は、サブの列がない
        let t = b.tab("メンバー");
        for c in [R_JOB + 2, R_JOB + 1] {
            t.resize(false, false, c, c + 1).unwrap();
        }
        for r in 1..=5 {
            let (n, j) = (t.cells[r][R_NAME].clone(), t.cells[r][R_JOB].clone());
            t.put(r, R_SNAP, json!(json!({ "n": n, "j": j }).to_string()));
        }
        for t in b.tabs.iter_mut() {
            t.metadata.iter_mut().for_each(|m| m.2 = m.2.replace("|6|", "|5|"));
        }
        for (i, name) in old.iter().enumerate() {
            let c = head_col(b, "1組", &format!("m{i}"));
            let job = b.tab("1組").cells[0][c].clone();
            b.tab("1組").put(0, c, json!(format!("{name} {}", job.as_str().unwrap())));
        }
        let c = head_col(b, "1組", "");
        b.tab("1組").put(0, c, json!("＋ 参加者"));
        // 対象は、人の名前で書かれている
        let t = b.tab("1組");
        let (r, c) = t.cells.iter().enumerate().skip(9).find_map(|(r, x)| Some((r, x.iter().position(|v| v == "ナイト")?))).unwrap();
        t.put(r, c, json!("だれか"));
        // 上がる前に、前のシートで直した
        let c = head_col(b, "1組", "m2");
        b.tab("1組").put(0, c, json!("D1 竜騎士"));
    });
    let r = b.ok(&s);
    assert!(r.plans.iter().all(|p| p.report.sheet_edits.warnings.is_empty()) && r.room_notices.is_empty(), "{r:?}");
    a.ok(&s);
    for pc in [&mut a, &mut b] {
        assert_eq!(names(pc.plan("p1")), ["ナイト", "白魔道士", "竜騎士", "吟遊詩人"]);
        assert_eq!(pc.plan("p1").placements[0].target.as_deref(), Some("m0"));
        assert_eq!(pc.schedule.sessions[0].replies["MT"].status, Attend::Yes);
        assert_eq!(
            pc.people.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["MT", "ST", "D4"],
            "ジョブのない「H1」は、前の版が枠の数だけ入れた名前"
        );
    }
    assert_eq!((head(&s, "1組", "m2"), head(&s, "1組", "")), ("竜騎士".into(), ADD_LABEL.into()));
    assert_eq!(b.people[1].subs.len(), 0, "前の版にサブはない。アプリの控えと同じなら、シートに合わせる");
    assert_quiet(&s, [&mut a, &mut b]);
}

/// もっと前の版（軽減表ごとに「軽減表」「コメント」「担当」「メンバー」）から上がる。前のタブは消さずに隠し、
/// 枠にだけあった名前は、部屋のメンバーにする
#[test]
fn a_sheet_from_the_first_version_is_brought_up_to_date() {
    let (s, mut a, mut b) = two_groups();
    let id = a.plan("p1").add_comment(CommentTarget::Member { member: "m0".into(), time: 60.0 }, "MT", "無敵");
    a.plan("p1").add_reply(&id, "ST", "了解");
    a.people.clear();
    a.ok(&s);
    b.ok(&s);
    let plans: Vec<Plan> = ["p1", "p2"].iter().map(|id| a.plan(id).clone()).collect();
    s.edit(|b| {
        b.tabs.retain(|t| !["_people", "メンバー"].contains(&t.title.as_str()));
        let t = b.tab("_meta");
        let r = t.cells.iter().position(|r| r[0] == "schema").unwrap();
        t.put(r, 1, json!("1"));
        let t = b.tab("_members");
        let c = t.cells[0].iter().position(|v| v == "name").unwrap();
        for (i, name) in ["MT", "あ", "い", "D3", "あ", "う", "D2", "D4"].iter().enumerate() {
            t.put(i + 1, c, json!(name));
        }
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
            b.tabs.push(c);
            for (k, kind) in [(1, "members"), (2, "duties")] {
                let mut t = super::fake::Tab::empty(at + k, &format!("{} {kind}", p.title), 20, 6);
                t.metadata = mark(id, kind, at + k);
                b.tabs.push(t);
            }
        }
        // 上がる前に、前のタブで直した
        let r = row_of(b, "1組 コメント", "無敵");
        b.tab("1組 コメント").put(r, crate::layout::C_BODY, json!("無敵は次に"));
    });
    let r = a.ok(&s);
    assert!(r.plans.iter().all(|p| p.report.sheet_edits.warnings.is_empty()), "{r:?}");
    assert!(r.plans.iter().all(|p| p.report.notes.iter().any(|n| n.contains("部屋の「メンバー」に書き直してください"))), "{r:?}");
    b.ok(&s);
    for pc in [&mut a, &mut b] {
        let bodies: Vec<&str> = pc.plan("p1").comments.iter().map(|c| c.body.as_str()).collect();
        assert_eq!(bodies, ["無敵は次に", "了解"]);
        assert_eq!(names(pc.plan("p1")), ["ナイト", "白魔道士", "忍者", "吟遊詩人"]);
    }
    let book = s.book();
    let visible: Vec<&str> = book.tabs.iter().filter(|t| !t.hidden).map(|t| t.title.as_str()).collect();
    assert_eq!(visible, ["1組", "2組", "日程", "メンバー"]);
    assert_eq!(book.tabs.iter().filter(|t| t.hidden && t.title.contains("（前の版）")).count(), 6);
    assert_eq!(people(&s).into_iter().map(|p| p.0).collect::<Vec<_>>(), ["あ", "い", "う"]);
    a.ok(&s);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 同期が書いているあいだ（どの要求のあいだでも）に、見出しで選び直し・足し、メンバーのシートを直しても、次の同期で取り込まれる
#[test]
fn choices_made_while_writing_survive() {
    let mut steps = 0;
    for at in (0..).step_by(7) {
        let (s, mut a, mut b) = two_groups();
        a.plan("p1").add_event("足す攻撃", 10.0, DamageType::Magic);
        a.plan("p1").add_comment(CommentTarget::Time(33.0), "app", "ここ");
        a.people[0].toggle_job("戦士");
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = count.clone();
        s.during_batch(move |b| {
            if n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) != at {
                return;
            }
            let c = head_col(b, "1組", "m2");
            b.tab("1組").put(0, c, json!("竜騎士"));
            let c = head_col(b, "1組", "");
            b.tab("1組").put(0, c, json!("戦士"));
            let r = row_of(b, "メンバー", "H1");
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
            assert_eq!(names(pc.plan("p1")), ["ナイト", "白魔道士", "竜騎士", "吟遊詩人", "戦士"], "{at}");
            assert_eq!((pc.people[2].name.as_str(), pc.people[0].subs.len()), ("学者さん", 1), "{at}");
        }
        assert_quiet(&s, [&mut a, &mut b]);
    }
    assert!(steps > 30, "{steps}");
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

/// 閉じている（隠れている）メモの列の、枠の ID
fn shut(s: &FakeSheets, tab: &str) -> Vec<String> {
    let mut b = s.book();
    let t = b.tab(tab);
    // グループの右端がメモの列。その左は、使っていない回復魔法
    let key = |c: usize| t.cells[KEY_ROW][c].as_str().unwrap().trim_start_matches("memo:").to_string();
    for (a, b, collapsed) in &t.groups {
        assert!((*a..*b).all(|c| t.hidden_cols.contains(&c) == *collapsed), "{a}");
    }
    let mut v: Vec<String> = t.groups.iter().filter(|g| g.2).map(|g| key(g.1 - 1)).collect();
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
        t.groups.iter_mut().filter(|g| g.1 == open + 1).for_each(|g| g.2 = false);
        let shown: Vec<usize> = t.groups.iter().filter(|g| [open + 1, free + 1].contains(&g.1)).flat_map(|g| g.0..g.1).collect();
        t.groups.retain(|g| g.1 != free + 1);
        t.hidden_cols.retain(|c| !shown.contains(c));
    });
    pick(&s, "1組", "m0", "戦士"); // スキルの数が変わり、列が動く
    a.plan("p1").add_event("足す攻撃", 90.0, DamageType::Magic);
    for _ in 0..2 {
        a.ok(&s);
        assert_eq!(shut(&s, "1組"), ["m0", "m3"]);
        assert_eq!(s.book().tab("1組").groups.len(), 3);
        a.plan("p1").add_event("また足す攻撃", 100.0, DamageType::Magic);
    }
    // 人の作ったほかのグループがあっても、同期できる
    s.edit(|b| b.tab("1組").groups.push((3, 5, true)));
    pick(&s, "1組", "", "竜騎士");
    a.ok(&s);
    b.ok(&s);
    assert_eq!(names(b.plan("p1")), ["戦士", "白魔道士", "忍者", "吟遊詩人", "竜騎士"]);
    assert!(s.book().tab("1組").groups.contains(&(3, 5, true)));
}

/// 使っていない回復魔法の列は、メモと一緒に畳む。シートで使い始めた列は見えるところに出て、やめたら戻る。
/// 列の場所は変わらない（動くと、同時に書いた人のチェックが消える）。人が開いていれば開いたまま
#[test]
fn unused_heal_spells_fold_with_the_memo() {
    let (s, mut a, mut b) = two_groups();
    // 「1組」の、白魔道士（m1）の畳んだ列と、メディガの列の場所
    let folded = |s: &FakeSheets| {
        let mut b = s.book();
        let t = b.tab("1組");
        let g = *t.groups.iter().find(|g| t.cells[KEY_ROW][g.1 - 1] == note_key("m1")).unwrap();
        let keys: Vec<String> = (g.0..g.1).map(|c| t.cells[KEY_ROW][c].as_str().unwrap().to_string()).collect();
        (keys, g.2)
    };
    let col = |b: &mut Book, key: &str| b.tab("1組").cells[KEY_ROW].iter().position(|k| k == key).unwrap();
    let (medica, asylum) = ("m1|whm_medica3", "m1|whm_asylum");
    let order = |s: &FakeSheets| s.book().tab("1組").cells[KEY_ROW].clone();
    let at_first = order(&s);
    let (keys, shut) = folded(&s);
    assert!(shut && keys.iter().any(|k| k == medica) && !keys.iter().any(|k| k == asylum), "{keys:?}");

    // 開いて、チェックを入れる
    let n = keys.len();
    let tick = |s: &FakeSheets, on: bool| {
        s.edit(|b| {
            let r = b.tab("1組").cells.iter().position(|r| r.iter().any(|v| v == "全体攻撃")).unwrap();
            let c = col(b, medica);
            b.tab("1組").put(r, c, json!(on));
        })
    };
    tick(&s, true);
    a.ok(&s);
    b.ok(&s);
    let uses = |p: &Pc| p.plans[0].1.placements.iter().filter(|p| p.skill_id == "whm_medica3").count();
    assert_eq!((uses(&a), uses(&b)), (1, 1));
    let (keys, shut) = folded(&s);
    // 左のハート・オブ・ラプチャーも一緒に出る
    assert!(shut && keys.len() == n - 2 && !keys.iter().any(|k| k == medica), "使っている列は、畳んだところに残さない: {keys:?}");
    assert_eq!(order(&s), at_first, "列は動かない");
    let mut book = s.book();
    let c = col(&mut book, medica);
    assert!(!book.tab("1組").hidden_cols.contains(&c));
    drop(book);
    assert_quiet(&s, [&mut a, &mut b]);

    // 人が開いておけば、列が戻っても開いたまま
    s.edit(|b| {
        let end = col(b, &note_key("m1")) + 1;
        let t = b.tab("1組");
        let g = t.groups.iter_mut().find(|g| g.1 == end).unwrap();
        g.2 = false;
        let g = *g;
        t.hidden_cols.retain(|c| !(g.0..g.1).contains(c));
    });
    tick(&s, false);
    a.ok(&s);
    b.ok(&s);
    assert_eq!((uses(&a), uses(&b)), (0, 0));
    let (keys, shut) = folded(&s);
    assert!(!shut && keys.len() == n, "{keys:?}");
    assert_eq!(order(&s), at_first);
    assert_quiet(&s, [&mut a, &mut b]);
}

/// 読めない文字が残っている回復魔法の列は、畳まない。人が使っている列までまとめたグループは、外さない
#[test]
fn kept_text_is_not_folded_and_own_groups_stay() {
    let (s, mut a, mut b) = two_groups();
    let col = |b: &mut Book, key: &str| b.tab("1組").cells[KEY_ROW].iter().position(|k| k == key).unwrap();
    s.edit(|b| {
        let r = b.tab("1組").cells.iter().position(|r| r.iter().any(|v| v == "全体攻撃")).unwrap();
        let c = col(b, "m1|whm_cure3");
        b.tab("1組").put(r, c, json!("あとで"));
    });
    a.ok(&s);
    let mut book = s.book();
    let c = col(&mut book, "m1|whm_cure3");
    assert!(!book.tab("1組").hidden_cols.contains(&c));
    assert!(book.tab("1組").cells.iter().any(|r| r.get(c).is_some_and(|v| v == "あとで")));
    drop(book);

    let id = "m1".to_string();
    a.plan("p1").add_placement(&id, "whm_medica3", 21.0);
    a.ok(&s);
    let mut mine = (0, 0, true);
    s.edit(|b| {
        let (from, end) = (col(b, "m1|whm_medica3"), col(b, &note_key("m1")) + 1);
        let t = b.tab("1組");
        t.groups.retain(|g| g.1 != end);
        mine = (from, end, true);
        t.groups.push(mine);
    });
    a.plan("p1").add_event("足す攻撃", 90.0, DamageType::Magic);
    a.ok(&s);
    b.ok(&s);
    assert!(s.book().tab("1組").groups.contains(&mine), "{:?}", s.book().tab("1組").groups);
}

/// 前の版の、メモだけのグループは、閉じたまま回復魔法の列も入る
#[test]
fn old_memo_groups_take_in_the_heal_spells() {
    let (s, mut a, _) = two_groups();
    s.edit(|b| {
        let t = b.tab("1組");
        // 前の版には、回復魔法の列がない
        let g = *t.groups.iter().find(|g| t.cells[KEY_ROW][g.1 - 1] == note_key("m1")).unwrap();
        t.cells[KEY_ROW][g.0..g.1 - 1].fill(json!(""));
        t.groups.iter_mut().filter(|x| x.1 == g.1).for_each(|x| x.0 = g.1 - 1);
    });
    a.plan("p1").add_event("足す攻撃", 90.0, DamageType::Magic);
    a.ok(&s);
    let mut b = s.book();
    let t = b.tab("1組");
    let g = *t.groups.iter().find(|g| t.cells[KEY_ROW][g.1 - 1] == note_key("m1")).unwrap();
    assert!(g.2 && g.1 - g.0 > 1 && (g.0..g.1).all(|c| t.hidden_cols.contains(&c)));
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
