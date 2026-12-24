//! 人がシートでしたこと（色・メモ、行のコピー、一部の列だけの並べ替え、行の削除）が、同期で壊れず残ることを確かめる
//! （docs/specs/sheet-sync.md の 5.7・5.8）。同期の最中の割り込みは [`super::race_tests`]。

use raid_room_core::{Attend, DamageType};

use super::fake::{Book, FakeSheets};
use super::race_tests::{assert_settled, attack_row, rename_attack, start};
use super::*;
use crate::layout::{COL_TAG, COL_TIME};
use crate::member_view::M_NAME;
use crate::schedule_view::{S_DATE, S_MEMO};

// ─── 人が付けた色とメモ ───

pub(super) fn bg(hex: u32) -> Value {
    json!({ "backgroundColor": rgb(hex) })
}

pub(super) const YELLOW: u32 = 0xffff00;

/// 人が付けたものだけ
pub(super) fn mine(book: &mut Book, tab: &str, r: usize, c: usize) -> Value {
    book.tab(tab).paint(r, c).by_people().cell()
}

fn row_of(book: &mut Book, tab: &str, text: &str) -> usize {
    book.tab(tab).cells.iter().position(|r| r.iter().any(|v| v == text)).unwrap()
}

/// 人が付けた色とメモは、タブのほかのところが変わっても残り、行と列が動けば一緒に動く。アプリの色とメモは新しくなる
#[test]
fn colors_and_notes_people_added_are_kept() {
    let (s, mut a, _) = start();
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "アプリのメモ");
    a.sync(&s);
    let how = s.book().tab("軽減表").paint(0, FIXED_KEYS.len()).cell()["note"].as_str().unwrap().to_string();
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        let t = b.tab("軽減表");
        t.dress(r, COL_NAME, bg(YELLOW));
        t.dress(r, COL_NAME, json!({ "note": "ここは無敵", "strikethrough": true }));
        t.dress(r, FIXED_KEYS.len(), bg(0x00ff00));
        // アプリのメモの続きに書いた
        t.dress(0, FIXED_KEYS.len(), json!({ "note": format!("{how}\n人の続き") }));
        t.rules.push(json!({ "ranges": [], "booleanRule": { "format": { "backgroundColor": rgb(YELLOW) } } }));
        let r = row_of(b, "コメント", "アプリのメモ");
        b.tab("コメント").dress(r, 4, bg(YELLOW));
        b.tab("メンバー").dress(1, M_NAME, bg(YELLOW));
        b.tab("日程").dress(1, S_MEMO, json!({ "note": "会場" }));
        let r = row_of(b, "担当", "リプライザル");
        b.tab("担当").dress(r, 1, bg(YELLOW));
    });
    // 行と列が増え、動き、色を付けた攻撃の区分も変わる
    let id = a.plan.events.iter().find(|e| e.name == "強攻撃").unwrap().id.clone();
    a.plan.event_mut(&id).unwrap().time = 5.0;
    a.plan.event_mut(&id).unwrap().raidwide = true;
    a.plan.add_event("足す攻撃", 3.0, DamageType::Magic);
    a.plan.add_placement("m1", "rampart", 2.0);
    a.plan.members.swap(0, 1);
    let h1 = a.plan.add_member("H1", None);
    a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), &h1, "WHM");
    a.schedule.add("2027-01-01", "21:00", "24:00", "b");
    let key = |b: &mut Book| b.tab("軽減表").cells[KEY_ROW][FIXED_KEYS.len()].clone();
    let col = key(&mut s.book());
    for _ in 0..2 {
        a.sync(&s);
        let mut b = s.book();
        let r = attack_row(&mut b, "強攻撃");
        let c = b.tab("軽減表").cells[KEY_ROW].iter().position(|k| *k == col).unwrap();
        assert!(c > FIXED_KEYS.len(), "列が動いた");
        assert_eq!(
            mine(&mut b, "軽減表", r, COL_NAME),
            json!({ "userEnteredFormat": { "backgroundColor": rgb(YELLOW), "textFormat": { "strikethrough": true } }, "note": "ここは無敵" })
        );
        assert_eq!(mine(&mut b, "軽減表", r, c), json!({ "userEnteredFormat": bg(0x00ff00) }));
        assert_eq!(mine(&mut b, "軽減表", 0, c), json!({ "note": "人の続き" }));
        assert!(b.tab("軽減表").paint(0, c).cell()["note"].as_str().unwrap().contains(HOW_TO_FILL));
        let row = row_of(&mut b, "コメント", "アプリのメモ");
        assert_eq!(mine(&mut b, "コメント", row, 4), json!({ "userEnteredFormat": bg(YELLOW) }));
        assert_eq!(mine(&mut b, "メンバー", 2, M_NAME)["userEnteredFormat"]["backgroundColor"], rgb(YELLOW));
        assert_eq!(mine(&mut b, "日程", 2, S_MEMO), json!({ "note": "会場" }));
        let row = row_of(&mut b, "担当", "リプライザル");
        let c = b.tab("担当").cells[row].iter().position(|v| v == "リプライザル").unwrap();
        assert_eq!(mine(&mut b, "担当", row, c), json!({ "userEnteredFormat": bg(YELLOW) }));
        // 付けたところ以外には、人の色もメモもない（挿入した行に、隣の色が広がらない）
        let count = |t: &super::fake::Tab| t.paints.iter().flatten().filter(|p| p.by_people() != Paint::default()).count();
        let counts: Vec<usize> = b.tabs.iter().filter(|t| !t.hidden).map(count).collect();
        assert_eq!(counts, [3, 1, 1, 1, 1], "{:?}", b.tabs.iter().map(|t| &t.title).collect::<Vec<_>>());
        let rules = &b.tab("軽減表").rules;
        assert_eq!(rules.iter().filter(|r| r["booleanRule"]["format"]["backgroundColor"] == rgb(YELLOW)).count(), 1);
        assert_eq!(rules.len(), 1 + 1 + 2 * 3, "アプリの条件付き書式は増えない");
        // もう一度、別のところを変える
        a.plan.add_event("また足す攻撃", 1.0, DamageType::Magic);
    }
}

