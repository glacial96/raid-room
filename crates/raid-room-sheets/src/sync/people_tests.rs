//! 人がシートでしたこと（色・メモ、行のコピー、一部の列だけの並べ替え、行の削除）が、同期で壊れず残ることを確かめる
//! （docs/specs/sheet-sync.md の 5.7・5.8）。同期の最中の割り込みは [`super::race_tests`]。

use raid_room_core::{Attend, DamageType};

use super::fake::{Book, FakeSheets};
use super::guide::DUTY_TABLE_HEAD;
use super::race_tests::{App, assert_settled, attack_row, rename_attack, start};
use super::*;
use crate::layout::{COL_PHASE, COL_TAG, COL_TIME};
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

pub(super) fn row_of(book: &mut Book, tab: &str, text: &str) -> usize {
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
        b.tab("担当").dress(r, 2, bg(YELLOW));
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
        // 人のもの、足りない攻撃、同じ種類の列が並ぶところ（9つ）ごとの濃い色と薄い色
        assert_eq!(rules.len(), 1 + 1 + 2 * 9, "アプリの条件付き書式は増えない");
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
pub(super) fn copy_row(book: &mut Book, tab: &str, from: usize, to: usize) {
    let t = book.tab(tab);
    let row = t.cells[from].clone();
    t.resize(true, true, to, to + 1).unwrap();
    row.into_iter().enumerate().for_each(|(c, v)| t.put(to, c, v));
}

pub(super) fn attacks(p: &Plan) -> Vec<(&str, f32)> {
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
pub(super) fn sort_visible(book: &mut Book, tab: &str, rows: std::ops::Range<usize>, cols: std::ops::Range<usize>, by: usize, down: bool) {
    let t = book.tab(tab);
    let empty = |v: &Value| v.is_null() || v == "" || v == &json!(false);
    let mut order: Vec<usize> = rows.clone().collect();
    let cell = |r: usize, c: usize| t.cells.get(r).and_then(|x| x.get(c)).cloned().unwrap_or_default();
    // 空のセルは、いつも下。同じ値の行は、逆順でも元の順のまま
    let key = |r: &usize| (empty(&cell(*r, by)), cell(*r, by).to_string());
    order.sort_by(|a, b| {
        let (a, b) = (key(a), key(b));
        a.0.cmp(&b.0).then(if down { b.1.cmp(&a.1) } else { a.1.cmp(&b.1) })
    });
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
            sort_visible(b, "軽減表", HEADER_ROWS..rows, COL_PHASE..cols, COL_NAME, down);
            sort_visible(b, "コメント", 1..10, 1..7, 1, down);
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
        sort_visible(b, "軽減表", HEADER_ROWS..rows, COL_PHASE..cols, COL_NAME, false);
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
        assert!(has("軽減表", "元の時間 0:20") && has("日程", "元の日付 2027-01-08"));
        // 何も変えていないと書かないので、ほかのところを変える
        a.plan.add_event("足す攻撃", a.plan.events.len() as f32 * 100.0, DamageType::Magic);
        a.schedule.add(&format!("2027-02-0{}", a.schedule.sessions.len()), "21:00", "", "b");
    }
}

// ─── タブの並びと「担当」 ───

/// 見えているタブの名前（左から）
fn visible_tabs(book: &Book) -> Vec<&str> {
    book.tabs.iter().filter(|t| !t.hidden).map(|t| t.title.as_str()).collect()
}

/// メンバーがよく見るタブが左に並ぶ。人が並べ替えたら、そのあとの同期で戻さない
#[test]
fn tabs_are_arranged_once_and_then_left_to_people() {
    let (s, mut a, _) = start();
    assert_eq!(visible_tabs(&s.book()), ["軽減表", "担当", "日程", "コメント", "メンバー"]);
    s.edit(|b| {
        let from = b.tabs.iter().position(|t| t.title == "日程").unwrap();
        let tab = b.tabs.remove(from);
        b.tabs.insert(0, tab);
    });
    a.plan.add_event("足す攻撃", 90.0, DamageType::Magic);
    a.sync(&s);
    assert_eq!(visible_tabs(&s.book()), ["日程", "軽減表", "担当", "コメント", "メンバー"]);
}

/// 前の版が作った「担当」（案内の行と名前の列がない）からも、人が付けた色を引き継ぐ。タブの並びも新しくする
#[test]
fn tabs_from_the_previous_version_are_brought_up_to_date() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        b.tab("担当").resize(false, true, 0, 1).unwrap();
        b.tab("担当").resize(false, false, 0, 1).unwrap();
        let r = row_of(b, "担当", "リプライザル");
        b.tab("担当").dress(r, 1, bg(YELLOW));
        for t in &mut b.tabs {
            for m in &mut t.metadata {
                m.2 = m.2.replace(&format!("|{VIEW_VERSION}|"), "|1|");
                if t.title == "担当" {
                    // 前の版は、書いたときの要約を残していない
                    m.2 = format!("{}|", m.2.rsplit_once('|').unwrap().0);
                }
            }
        }
        b.tabs.sort_by_key(|t| ["軽減表", "コメント", "担当", "メンバー", "日程"].iter().position(|x| *x == t.title));
    });
    let r = a.sync(&s);
    assert_eq!((r.sheet_edits.added, r.sheet_edits.changed, r.sheet_edits.removed), (0, 0, 0));
    assert!(r.sheet_edits.warnings.is_empty(), "形が変わっただけなら、人が書いたと知らせない: {:?}", r.sheet_edits.warnings);
    let mut b = s.book();
    assert_eq!(visible_tabs(&b), ["軽減表", "担当", "日程", "コメント", "メンバー"]);
    let r = row_of(&mut b, "担当", "リプライザル");
    assert_eq!(r, 3, "案内・メンバー・列の名前の下");
    assert_eq!(mine(&mut b, "担当", r, 2), json!({ "userEnteredFormat": bg(YELLOW) }));
    assert_settled(&s, &mut a);
}

