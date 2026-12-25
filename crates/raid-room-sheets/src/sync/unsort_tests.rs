//! 軽減表で、攻撃の列だけを（スキルの列を含めずに）並べ替えたときに、割り当てが動いたり消えたりしないことを確かめる
//! （docs/specs/sheet-sync.md の 5.7）。

use raid_room_core::DamageType;

use super::fake::{Book, FakeSheets};
use super::people_tests::{YELLOW, attacks, bg, mine, row_of, sort_visible};
use super::race_tests::{App, assert_settled, attack_row, start};
use super::*;
use crate::layout::{COL_MITIGATION, COL_PHASE, COL_TAG, COL_TIME, COL_TYPE};

/// 攻撃とスキルの多い表。時刻だけの行・戦闘前の行・フェーズもある
fn busy() -> (FakeSheets, App) {
    let (s, mut a, _) = start();
    for (i, name) in ["い", "う", "あ", "え", "う", "お"].iter().enumerate() {
        let id = a.plan.add_event(name, 100.0 + 30.0 * i as f32, if i % 2 == 0 { DamageType::Magic } else { DamageType::Physical });
        a.plan.event_mut(&id).unwrap().raidwide = i % 3 != 0;
    }
    for (m, skill, t) in [
        ("m1", "rampart", 99.0),
        ("m2", "reprisal", 129.0),
        ("m1", "reprisal", 159.0),
        ("m2", "war_damnation", 189.0),
        ("m1", "rampart", 219.0),
        ("m2", "reprisal", 249.0),
        ("m2", "reprisal", 125.0), // 1つのセルに2つは入らないので、時刻だけの行になる
        ("m1", "rampart", -3.0),
    ] {
        a.plan.add_placement(m, skill, t);
    }
    a.plan.phases.push(raid_room_core::Phase { id: "ph1".into(), name: "P2".into(), start: 160.0 });
    a.sync(&s);
    row_of(&mut s.book(), "軽減表", crate::layout::FREE_LABEL);
    (s, a)
}

/// 攻撃の列（`cols`）だけを並べ替える
fn sort_attacks(b: &mut Book, cols: std::ops::Range<usize>, by: usize, down: bool) {
    let rows = HEADER_ROWS..b.tab("軽減表").below();
    sort_visible(b, "軽減表", rows, cols, by, down);
}

fn skill_col(b: &mut Book, key: &str) -> usize {
    b.tab("軽減表").cells[KEY_ROW].iter().position(|v| v == key).unwrap()
}

fn counts(r: &SyncReport) -> (usize, usize, usize) {
    (r.sheet_edits.added, r.sheet_edits.changed, r.sheet_edits.removed)
}

fn told(r: &SyncReport) -> usize {
    notice_texts(&r.sheet_edits.warnings).iter().filter(|n| n.contains("一部の列だけの並べ替えを、元に戻しました")).count()
}

/// どの範囲を選んで、どちら向きに並べ替えても、攻撃もスキルも変わらず、元の並びに戻り、知らせる
#[test]
fn sorting_only_the_attack_columns_moves_no_skill() {
    let ranges = [COL_PHASE..COL_MITIGATION + 1, COL_TIME..COL_MITIGATION + 1, COL_TIME..COL_TAG + 1, COL_TIME..COL_NAME + 1];
    for cols in ranges {
        for (by, down) in [(COL_NAME, true), (COL_NAME, false), (COL_TIME, true)] {
            let (s, mut a) = busy();
            let plan = a.plan.to_json();
            let before = s.book().tab("軽減表").cells.clone();
            s.edit(|b| {
                let r = attack_row(b, "え");
                b.tab("軽減表").dress(r, COL_NAME, bg(YELLOW));
                sort_attacks(b, cols.clone(), by, down);
            });
            let r = a.sync(&s);
            assert_eq!((counts(&r), told(&r)), ((0, 0, 0), 1), "{cols:?} {by} {down} {:?} {:?}", r.sheet_edits, r.notes);
            assert_eq!(r.sheet_edits.warnings.len(), 1, "{:?}", r.sheet_edits.warnings);
            assert_eq!(a.plan.to_json(), plan, "{cols:?} {by} {down}");
            let mut b = s.book();
            let blank = |v: &Value| v.is_null() || v == "" || *v == json!(false);
            for (r, row) in before.iter().enumerate() {
                for (c, v) in row.iter().enumerate() {
                    let now = b.tab("軽減表").cells[r].get(c).cloned().unwrap_or_default();
                    assert!(now == *v || (blank(&now) && blank(v)), "{cols:?} {r} {c}: {now} {v}");
                }
            }
            // 色は、付けた攻撃に付いたまま
            for name in ["え", "あ", "い"] {
                let r = attack_row(&mut b, name);
                let want = if name == "え" { json!({ "userEnteredFormat": bg(YELLOW) }) } else { json!({}) };
                assert_eq!(mine(&mut b, "軽減表", r, COL_NAME), want, "{name}");
            }
            assert_settled(&s, &mut a);
        }
    }
}