/// 読み取れなかった書き込みの色と理由は、直せば消える。人がそこに付けたメモは残る
#[test]
fn the_apps_marks_go_away_but_peoples_notes_stay() {
    let (s, mut a, _) = start();
    let c = FIXED_KEYS.len();
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        b.tab("軽減表").put(r, c, json!("あとで"));
        b.tab("軽減表").dress(r, c, json!({ "note": "相談する" }));
    });
    a.sync(&s);
    let r = attack_row(&mut s.book(), "全体攻撃");
    let now = s.book().tab("軽減表").paint(r, c).cell();
    assert_eq!(now["userEnteredFormat"], bg(KEPT_BG));
    assert!(now["note"].as_str().unwrap().starts_with("相談する\n"), "{now}");
    s.edit(|b| b.tab("軽減表").put(r, c, json!(false)));
    a.sync(&s);
    assert_eq!(s.book().tab("軽減表").paint(r, c).cell(), json!({ "note": "相談する" }));
}

/// アプリの付ける色は、どれも人の色と見分けられる（色を足したら `is_app_color` にも足す）
#[test]
fn every_color_the_app_uses_is_known() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        b.tab("コメント").type_row(1, &[(1, "あとで"), (4, "x")]);
        b.tab("日程").type_row(1, &[(S_DATE, "未定")]);
    });
    for job in ["WHM", "DRG", "BRD", "BLM"] {
        let id = a.plan.add_member(job, None);
        a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), &id, job);
    }
    a.plan.add_member("空き", None);
    let id = a.plan.events[1].id.clone();
    a.plan.event_mut(&id).unwrap().tankbuster = true;
    a.sync(&s);
    for t in &s.book().tabs {
        let people: Vec<Value> = t.paints.iter().flatten().map(|p| p.by_people().cell()).filter(|c| *c != json!({})).collect();
        assert!(people.is_empty(), "{}: {people:?}", t.title);
    }
    // 条件付き書式も、作り直すたびに増えない
    let count = |s: &FakeSheets| s.book().tabs.iter().map(|t| (t.title.clone(), t.rules.len())).collect::<Vec<_>>();
    let before = count(&s);
    a.plan.add_event("足す攻撃", 3.0, DamageType::Magic);
    a.schedule.add("2027-02-01", "21:00", "24:00", "b");
    a.sync(&s);
    assert_eq!(count(&s), before);
}

/// 同期が書いている最中に付けた色とメモも、行の数が変わらなければ残る
#[test]
fn colors_added_while_writing_survive() {
    let (s, mut a, _) = start();
    let id = a.plan.events[0].id.clone();
    a.plan.event_mut(&id).unwrap().name = "新しい名前".into();
    let mut done = false;
    s.during_batch(move |b| {
        if !std::mem::replace(&mut done, true) {
            let r = attack_row(b, "強攻撃");
            b.tab("軽減表").dress(r, COL_NAME, json!({ "backgroundColor": rgb(YELLOW), "note": "割り込み" }));
        }
    });
    a.sync(&s);
    let mut b = s.book();
    let r = attack_row(&mut b, "強攻撃");
    assert_eq!(mine(&mut b, "軽減表", r, COL_NAME), json!({ "userEnteredFormat": bg(YELLOW), "note": "割り込み" }));
}

// ─── 行のコピー ───

/// 行を、隠し列ごとコピーして `to` 行目に挿入する
fn copy_row(book: &mut Book, tab: &str, from: usize, to: usize) {
    let t = book.tab(tab);
    let row = t.cells[from].clone();
    t.resize(true, true, to, to + 1).unwrap();
    row.into_iter().enumerate().for_each(|(c, v)| t.put(to, c, v));
}

fn attacks(p: &Plan) -> Vec<(&str, f32)> {
    p.events.iter().map(|e| (e.name.as_str(), e.time)).collect()
}