/// 1つのタブを消して作り直しても、ほかのタブの並びは人が決めたまま
#[test]
fn a_rebuilt_tab_does_not_move_the_others() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let from = b.tabs.iter().position(|t| t.title == "日程").unwrap();
        let tab = b.tabs.remove(from);
        b.tabs.insert(0, tab);
        b.tabs.retain(|t| t.title != "担当");
    });
    a.sync(&s);
    assert_eq!(visible_tabs(&s.book()), ["日程", "軽減表", "担当", "コメント", "メンバー"]);
}

/// 「担当」の名前の列に付けた色とメモも残る。見出しの文字を書き換えても、ほかの色は消えない
#[test]
fn paint_on_the_duty_tab_survives_edited_headers_and_reordered_members() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = row_of(b, "担当", "リプライザル");
        let t = b.tab("担当");
        t.dress(r, 2, bg(YELLOW));
        t.dress(DUTY_HEAD_ROWS, 0, json!({ "note": "わたし", "backgroundColor": rgb(YELLOW) }));
        t.dress(0, DUTY_INDEX_COLS, json!({ "note": "読んだ" }));
        t.put(DUTY_HEAD_ROWS - 1, DUTY_INDEX_COLS, json!("時間"));
    });
    a.plan.members.swap(0, 1);
    a.sync(&s);
    let mut b = s.book();
    let r = row_of(&mut b, "担当", "リプライザル");
    let c = b.tab("担当").cells[r].iter().position(|v| v == "リプライザル").unwrap();
    assert_eq!(mine(&mut b, "担当", r, c), json!({ "userEnteredFormat": bg(YELLOW) }));
    let me = mine(&mut b, "担当", DUTY_HEAD_ROWS + 1, 0);
    assert_eq!(me["note"], "わたし", "並べ替えた先の行");
    assert!(me["userEnteredFormat"]["backgroundColor"].is_object());
    assert_eq!(mine(&mut b, "担当", 0, DUTY_INDEX_COLS)["note"], "読んだ");
}