/// スキルの列の途中までを含めて並べ替えても、どの列も元の攻撃のまま
#[test]
fn sorting_some_of_the_skill_columns_moves_no_skill() {
    for key in ["m1|rampart", "m1|reprisal", "m2|war_damnation"] {
        let (s, mut a) = busy();
        let plan = a.plan.to_json();
        s.edit(|b| {
            let end = skill_col(b, key) + 1;
            sort_attacks(b, COL_PHASE..end, COL_NAME, false);
        });
        let r = a.sync(&s);
        assert_eq!((counts(&r), told(&r)), ((0, 0, 0), 1), "{key} {:?}", r.sheet_edits);
        assert_eq!(a.plan.to_json(), plan, "{key}");
        assert_settled(&s, &mut a);
    }
}

/// 並べ替えと一緒に攻撃を直した・消した・足したものは、それぞれの攻撃のものとして取り込む
#[test]
fn attack_edits_made_with_the_sort_are_read() {
    let (s, mut a) = busy();
    let ids: Vec<(String, String)> = a.plan.events.iter().map(|e| (e.name.clone(), e.id.clone())).collect();
    let id = |name: &str| ids.iter().find(|x| x.0 == name).unwrap().1.clone();
    let skills = a.plan.placements.len();
    s.edit(|b| {
        let mut put = |name: &str, c: usize, v: Value| {
            let r = attack_row(b, name);
            b.tab("軽減表").put(r, c, v);
        };
        put("い", COL_NAME, json!("ん"));
        put("え", COL_TIME, json!(195.0 / 1440.0));
        put("あ", COL_TYPE, json!("特殊"));
        put("お", COL_NAME, json!(""));
        let r = b.tab("軽減表").below();
        let c = skill_col(b, "m1|rampart");
        b.tab("軽減表").put(r, COL_TIME, json!(300.0 / 1440.0));
        b.tab("軽減表").put(r, COL_NAME, json!("か"));
        b.tab("軽減表").put(r, c, json!(true));
        sort_attacks(b, COL_PHASE..COL_MITIGATION + 1, COL_TIME, true);
    });
    let r = a.sync(&s);
    assert_eq!(told(&r), 1, "{:?} {:?}", r.sheet_edits, r.notes);
    assert_eq!(
        attacks(&a.plan),
        [("全体攻撃", 20.0), ("強攻撃", 60.0), ("ん", 100.0), ("う", 130.0), ("あ", 160.0), ("え", 195.0), ("う", 220.0), ("か", 300.0)]
    );
    for (name, was) in [("ん", "い"), ("え", "え"), ("あ", "あ")] {
        assert_eq!(a.plan.events.iter().find(|e| e.name == name).unwrap().id, id(was));
    }
    assert_eq!(a.plan.event(&id("あ")).unwrap().damage_type, DamageType::Unique);
    let has = |m: &str, skill: &str, t: f32| a.plan.placements.iter().any(|p| p.member_id == m && p.skill_id == skill && p.time == t);
    assert!(has("m2", "war_damnation", 194.0), "攻撃と一緒に動く");
    assert!(has("m1", "rampart", 299.0) && has("m1", "rampart", 99.0) && has("m2", "reprisal", 249.0));
    assert_eq!(a.plan.placements.len(), skills + 1);
    assert_settled(&s, &mut a);
}