/// 攻撃の行をコピーして直すと、新しい攻撃になる。元の行の上に貼っても、下に貼っても同じで、元の攻撃は変わらない
#[test]
fn an_edited_copy_of_an_attack_becomes_a_new_one() {
    for above in [true, false] {
        let (s, mut a, _) = start();
        let original = a.plan.events.iter().find(|e| e.name == "全体攻撃").unwrap().clone();
        let old = a.plan.placements[0].clone();
        s.edit(|b| {
            let r = attack_row(b, "全体攻撃");
            let to = if above { r } else { r + 1 };
            copy_row(b, "軽減表", r, to);
            b.tab("軽減表").put(to, COL_NAME, json!("コピーした攻撃"));
            b.tab("軽減表").put(to, COL_TIME, json!(90.0 / 1440.0));
            b.tab("軽減表").dress(to, COL_NAME, bg(YELLOW));
        });
        let r = a.sync(&s);
        assert_eq!(attacks(&a.plan), [("全体攻撃", 20.0), ("強攻撃", 60.0), ("コピーした攻撃", 90.0)], "{above}");
        assert_eq!(format!("{:?}", a.plan.event(&original.id)), format!("{:?}", Some(&original)));
        assert_eq!(format!("{:?}", a.plan.placement(&old.id)), format!("{:?}", Some(&old)));
        // チェックと区分・種類も写る
        let new = &a.plan.events[2];
        assert_eq!((new.damage_type, new.raidwide), (original.damage_type, original.raidwide));
        assert!(a.plan.placements.iter().any(|p| p.skill_id == "reprisal" && p.time == 89.0) && a.plan.placements.len() == 2);
        assert!(r.sheet_edits.warnings.is_empty() && r.sheet_edits.kept.is_empty(), "{:?}", r.sheet_edits);
        // 付けた色も、新しい攻撃の行に付いていく
        let mut b = s.book();
        let r = attack_row(&mut b, "コピーした攻撃");
        assert_eq!(mine(&mut b, "軽減表", r, COL_NAME), json!({ "userEnteredFormat": bg(YELLOW) }));
        let r = attack_row(&mut b, "全体攻撃");
        assert_eq!(mine(&mut b, "軽減表", r, COL_NAME), json!({}));
        assert_settled(&s, &mut a);
    }
}

/// 名前だけを直したコピー: 同じ時刻の攻撃が増える。同じ時刻のスキルは二重に置かない
#[test]
fn a_renamed_copy_at_the_same_time_does_not_double_the_skills() {
    let (s, mut a, _) = start();
    let id = a.plan.placements[0].id.clone();
    a.plan.placement_mut(&id).unwrap().time = 17.5;
    a.sync(&s);
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        copy_row(b, "軽減表", r, r);
        b.tab("軽減表").put(r, COL_NAME, json!("コピーした攻撃"));
    });
    a.sync(&s);
    assert_eq!(a.plan.events.len(), 3);
    assert_eq!(a.plan.placements.len(), 1);
    assert_settled(&s, &mut a);
}

/// 何も直していないコピーは足さずに、知らせて残す。あとから時間を書けば、新しい攻撃になる
#[test]
fn an_untouched_copy_is_added_once_it_gets_a_time() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        b.tab("軽減表").put(r, COL_TAG, json!("T強"));
    });
    a.sync(&s);
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        copy_row(b, "軽減表", r, r);
    });
    let r = a.sync(&s);
    assert_eq!((a.plan.events.len(), r.sheet_edits.warnings.len()), (2, 1));
    a.sync(&s);
    s.edit(|b| {
        let t = b.tab("軽減表");
        let r = t.cells.iter().rposition(|r| r.get(COL_NAME).is_some_and(|v| v == "強攻撃")).unwrap();
        assert_eq!(crate::layout::cell_str(&t.cells[r][COL_ID]), "");
        t.put(r, COL_TIME, json!(100.0 / 1440.0));
    });
    a.sync(&s);
    assert_eq!(attacks(&a.plan)[1..], [("強攻撃", 60.0), ("強攻撃", 100.0)]);
    assert!(a.plan.events[2].tankbuster, "区分も残っている");
    assert_settled(&s, &mut a);
}

/// 時刻だけの行のコピーは、時刻を直せばスキルだけが増える。別の攻撃の行に上書きで貼っても、貼られた攻撃は消えない
#[test]
fn copies_of_free_rows_and_copies_pasted_over_a_row() {
    let (s, mut a, _) = start();
    // 攻撃の行は2つなので、3つ目は時刻だけの行になる
    for t in [55.0, 57.0, 59.0] {
        a.plan.add_placement("m1", "rampart", t);
    }
    a.sync(&s);
    s.edit(|b| {
        let r = row_of(b, "軽減表", crate::layout::FREE_LABEL);
        copy_row(b, "軽減表", r, r);
        b.tab("軽減表").put(r, COL_TIME, json!(250.0 / 1440.0));
        // 「全体攻撃」の行を「強攻撃」の行に上書きで貼って、名前と時間を直した
        let (from, to) = (attack_row(b, "全体攻撃"), attack_row(b, "強攻撃"));
        let row = b.tab("軽減表").cells[from].clone();
        row.into_iter().enumerate().for_each(|(c, v)| b.tab("軽減表").put(to, c, v));
        b.tab("軽減表").put(to, COL_NAME, json!("上書きした攻撃"));
        b.tab("軽減表").put(to, COL_TIME, json!(200.0 / 1440.0));
    });
    a.sync(&s);
    assert_eq!(attacks(&a.plan), [("全体攻撃", 20.0), ("強攻撃", 60.0), ("上書きした攻撃", 200.0)]);
    let mut rampart: Vec<f32> = a.plan.placements.iter().filter(|p| p.skill_id == "rampart").map(|p| p.time).collect();
    rampart.sort_by(f32::total_cmp);
    // 上書きした行の写しは、チェックも写るので 199 秒に
    assert_eq!(rampart, [55.0, 57.0, 59.0, 199.0, 250.0]);
    assert_settled(&s, &mut a);
}