// ─── コメントへの返信 ───

/// 「返信」の欄に書いたものは、その行のコメントへの返信になり、欄は空に戻る
#[test]
fn answers_become_replies_under_their_comment() {
    use crate::layout::{C_BODY, C_REPLY};
    let (s, mut a, _) = start();
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "散開は北");
    let gone = a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "消す");
    a.sync(&s);
    let answer = |b: &mut Book, to: &str, text: &str| {
        let r = row_of(b, "コメント", to);
        b.tab("コメント").put(r, C_REPLY, json!(text));
    };
    let threads = |p: &Plan| -> Vec<(String, bool)> {
        p.comment_threads(&raid_room_core::CommentTarget::Plan).iter().map(|(c, r)| (c.body.clone(), *r)).collect()
    };
    s.edit(|b| {
        answer(b, "散開は北", "了解");
        answer(b, "消す", "どうして？");
        // どのコメントの行でもないところに書いた
        b.tab("コメント").type_row(1, &[(C_REPLY, "だれへの返信？")]);
    });
    a.plan.remove_comment(&gone);
    let r = a.sync(&s);
    assert_eq!(r.sheet_edits.added, 2, "{r:?}");
    let want = |items: &[(&str, bool)]| items.iter().map(|(t, r)| (t.to_string(), *r)).collect::<Vec<_>>();
    // アプリで消したコメントへの返信も、消えない
    assert!(threads(&a.plan).starts_with(&want(&[("散開は北", false), ("了解", true)])), "{:?}", threads(&a.plan));
    assert!(a.plan.comments.iter().any(|c| c.body == "どうして？"), "{:?}", threads(&a.plan));
    let mut b = s.book();
    let filled = |b: &mut Book| -> Vec<String> {
        b.tab("コメント")
            .cells
            .iter()
            .skip(1)
            .filter_map(|r| r.get(C_REPLY)?.as_str().map(str::to_string))
            .filter(|t| !t.is_empty())
            .collect()
    };
    assert_eq!(filled(&mut b), ["だれへの返信？"], "取り込んだ欄は空、分からないものは残す");
    // 返信への返信は、元のコメントに並ぶ
    s.edit(|b| answer(b, "了解", "ありがとう"));
    a.sync(&s);
    assert!(threads(&a.plan).starts_with(&want(&[("散開は北", false), ("了解", true), ("ありがとう", true)])));
    // 内容を消した行に書いた返信は、表の下に残す
    s.edit(|b| {
        let r = row_of(b, "コメント", "どうして？");
        b.tab("コメント").put(r, C_BODY, json!(""));
        b.tab("コメント").put(r, C_REPLY, json!("やっぱりいい"));
    });
    let r = a.sync(&s);
    assert!(r.sheet_edits.warnings.iter().any(|w| w.to_string().contains("やっぱりいい")), "{r:?}");
    assert!(filled(&mut s.book()).contains(&"やっぱりいい".to_string()));
    assert_settled(&s, &mut a);
}