/// 並べ替えた表で直したチェックは、どの攻撃のことか分からないので、取り込まずに場所を知らせる。読めない値は残る
#[test]
fn checks_changed_with_the_sort_are_reported() {
    let (s, mut a) = busy();
    let plan = a.plan.to_json();
    s.edit(|b| {
        sort_attacks(b, COL_PHASE..COL_MITIGATION + 1, COL_TIME, true);
        let (r, c) = (attack_row(b, "お"), skill_col(b, "m1|rampart"));
        b.tab("軽減表").put(r, c, json!(true));
        let (r, c) = (attack_row(b, "強攻撃"), skill_col(b, "m1|rampart"));
        b.tab("軽減表").put(r, c, json!(true));
        let (r, c) = (attack_row(b, "い"), skill_col(b, "m1|reprisal"));
        b.tab("軽減表").put(r, c, json!("たぶん"));
    });
    let r = a.sync(&s);
    let texts = notice_texts(&r.sheet_edits.warnings);
    assert!(texts[0].ends_with("入れ直してください）:\n1:00 強攻撃: MT ランパート\n4:10 お: MT ランパート"), "{texts:?}");
    assert_eq!(a.plan.to_json(), plan);
    row_of(&mut s.book(), "軽減表", "たぶん");
}

/// 人が足した列は、並べ替えに入っていれば攻撃と一緒に戻り、入っていなければそのまま
#[test]
fn columns_people_added_follow_the_attacks() {
    let (s, mut a) = busy();
    s.edit(|b| {
        let t = b.tab("軽減表");
        t.resize(true, false, COL_NAME + 1, COL_NAME + 2).unwrap();
        t.put(0, COL_NAME + 1, json!("読み"));
        let end = t.cells[KEY_ROW].len();
        t.resize(true, false, end, end + 1).unwrap();
        t.put(0, end, json!("相談"));
        for name in ["え", "あ", "い"] {
            let r = attack_row(b, name);
            b.tab("軽減表").put(r, COL_NAME + 1, json!(format!("{name}の読み")));
            b.tab("軽減表").put(r, end, json!(format!("{name}の相談")));
        }
        sort_attacks(b, COL_PHASE..COL_MITIGATION + 2, COL_NAME, false);
    });
    let r = a.sync(&s);
    assert_eq!((counts(&r), told(&r)), ((0, 0, 0), 1), "{:?}", r.sheet_edits);
    let mut b = s.book();
    for name in ["え", "あ", "い"] {
        for what in ["読み", "相談"] {
            assert_eq!(row_of(&mut b, "軽減表", &format!("{name}の{what}")), attack_row(&mut b, name), "{name} {what}");
        }
    }
    assert_eq!(b.tab("軽減表").cells.iter().flatten().filter(|v| v.as_str().is_some_and(|v| v.contains("の読み"))).count(), 3);
    assert_settled(&s, &mut a);
}

/// 足した行がいくつもあってチェックも入っていると、どれがどの攻撃のものか決められない。表をそのまま残し、新しい表を作る
#[test]
fn a_sort_that_cannot_be_undone_leaves_the_table() {
    let (s, mut a) = busy();
    let plan = a.plan.to_json();
    s.edit(|b| {
        for (name, t, key) in [("か", 5.0, "m1|rampart"), ("き", 110.0, "m2|reprisal")] {
            let (r, c) = (b.tab("軽減表").below(), skill_col(b, key));
            b.tab("軽減表").put(r, COL_TIME, json!(t / 1440.0));
            b.tab("軽減表").put(r, COL_NAME, json!(name));
            b.tab("軽減表").put(r, c, json!(true));
        }
        sort_attacks(b, COL_PHASE..COL_MITIGATION + 1, COL_TIME, true);
    });
    let r = a.sync(&s);
    assert_eq!(a.plan.to_json(), plan);
    assert!(r.notes.iter().any(|n| n.contains("分かりません")), "{:?}", r.notes);
    assert!(s.book().tabs.iter().any(|t| t.title.contains("読めなかった分") && t.cells.iter().flatten().any(|v| v == "か")));
}