/// コメント・メンバー・日程の行をコピーして直しても、書いた内容が残り、元の行は変わらない
#[test]
fn edited_copies_in_the_other_tabs_are_added() {
    for above in [true, false] {
        let (s, mut a, _) = start();
        a.plan.add_comment(raid_room_core::CommentTarget::Member { member: "m1".into(), time: 30.0 }, "app", "早めに");
        let day = a.schedule.sessions[0].id.clone();
        a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
        a.sync(&s);
        s.edit(|b| {
            let to = if above { 1 } else { 2 };
            copy_row(b, "コメント", 1, to);
            b.tab("コメント").put(to, 2, json!("ST")); // 内容は同じで、相手だけを変えた
            copy_row(b, "メンバー", 1, to);
            b.tab("メンバー").put(to, M_NAME, json!("助っ人"));
            copy_row(b, "日程", 1, to);
            let date = raid_room_core::schedule::serial_from_date("2027-01-15").unwrap();
            b.tab("日程").put(to, S_DATE, json!(date));
        });
        let r = a.sync(&s);
        assert!(r.sheet_edits.kept.is_empty() && r.sheet_edits.warnings.is_empty(), "{above} {:?}", r.sheet_edits);
        let to: Vec<_> = a.plan.comments.iter().map(|c| (c.body.as_str(), c.target.clone())).collect();
        let at = |m: &str| ("早めに", raid_room_core::CommentTarget::Member { member: m.into(), time: 30.0 });
        assert!(to.len() == 2 && to[0] == at("m1") && to[1] == at("m2"), "{to:?}");
        assert_eq!(a.plan.member("m1").unwrap().name, "MT");
        let new = a.plan.members.iter().find(|m| m.name == "助っ人").unwrap();
        assert_eq!((new.job.as_str(), a.plan.members.len()), ("PLD", 3));
        let days: Vec<_> = a.schedule.sessions.iter().map(|x| (x.date.as_str(), x.replies["MT"].status)).collect();
        assert_eq!(days, [("2027-01-08", Attend::Yes), ("2027-01-15", Attend::Yes)]);
        assert_eq!(a.schedule.sessions[0].id, day);
        assert_settled(&s, &mut a);
    }
}

// ─── 見えている列だけの並べ替え ───

/// `rows` 行を、隠した ID の列（`cols` の外）を動かさずに、`cols` 列目だけ並べ替える
fn sort_visible(book: &mut Book, tab: &str, rows: std::ops::Range<usize>, cols: std::ops::Range<usize>, by: usize, down: bool) {
    let t = book.tab(tab);
    let empty = |v: &Value| v.is_null() || v == "" || v == &json!(false);
    let mut order: Vec<usize> = rows.clone().collect();
    let cell = |r: usize, c: usize| t.cells.get(r).and_then(|x| x.get(c)).cloned().unwrap_or_default();
    // 空のセルは、いつも下
    order.sort_by_key(|r| (empty(&cell(*r, by)), cell(*r, by).to_string()));
    if down {
        let n = order.iter().filter(|r| !empty(&cell(**r, by))).count();
        order[..n].reverse();
    }
    let taken: Vec<Vec<(Value, Paint)>> = order.iter().map(|r| cols.clone().map(|c| (cell(*r, c), t.paint(*r, c))).collect()).collect();
    for (r, line) in rows.zip(taken) {
        for (c, (v, p)) in cols.clone().zip(line) {
            t.put(r, c, v);
            t.set_paint(r, c, p);
        }
    }
}