/// 返信の付いたコメントを、アプリで消しても、シートで内容や行を消しても、返信はその下に残る。返信もなくなれば、元のコメントも消える
#[test]
fn replies_stay_under_a_removed_comment() {
    use crate::layout::C_BODY;
    type Remove = fn(&FakeSheets, &mut App, &str);
    let how: [(&str, Remove); 3] = [
        ("アプリ", |_, a, id| a.plan.remove_comment(id)),
        ("内容", |s, _, _| {
            s.edit(|b| {
                let r = row_of(b, "コメント", "散開は北");
                b.tab("コメント").put(r, C_BODY, json!(""));
            })
        }),
        ("行", |s, _, _| {
            s.edit(|b| {
                let r = row_of(b, "コメント", "散開は北");
                b.tab("コメント").resize(false, true, r, r + 1).unwrap();
            })
        }),
    ];
    for (name, remove) in how {
        let (s, mut a, mut b) = start();
        let id = a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "散開は北");
        let reply = a.plan.add_reply(&id, "ST", "了解").unwrap();
        a.sync(&s);
        b.sync(&s);
        remove(&s, &mut a, &id);
        a.sync(&s);
        b.sync(&s);
        for p in [&a.plan, &b.plan] {
            let got: Vec<_> = p.comments.iter().map(|c| (c.is_removed(), c.reply_to.clone())).collect();
            assert_eq!(got, [(true, None), (false, Some(id.clone()))], "{name}");
        }
        assert_settled(&s, &mut a);
        // 消されたコメントの行を消しても、返信があるあいだは戻り、理由を知らせる
        s.edit(|b| {
            let r = row_of(b, "コメント", "（消されたコメント）");
            b.tab("コメント").resize(false, true, r, r + 1).unwrap();
        });
        let edits = a.sync(&s).sheet_edits;
        assert!(edits.removed == 0 && edits.warnings.iter().any(|w| w.to_string().contains("返信があるあいだ")), "{edits:?}");
        assert_eq!(a.plan.comments.len(), 2);
        a.plan.remove_comment(&reply);
        a.sync(&s);
        b.sync(&s);
        assert!(a.plan.comments.is_empty() && b.plan.comments.is_empty(), "{name}");
    }
}

/// 「返信」の欄がない前の版の表も読め、次の同期で欄ができる
#[test]
fn comments_from_the_previous_version_get_the_answer_column() {
    use crate::layout::{C_BODY, C_REPLY};
    let (s, mut a, _) = start();
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "散開は北");
    a.sync(&s);
    s.edit(|b| {
        b.tab("コメント").resize(false, false, C_REPLY, C_REPLY + 1).unwrap();
        b.tab("コメント").put(1, C_BODY, json!("散開は南"));
    });
    assert_eq!(a.sync(&s).sheet_edits.changed, 1);
    assert_eq!(a.plan.comments[0].body, "散開は南");
    let head: Vec<Value> = COMMENT_HEADERS.iter().chain(&COMMENT_SNAP_HEADERS).map(|h| json!(h)).collect();
    assert_eq!(s.book().tab("コメント").cells[0], head);
    assert_settled(&s, &mut a);
}

/// メンバーの名前とジョブを直しても、「担当」のその人の列に付けた色と、書かれたもののメモは、その人に付いていく
#[test]
fn paint_on_the_duty_tab_follows_a_renamed_member() {
    let (s, mut a, _) = start();
    let mut at = (0, 0);
    s.edit(|b| {
        let r = row_of(b, "担当", "リプライザル");
        let t = b.tab("担当");
        at = (r, t.cells[r].iter().position(|v| v == "リプライザル").unwrap());
        t.dress(at.0, at.1, bg(YELLOW));
        t.dress(DUTY_HEAD_ROWS, 0, json!({ "note": "わたし" }));
        t.put(at.0, at.1 + 1, json!("ここは交代"));
        t.put(at.0 + 1, at.1, json!("忘れやすい"));
        b.tab("メンバー").put(1, M_NAME, json!("MT さん"));
    });
    let r = a.sync(&s);
    assert_eq!(r.sheet_edits.warnings.len(), 2, "{:?}", r.sheet_edits.warnings);
    for _ in 0..2 {
        let mut b = s.book();
        assert_eq!(mine(&mut b, "担当", at.0, at.1), json!({ "userEnteredFormat": bg(YELLOW) }));
        assert_eq!(mine(&mut b, "担当", DUTY_HEAD_ROWS, 0)["note"], "わたし");
        assert!(mine(&mut b, "担当", at.0, at.1 + 1)["note"].as_str().unwrap().starts_with("ここは交代"));
        let head = mine(&mut b, "担当", DUTY_HEAD_ROWS - DUTY_TABLE_HEAD, DUTY_INDEX_COLS);
        assert!(head["note"].as_str().unwrap().starts_with("忘れやすい"), "どの行でもなければ、その人の見出し: {head}");
        a.sync(&s);
    }
}