/// 名前の列だけ・時間の列だけを並べ替えたのも、元に戻す
#[test]
fn sorting_one_column_moves_no_skill() {
    for (col, down) in [(COL_NAME, true), (COL_NAME, false), (COL_TIME, true)] {
        let (s, mut a) = busy();
        let plan = a.plan.to_json();
        s.edit(|b| sort_attacks(b, col..col + 1, col, down));
        let r = a.sync(&s);
        assert_eq!((counts(&r), told(&r)), ((0, 0, 0), 1), "{col} {down} {:?}", r.sheet_edits);
        assert_eq!(a.plan.to_json(), plan, "{col} {down}");
        assert_settled(&s, &mut a);
    }
}

/// 2つの攻撃の名前だけ・時間だけを入れ替えたのは、直したもの（並べ替えではない）
#[test]
fn swapping_two_names_is_an_edit() {
    for c in [COL_NAME, COL_TIME] {
        let (s, mut a) = busy();
        s.edit(|b| {
            let (x, y) = (attack_row(b, "い"), attack_row(b, "あ"));
            let t = b.tab("軽減表");
            let (vx, vy) = (t.cells[x][c].clone(), t.cells[y][c].clone());
            t.put(x, c, vy);
            t.put(y, c, vx);
        });
        let r = a.sync(&s);
        assert_eq!((counts(&r), told(&r)), ((0, 2, 0), 0), "{:?}", r.sheet_edits);
        let i = a.plan.events.iter().find(|e| e.name == "い").unwrap().time;
        assert_eq!(i, 160.0);
    }
}

/// 読み取れなかった行が残っている表を並べ替えても、その行の中身が攻撃やフェーズに混ざらない
#[test]
fn a_kept_row_is_not_mixed_into_the_attacks() {
    for from in [COL_PHASE, COL_TIME] {
        for (by, down) in [(COL_NAME, true), (COL_NAME, false), (COL_TIME, true), (COL_TIME, false)] {
            let (s, mut a) = busy();
            s.edit(|b| {
                let r = b.tab("軽減表").below();
                b.tab("軽減表").put(r, COL_TIME, json!("2分ごろ"));
                b.tab("軽減表").put(r, COL_NAME, json!("うえ仮"));
            });
            a.sync(&s);
            let plan = a.plan.to_json();
            s.edit(|b| sort_attacks(b, from..COL_MITIGATION + 1, by, down));
            let r = a.sync(&s);
            assert_eq!(counts(&r), (0, 0, 0), "{from} {by} {down} {:?}", r.sheet_edits);
            assert_eq!(a.plan.to_json(), plan, "{from} {by} {down}");
            let mut b = s.book();
            let r = row_of(&mut b, "軽減表", "うえ仮");
            assert_eq!(b.tab("軽減表").cells[r][COL_TIME], "2分ごろ");
            assert_eq!(b.tab("軽減表").cells.iter().flatten().filter(|v| *v == "うえ仮").count(), 1);
            assert_settled(&s, &mut a);
        }
    }
}

/// 取り込まなかったものは中身も知らせる。時間も名前も消した攻撃は消え、人の列に書いたものは残る
#[test]
fn nothing_written_with_the_sort_is_lost_silently() {
    let (s, mut a) = busy();
    s.edit(|b| {
        let r = attack_row(b, "え");
        let t = b.tab("軽減表");
        t.resize(true, false, COL_NAME + 1, COL_NAME + 2).unwrap();
        t.put(0, COL_NAME + 1, json!("読み"));
        t.put(r, COL_NAME + 1, json!("えの読み"));
        t.put(r, COL_NAME, json!(""));
        t.put(r, COL_TIME, json!(""));
        sort_attacks(b, COL_TIME..COL_MITIGATION + 2, COL_NAME, false);
        let r = attack_row(b, "い");
        b.tab("軽減表").put(r, COL_PHASE, json!("雑魚フェーズ"));
    });
    let r = a.sync(&s);
    assert_eq!((counts(&r), told(&r)), ((0, 0, 1), 1), "{:?}", r.sheet_edits);
    assert!(!a.plan.events.iter().any(|e| e.name == "え"));
    assert!(a.plan.placements.iter().any(|p| p.time == 189.0), "スキルは残る");
    let texts = notice_texts(&r.sheet_edits.warnings);
    assert!(texts.iter().any(|w| w.contains("\n1:40 い: フェーズ「雑魚フェーズ」")), "{texts:?}");
    row_of(&mut s.book(), "軽減表", "えの読み");
    assert_settled(&s, &mut a);
}