/// 見えている列だけを選んで並べ替えても（隠した ID は動かない）、どの内容がどの行のものかを取り違えない
#[test]
fn sorting_only_the_visible_columns_changes_nothing() {
    for down in [true, false] {
        let (s, mut a, _) = start();
        for (i, name) in ["い", "う", "あ", "え", "う"].iter().enumerate() {
            let id = a.plan.add_event(name, 100.0 + 30.0 * i as f32, DamageType::Magic);
            a.plan.event_mut(&id).unwrap().raidwide = i % 2 == 0;
        }
        a.plan.add_placement("m2", "reprisal", 129.0);
        a.plan.phases.push(raid_room_core::Phase { id: "ph1".into(), name: "P2".into(), start: 100.0 });
        for (m, t) in [("m1", 30.0), ("m2", 10.0)] {
            a.plan.add_comment(raid_room_core::CommentTarget::Member { member: m.into(), time: t }, "app", &format!("{m}へ"));
        }
        a.schedule.add("2027-01-10", "21:00", "", "b");
        let day = a.schedule.sessions[0].id.clone();
        a.schedule.set_reply(&day, "MT", Some(Attend::No));
        a.sync(&s);
        let (plan, schedule) = (a.plan.to_json(), a.schedule.clone());
        s.edit(|b| {
            let r = attack_row(b, "え");
            b.tab("軽減表").dress(r, COL_NAME, bg(YELLOW));
            let (rows, cols) = (b.tab("軽減表").below(), b.tab("軽減表").cells[KEY_ROW].len());
            sort_visible(b, "軽減表", HEADER_ROWS..rows, 2..cols, COL_NAME, down);
            sort_visible(b, "コメント", 1..10, 1..6, 1, down);
            let end = b.tab("日程").cells[0].len();
            sort_visible(b, "日程", 1..10, 2..end, S_DATE, down);
        });
        let r = a.sync(&s);
        assert_eq!((r.sheet_edits.added, r.sheet_edits.changed, r.sheet_edits.removed), (0, 0, 0), "{:?}", r.sheet_edits);
        assert_eq!(a.plan.to_json(), plan);
        assert_eq!(a.schedule, schedule);
        // 色も、付けた攻撃に付いたまま
        let mut b = s.book();
        for name in ["え", "あ", "い"] {
            let r = attack_row(&mut b, name);
            let want = if name == "え" { json!({ "userEnteredFormat": bg(YELLOW) }) } else { json!({}) };
            assert_eq!(mine(&mut b, "軽減表", r, COL_NAME), want, "{name}");
        }
        assert_settled(&s, &mut a);
        // メンバーは、並べ替えた順になる
        s.edit(|b| sort_visible(b, "メンバー", 1..10, M_NAME..M_NAME + 2, M_NAME, down));
        a.sync(&s);
        let names: Vec<(&str, &str)> = a.plan.members.iter().map(|m| (m.id.as_str(), m.name.as_str())).collect();
        assert_eq!(names, if down { [("m2", "ST"), ("m1", "MT")] } else { [("m1", "MT"), ("m2", "ST")] });
        assert_settled(&s, &mut a);
    }
}

/// 並べ替えと一緒に、直した・消した・足したものも、それぞれの行のものとして取り込む
#[test]
fn edits_made_with_a_partial_sort_are_read() {
    let (s, mut a, _) = start();
    for (i, name) in ["い", "う", "あ", "え"].iter().enumerate() {
        a.plan.add_event(name, 100.0 + 30.0 * i as f32, DamageType::Magic);
    }
    a.sync(&s);
    let id = |p: &Plan, name: &str| p.events.iter().find(|e| e.name == name).map(|e| e.id.clone());
    let (renamed, later) = (id(&a.plan, "う").unwrap(), id(&a.plan, "え").unwrap());
    s.edit(|b| {
        rename_attack(b, "う", "ん");
        let r = attack_row(b, "え");
        b.tab("軽減表").put(r, COL_TIME, json!(300.0 / 1440.0));
        b.tab("軽減表").type_row(0, &[(COL_NAME, "か")]);
        let r = attack_row(b, "か");
        b.tab("軽減表").put(r, COL_TIME, json!(250.0 / 1440.0));
        let (rows, cols) = (b.tab("軽減表").below(), b.tab("軽減表").cells[KEY_ROW].len());
        sort_visible(b, "軽減表", HEADER_ROWS..rows, 2..cols, COL_NAME, false);
    });
    a.sync(&s);
    assert_eq!(
        attacks(&a.plan),
        [("全体攻撃", 20.0), ("強攻撃", 60.0), ("い", 100.0), ("ん", 130.0), ("あ", 160.0), ("か", 250.0), ("え", 300.0)]
    );
    assert_eq!((id(&a.plan, "ん"), id(&a.plan, "え")), (Some(renamed), Some(later)));
    assert_settled(&s, &mut a);
}

/// 練習日を片方で消しても、もう片方で直した・答えた日は、出欠ごと残って知らされる
#[test]
fn a_session_deleted_on_one_side_keeps_the_answers_of_the_other() {
    // (アプリで直すもの: 時刻か出欠, 消すのはシートか)
    for (edit_time, on_sheet) in [(true, true), (false, true), (true, false), (false, false)] {
        let (s, mut a, mut b) = start();
        let day = a.schedule.sessions[0].id.clone();
        a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
        a.sync(&s);
        b.sync(&s);
        if edit_time {
            b.schedule.get_mut(&day).unwrap().start = "22:00".into();
        } else {
            b.schedule.set_reply(&day, "ST", Some(Attend::Maybe));
        }
        if on_sheet {
            s.edit(|x| x.tab("日程").resize(false, true, 1, 2).unwrap());
        } else {
            a.schedule.remove(&day);
            a.sync(&s);
        }
        let r = b.sync(&s);
        let kept = b.schedule.get(&day).expect("残る").clone();
        assert_eq!(kept.replies["MT"].status, Attend::Yes);
        assert_eq!(kept.replies.contains_key("ST"), !edit_time);
        assert_eq!(kept.start, if edit_time { "22:00" } else { "21:00" });
        assert_eq!(r.notes.iter().filter(|n| n.contains("残しました")).count(), 1, "{:?}", r.notes);
        assert_settled(&s, &mut b);
    }
}