/// 新しい行に、内容と返信を一緒に書いても、どちらも残る。読めない行なら、返信も書かれたまま残す
#[test]
fn an_answer_on_a_new_line_is_not_lost() {
    use crate::layout::{C_BODY, C_REPLY, C_TIME};
    let (s, mut a, _) = start();
    s.edit(|b| {
        b.tab("コメント").type_row(1, &[(C_BODY, "散開は北"), (C_REPLY, "了解")]);
        b.tab("コメント").type_row(2, &[(C_TIME, "あとで"), (C_BODY, "集合"), (C_REPLY, "はい")]);
    });
    a.sync(&s);
    let bodies: Vec<_> = a.plan.comments.iter().map(|c| (c.body.as_str(), c.reply_to.is_some())).collect();
    assert_eq!(bodies, [("散開は北", false), ("了解", true)]);
    assert!(s.book().tab("コメント").cells.iter().any(|r| r.iter().any(|v| v == "集合") && r.iter().any(|v| v == "はい")));
    assert_settled(&s, &mut a);
}

/// 行ごとコピーして直した行に書いた返信は、その新しいコメントへの返信。元のコメントには付かず、2つにもならない
#[test]
fn an_answer_on_an_edited_copy_belongs_to_the_copy() {
    use crate::layout::{C_BODY, C_REPLY, C_TIME};
    let (s, mut a, _) = start();
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "散開は北");
    a.sync(&s);
    s.edit(|b| {
        copy_row(b, "コメント", 1, 2);
        b.tab("コメント").put(2, C_BODY, json!("集合は南"));
        b.tab("コメント").put(2, C_REPLY, json!("了解"));
        b.tab("コメント").put(2, C_TIME, json!("あとで"));
    });
    a.sync(&s);
    assert_eq!(a.plan.comments.len(), 1, "読めない時刻の行は、返信ごと残す: {:?}", a.plan.comments);
    s.edit(|b| {
        let r = row_of(b, "コメント", "集合は南");
        b.tab("コメント").put(r, C_TIME, json!(""));
    });
    a.sync(&s);
    let id = |body: &str| a.plan.comments.iter().find(|c| c.body == body).unwrap().id.clone();
    let answers: Vec<_> = a.plan.comments.iter().filter(|c| c.body == "了解").map(|c| c.reply_to.clone()).collect();
    assert_eq!(answers, [Some(id("集合は南"))]);
    assert_settled(&s, &mut a);
}

/// 時刻のないコメントの「時刻」に読めない文字を書いても、消さずに残して知らせる
#[test]
fn an_unreadable_time_on_a_plan_comment_is_kept() {
    use crate::layout::C_TIME;
    let (s, mut a, _) = start();
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "散開は北");
    a.sync(&s);
    s.edit(|b| b.tab("コメント").put(1, C_TIME, json!("あとで")));
    let r = a.sync(&s);
    assert_eq!(r.sheet_edits.warnings.len(), 1, "{:?}", r.sheet_edits.warnings);
    assert_eq!(s.book().tab("コメント").cells[1][C_TIME], "あとで");
}

/// 「返信」の見出しを書き換えると、その列に書いたものは取り込めない。黙って見過ごさずに知らせ、書いたものは残す
#[test]
fn answers_under_a_renamed_header_are_reported() {
    use crate::layout::C_REPLY;
    let (s, mut a, _) = start();
    a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "散開は北");
    a.sync(&s);
    s.edit(|b| {
        b.tab("コメント").put(0, C_REPLY, json!("返事"));
        b.tab("コメント").put(1, C_REPLY, json!("了解"));
    });
    let r = a.sync(&s);
    assert!(r.sheet_edits.warnings.iter().any(|w| w.to_string().contains("返事")), "{:?}", r.sheet_edits.warnings);
    assert!(s.book().tab("コメント").cells[1].iter().any(|v| v == "了解"));
    assert_eq!(s.book().tab("コメント").cells[0][C_REPLY], COMMENT_HEADERS[C_REPLY]);
    assert!(a.sync(&s).sheet_edits.warnings.is_empty());
}