/// コピーを残した行の理由は、次の同期でも元の値が分かるまま
#[test]
fn reasons_on_kept_copies_stay() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        copy_row(b, "軽減表", r, r);
        copy_row(b, "日程", 1, 1);
    });
    for _ in 0..3 {
        a.sync(&s);
        let has = |tab: &str, text: &str| {
            let b = s.book().tab(tab).clone();
            b.paints.iter().flatten().any(|p| p.cell()["note"].as_str().is_some_and(|n| n.contains(text)))
        };
        assert!(has("軽減表", "0:20 でした") && has("日程", "2027-01-08 でした"));
        // 何も変えていないと書かないので、ほかのところを変える
        a.plan.add_event("足す攻撃", a.plan.events.len() as f32 * 100.0, DamageType::Magic);
        a.schedule.add(&format!("2027-02-0{}", a.schedule.sessions.len()), "21:00", "", "b");
    }
}

// ─── 評価で見つかった、書いたものが消える場面（2026-12-24） ───

/// 練習日・攻撃・枠の行をコピーして上に貼り、写しの日付などを直し、下の元の行でも別のところを直した。元のものは残る
#[test]
fn the_original_row_is_edited_together_with_its_copy() {
    let (s, mut a, _) = start();
    let day = a.schedule.sessions[0].id.clone();
    let attack = a.plan.events[0].id.clone();
    s.edit(|b| {
        copy_row(b, "日程", 1, 1);
        let t = b.tab("日程");
        t.put(1, S_DATE, json!(raid_room_core::schedule::serial_from_date("2027-01-15").unwrap()));
        let c = t.cells[0].iter().position(|v| v == "ST").unwrap();
        t.put(2, c, json!("○"));
        let r = attack_row(b, "全体攻撃");
        copy_row(b, "軽減表", r, r);
        b.tab("軽減表").put(r, COL_TIME, json!(200.0 / 1440.0));
        b.tab("軽減表").put(r + 1, COL_TAG, json!("全体"));
        copy_row(b, "メンバー", 1, 1);
        b.tab("メンバー").put(1, M_NAME, json!("助っ人"));
        b.tab("メンバー").put(2, M_NAME + 1, json!("暗黒騎士"));
    });
    let r = a.sync(&s);
    assert!(r.sheet_edits.warnings.is_empty(), "{:?}", r.sheet_edits.warnings);
    let days: Vec<_> = a.schedule.sessions.iter().map(|x| (x.date.as_str(), x.replies.contains_key("ST"))).collect();
    assert_eq!(days, [("2027-01-08", true), ("2027-01-15", false)]);
    assert_eq!(a.schedule.sessions[0].id, day);
    let e = a.plan.event(&attack).unwrap();
    assert_eq!((e.time, e.raidwide), (20.0, true));
    assert!(attacks(&a.plan).contains(&("全体攻撃", 200.0)));
    let m1 = a.plan.member("m1").unwrap();
    assert_eq!((m1.name.as_str(), m1.job.as_str()), ("MT", "DRK"));
    assert!(a.plan.placements.iter().any(|p| p.member_id == "m1" && p.time == 19.0), "元の枠のスキル");
    assert_settled(&s, &mut a);
}

/// 同じ時刻・同じ名前の攻撃を2行に打つと、2つ目は足さずに、残して知らせる
#[test]
fn the_same_attack_typed_twice_is_reported() {
    for t in [0.0, 120.0] {
        let (s, mut a, _) = start();
        s.edit(|b| {
            let r = b.tab("軽減表").below();
            for k in 0..2 {
                b.tab("軽減表").put(r + k, COL_NAME, json!("連続攻撃"));
                b.tab("軽減表").put(r + k, COL_TIME, json!(t / 1440.0));
            }
        });
        for _ in 0..2 {
            let r = a.sync(&s);
            assert_eq!(r.sheet_edits.kept.len(), 1, "{:?}", r.sheet_edits);
            assert_eq!(a.plan.events.iter().filter(|e| e.name == "連続攻撃" && e.time == t).count(), 1);
            let shown = s.book().tab("軽減表").cells.iter().filter(|r| r.iter().any(|v| v == "連続攻撃")).count();
            assert_eq!(shown, 2, "書いた行は残っている");
        }
    }
}

/// 時刻だけの行・戦闘前の行の時間を直すと、その行のスキルが動く。読めない時間は残して知らせる
#[test]
fn times_of_rows_without_an_attack_can_be_edited() {
    let (s, mut a, _) = start();
    // 全体攻撃にかからないスキルは、時刻だけの行になる
    a.plan.events.iter_mut().for_each(|e| e.raidwide = true);
    for t in [-3.0, 25.0, 57.0, 59.0] {
        a.plan.add_placement("m1", "rampart", t);
    }
    a.sync(&s);
    let times = |p: &Plan| {
        let mut v: Vec<f32> = p.placements.iter().filter(|p| p.skill_id == "rampart").map(|p| p.time).collect();
        v.sort_by(f32::total_cmp);
        v
    };
    let ids: Vec<String> = a.plan.placements.iter().map(|p| p.id.clone()).collect();
    s.edit(|b| {
        let (free, pre) = (row_of(b, "軽減表", crate::layout::FREE_LABEL), row_of(b, "軽減表", crate::layout::PREPULL_LABEL));
        b.tab("軽減表").put(free, COL_TIME, json!(250.0 / 1440.0));
        b.tab("軽減表").put(pre, COL_TIME, json!("-0:08"));
    });
    let r = a.sync(&s);
    assert_eq!((times(&a.plan).len(), r.sheet_edits.changed), (4, 2));
    assert!(times(&a.plan).contains(&250.0) && times(&a.plan).contains(&-8.0), "{:?}", times(&a.plan));
    assert!(ids.iter().all(|i| a.plan.placement(i).is_some()), "同じスキルが動く");
    assert_settled(&s, &mut a);
    let before = times(&a.plan);
    s.edit(|b| {
        let pre = row_of(b, "軽減表", crate::layout::PREPULL_LABEL);
        b.tab("軽減表").put(pre, COL_TIME, json!("開幕前"));
    });
    let r = a.sync(&s);
    assert_eq!((times(&a.plan), r.sheet_edits.kept.len(), r.sheet_edits.warnings.len()), (before, 1, 1));
    // スキルのない戦闘前の行は、時間だけを直しても残らないので知らせる
    let (s, mut a, _) = start();
    s.edit(|b| {
        let pre = row_of(b, "軽減表", crate::layout::PREPULL_LABEL);
        b.tab("軽減表").put(pre, COL_TIME, json!("-0:08"));
    });
    assert_eq!(a.sync(&s).sheet_edits.warnings.len(), 1);
}

/// 見出しのない列に書いた式と、途中に足した行の、人の列にだけ書いたものは消えない
#[test]
fn formulas_and_rows_only_in_peoples_columns_are_kept() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let t = b.tab("軽減表");
        // 表の途中の、見出しのない列に式だけ
        t.resize(true, false, COL_NAME + 1, COL_NAME + 2).unwrap();
        t.put(HEADER_ROWS + 1, COL_NAME + 1, json!("=1+1"));
        let end = t.cells[KEY_ROW].len();
        t.resize(true, false, end, end + 1).unwrap();
        t.put(0, end, json!("相談"));
        for (tab, r) in [("軽減表", HEADER_ROWS + 2), ("コメント", 1)] {
            let t = b.tab(tab);
            let c = t.cells.iter().map(Vec::len).max().unwrap() - usize::from(tab == "軽減表");
            if tab != "軽減表" {
                t.resize(true, false, c, c + 1).unwrap();
            }
            t.resize(true, true, r, r + 1).unwrap();
            t.put(r, c, json!("ここで集合"));
            t.dress(r, c, bg(YELLOW));
        }
        // 書きかけの行にも
        let t = b.tab("軽減表");
        t.resize(true, true, HEADER_ROWS + 1, HEADER_ROWS + 2).unwrap();
        t.put(HEADER_ROWS + 1, COL_NAME, json!("時間はあとで"));
        t.put(HEADER_ROWS + 1, end, json!("要確認"));
    });
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "アプリのメモ");
    for t in [90.0, 5.0, 300.0] {
        a.sync(&s);
        let mut b = s.book();
        let count = |b: &mut Book, tab: &str, text: &str| b.tab(tab).cells.iter().flatten().filter(|v| *v == text).count();
        for (tab, text) in [("軽減表", "=1+1"), ("軽減表", "ここで集合"), ("コメント", "ここで集合"), ("軽減表", "要確認")]
        {
            assert_eq!(count(&mut b, tab, text), 1, "{t} {tab} {text}");
        }
        let r = row_of(&mut b, "軽減表", "要確認");
        assert_eq!(b.tab("軽減表").cells[r][COL_NAME], "時間はあとで", "同じ行のまま");
        let r = row_of(&mut b, "軽減表", "ここで集合");
        let c = b.tab("軽減表").cells[r].iter().position(|v| v == "ここで集合").unwrap();
        assert_eq!(mine(&mut b, "軽減表", r, c), json!({ "userEnteredFormat": bg(YELLOW) }));
        a.plan.add_event("足す攻撃", t, DamageType::Magic);
    }
}

/// 書いたあとの確かめが読めなければ、読み直す。だめなら、確かめられなかったことを知らせる
#[test]
fn a_failed_check_after_writing_is_retried_and_reported() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    for (fails, reported) in [(0, false), (2, false), (99, true)] {
        let (s, mut a, _) = start();
        a.plan.add_event("足す攻撃", 90.0, DamageType::Magic);
        let left = Arc::new(AtomicUsize::new(0));
        let (n, before) = (left.clone(), s.batches().len());
        s.before_batch(move |_| n.store(fails + 1, Ordering::Relaxed)); // この書き込みの次から
        let n = left.clone();
        s.on_request(Some(Box::new(move |s| {
            if s.batches().len() == before || n.load(Ordering::Relaxed) <= 1 {
                return true;
            }
            n.fetch_sub(1, Ordering::Relaxed);
            false
        })));
        let r = a.sync(&s);
        s.on_request(None);
        assert_eq!(r.notes.iter().any(|n| n.contains("確かめられませんでした")), reported, "{fails} {:?}", r.notes);
        assert_settled(&s, &mut a);
    }
}

/// 時刻だけの行の時間を直しても、行がなくなっても、人の列に書いたもの・色・読めなかった値は残る
#[test]
fn what_people_wrote_on_a_row_without_an_attack_follows_it() {
    // 動かす先: 新しい時刻の行 / もうある時刻だけの行 / 攻撃の行にまとまる時刻。None はチェックを外す
    for to in [Some(200.0), Some(59.0), Some(19.5), None] {
        let (s, mut a, _) = start();
        a.plan.events.iter_mut().for_each(|e| e.raidwide = true);
        let id = a.plan.add_placement("m1", "rampart", 25.0);
        a.plan.add_placement("m2", "vengeance", 59.0);
        a.sync(&s);
        s.edit(|b| {
            let r = b.tab("軽減表").cells.iter().position(|r| r.first().is_some_and(|v| v == "t:25")).unwrap();
            let t = b.tab("軽減表");
            let end = t.cells[KEY_ROW].len();
            t.resize(true, false, end, end + 1).unwrap();
            t.put(r, end, json!("要確認"));
            t.dress(r, end, bg(YELLOW));
            let c = |k: &str| t.cells[KEY_ROW].iter().position(|v| v == k).unwrap();
            let (odd, on) = (c("m2|reprisal"), c("m1|rampart"));
            t.put(r, odd, json!("たぶん"));
            match to {
                Some(x) => t.put(r, COL_TIME, json!(x / 1440.0)),
                None => t.put(r, on, json!(false)),
            }
        });
        for _ in 0..3 {
            a.sync(&s);
            assert_eq!(a.plan.placement(&id).map(|p| p.time), to, "{to:?}");
            let mut b = s.book();
            for text in ["要確認", "たぶん"] {
                let n = b.tab("軽減表").cells.iter().flatten().filter(|v| *v == text).count();
                assert_eq!(n, 1, "{to:?} {text}");
            }
            let r = row_of(&mut b, "軽減表", "要確認");
            let c = b.tab("軽減表").cells[r].iter().position(|v| v == "要確認").unwrap();
            assert_eq!(mine(&mut b, "軽減表", r, c), json!({ "userEnteredFormat": bg(YELLOW) }));
            if to == Some(200.0) {
                assert_eq!(b.tab("軽減表").cells[r][0], "t:200", "動かした行のまま");
            }
            let new = a.plan.add_event("足す攻撃", 300.0 + a.plan.events.len() as f32, DamageType::Magic);
            a.plan.event_mut(&new).unwrap().raidwide = true;
        }
    }
}

/// アプリで攻撃を消しても、その行の人の列に書いたものは残る
#[test]
fn notes_beside_a_removed_attack_are_kept() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        let t = b.tab("軽減表");
        let end = t.cells[KEY_ROW].len();
        t.resize(true, false, end, end + 1).unwrap();
        t.put(r, end, json!("要確認"));
    });
    let id = a.plan.events.iter().find(|e| e.name == "強攻撃").unwrap().id.clone();
    a.plan.remove_event(&id);
    for _ in 0..2 {
        a.sync(&s);
        assert!(!a.plan.events.iter().any(|e| e.name == "強攻撃"));
        row_of(&mut s.book(), "軽減表", "要確認");
        a.plan.add_event("足す攻撃", 300.0, DamageType::Magic);
    }
}

/// 足さなかった2つ目の攻撃の行に、読めない値もあるとき、名前もその値も残る
#[test]
fn a_duplicate_attack_with_an_unreadable_value_keeps_both() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = b.tab("軽減表").below();
        let t = b.tab("軽減表");
        let c = t.cells[KEY_ROW].iter().position(|v| v == "m1|rampart").unwrap();
        for k in 0..2 {
            t.put(r + k, COL_NAME, json!("連続攻撃"));
            t.put(r + k, COL_TIME, json!(120.0 / 1440.0));
        }
        t.put(r + 1, c, json!("たぶん"));
    });
    for _ in 0..2 {
        a.sync(&s);
        let mut b = s.book();
        let r = row_of(&mut b, "軽減表", "たぶん");
        assert_eq!(b.tab("軽減表").cells[r][COL_NAME], "連続攻撃");
        assert_eq!(b.tab("軽減表").cells.iter().flatten().filter(|v| *v == "連続攻撃").count(), 2);
    }
}
