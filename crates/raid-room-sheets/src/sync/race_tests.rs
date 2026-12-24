//! 同期の最中にほかの人が書いても、だれの書き込みも消えないことを確かめる（docs/specs/sheet-sync.md の 5.4・5.5）。

use raid_room_core::{Attend, DamageType, Member};

use super::fake::{Book, FakeSheets, run};
use super::*;
use crate::layout::{COL_TAG, COL_TIME};
use crate::member_view::M_NAME;
use crate::schedule_view::{S_DATE, S_MEMO, S_START};

/// アプリ1つ分（1台の PC）の状態
#[derive(Clone)]
struct App {
    name: &'static str,
    plan: Plan,
    base: Option<Plan>,
    schedule: Schedule,
    schedule_base: Option<Schedule>,
}

impl App {
    fn try_sync(&mut self, s: &FakeSheets) -> Result<SyncOutcome, Error> {
        let choices = HashMap::new();
        let req = SyncRequest {
            local: &self.plan,
            base: self.base.as_ref(),
            plan: if self.base.is_some() { PlanChoice::Existing("pa".into()) } else { PlanChoice::New("pa".into()) },
            choices: &choices,
            client: self.name,
            now: 1000.0,
            schedule: &self.schedule,
            schedule_base: self.schedule_base.as_ref(),
        };
        run(sync(&s.sheets(), &SkillLibrary::bundled(), &req))
    }

    fn sync(&mut self, s: &FakeSheets) -> SyncReport {
        match self.try_sync(s) {
            Ok(SyncOutcome::Done(r)) => {
                (self.plan, self.base) = (r.plan.clone(), Some(r.plan.clone()));
                (self.schedule, self.schedule_base) = (r.schedule.clone(), Some(r.schedule.clone()));
                *r
            }
            o => panic!("{o:?}"),
        }
    }
}

/// 同期を済ませたシートと、2台の PC
fn start() -> (FakeSheets, App, App) {
    let mut plan = Plan { title: "1層".into(), ..Default::default() }.with_id_salt("a");
    plan.members.push(Member::with_job("m1", "MT", "PLD"));
    plan.members.push(Member::with_job("m2", "ST", "WAR"));
    plan.add_event("全体攻撃", 20.0, DamageType::Magic);
    plan.add_event("強攻撃", 60.0, DamageType::Physical);
    plan.add_placement("m1", "reprisal", 19.0);
    let mut schedule = Schedule::default();
    schedule.add("2027-01-08", "21:00", "24:00", "a");
    let s = FakeSheets::default();
    let mut a = App { name: "a", plan, base: None, schedule, schedule_base: None };
    a.sync(&s);
    let mut b = App { name: "b", ..a.clone() };
    b.plan.id_salt = "b".into();
    (s, a, b)
}

/// 軽減表の、その名前の攻撃の行
fn attack_row(book: &mut Book, name: &str) -> usize {
    book.tab("軽減表").cells.iter().position(|r| r.get(COL_NAME).is_some_and(|v| v == name)).unwrap()
}

/// 軽減表の、その名前の攻撃の行に、そのスキルのチェックを入れる
fn check(book: &mut Book, attack: &str, key: &str) {
    let r = attack_row(book, attack);
    let t = book.tab("軽減表");
    let c = t.cells[KEY_ROW].iter().position(|v| v == key).unwrap();
    t.put(r, c, json!(true));
}

fn rename_attack(book: &mut Book, from: &str, to: &str) {
    let r = attack_row(book, from);
    book.tab("軽減表").put(r, COL_NAME, json!(to));
}

fn has(p: &Plan, skill: &str) -> bool {
    p.placements.iter().any(|x| x.skill_id == skill)
}

fn meta(book: &mut Book) -> Canon {
    Canon { tabs: HashMap::from([(canon::META.to_string(), RawTab::from_grid(&book.tab(canon::META).cells))]) }
}

/// 何も直さずにもう一度同期して、何も変わらない。余分なタブも同期中の印も残っていない
fn assert_settled(s: &FakeSheets, a: &mut App) {
    let before = a.plan.to_json();
    let r = a.sync(s);
    assert_eq!((r.sheet_edits.added, r.sheet_edits.changed, r.sheet_edits.removed), (0, 0, 0), "{r:?}");
    assert_eq!(a.plan.to_json(), before);
    let mut book = s.book();
    assert!(book.tabs.iter().all(|t| !t.title.contains('（')));
    assert!(meta(&mut book).locks().is_empty());
}

/// 表示用のタブの、書かれている値（タブの名前 → 行）。同じ内容の表を比べる
fn shown(s: &FakeSheets) -> Vec<(String, Grid)> {
    let row = |r: &Vec<Value>| -> Vec<Value> {
        let mut r: Vec<Value> = r.iter().map(|v| if *v == false || *v == "" { Value::Null } else { v.clone() }).collect();
        while r.last().is_some_and(Value::is_null) {
            r.pop();
        }
        r
    };
    let tab = |t: super::fake::Tab| {
        let n = t.below();
        (t.title, t.cells.iter().take(n).map(row).collect())
    };
    s.book().tabs.into_iter().filter(|t| !t.hidden).map(tab).collect()
}

/// アプリが書いているあいだ（どの要求のあいだでも）に、ブラウザで4つのタブに書かれた。
/// アプリの変更で行が増え、減り、動いても、書かれたものは残り、次の同期で取り込まれる
#[test]
fn edits_made_while_writing_survive() {
    let mut steps = 0;
    for at in (0..).step_by(9) {
        let (s, mut a, _) = start();
        let gone = a.plan.add_event("消す攻撃", 30.0, DamageType::Magic);
        let moved = a.plan.add_event("動かす攻撃", 40.0, DamageType::Magic);
        a.sync(&s);
        a.plan.remove_event(&gone);
        a.plan.event_mut(&moved).unwrap().time = 90.0;
        a.plan.add_event("足す攻撃", 10.0, DamageType::Magic);
        let h1 = a.plan.add_member("H1", None);
        a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), &h1, "WHM");
        a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "アプリのメモ");
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = count.clone();
        s.during_batch(move |b| {
            if n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) != at {
                return;
            }
            check(b, "強攻撃", "m1|rampart");
            b.tab("コメント").type_row(3, &[(1, "0:20"), (2, "全体"), (4, "散開は北")]);
            let t = b.tab("メンバー");
            let st = t.cells.iter().position(|r| r.get(M_NAME).is_some_and(|v| v == "ST")).unwrap();
            t.put(st, M_NAME, json!("サブ"));
            let t = b.tab("日程");
            t.put(1, S_MEMO, json!("2層から"));
            let c = t.cells[0].iter().position(|v| v == "ST").unwrap();
            t.put(1, c, json!("△ 30分遅れ"));
        });
        a.sync(&s);
        a.sync(&s);
        steps = count.load(std::sync::atomic::Ordering::Relaxed);
        if at >= steps {
            break;
        }
        assert!(has(&a.plan, "rampart"), "{at}: ブラウザでのチェック");
        let mut bodies: Vec<&str> = a.plan.comments.iter().map(|c| c.body.as_str()).collect();
        bodies.sort();
        assert_eq!(bodies, ["アプリのメモ", "散開は北"], "{at}");
        assert_eq!(a.plan.member("m2").unwrap().name, "サブ", "{at}");
        let day = &a.schedule.sessions[0];
        assert_eq!((day.memo.as_str(), day.replies["ST"].status, day.replies["ST"].note.as_str()), ("2層から", Attend::Maybe, "30分遅れ"));
        let names: Vec<&str> = a.plan.events.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["足す攻撃", "全体攻撃", "強攻撃", "動かす攻撃"], "{at}: アプリでの変更");
        assert_settled(&s, &mut a);
    }
    assert!(steps > 100, "{steps}");
}

/// 直しながら同期を重ねた表は、同じ内容を新しいシートに書いた表と同じになる
#[test]
fn an_edited_tab_equals_a_new_one() {
    let (s, mut a, _) = start();
    a.plan.add_event("後から", 5.0, DamageType::Physical);
    let h1 = a.plan.add_member("H1", None);
    a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), &h1, "WHM");
    a.sync(&s);
    a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), "m2", "DRK");
    let first = a.plan.events.iter().find(|e| e.name == "全体攻撃").unwrap().id.clone();
    a.plan.event_mut(&first).unwrap().time = 100.0;
    a.plan.members.swap(0, 1);
    a.schedule.add("2027-01-01", "21:00", "", "a");
    s.edit(|b| {
        b.tab("コメント").type_row(0, &[(1, "0:20"), (2, "全体"), (4, "あ")]);
        b.tab("コメント").type_row(0, &[(1, "0:10"), (2, "ST"), (4, "い")]);
        let r = b.tab("軽減表").below();
        b.tab("軽減表").put(r + 2, COL_NAME, json!("手で足した攻撃"));
        b.tab("軽減表").put(r + 2, COL_TIME, json!(50.0 / 1440.0));
    });
    a.sync(&s);
    assert_eq!((a.plan.events.len(), a.plan.comments.len()), (4, 2));
    let new = FakeSheets::default();
    let mut c = App { base: None, schedule_base: None, ..a.clone() };
    c.sync(&new);
    for (x, y) in shown(&s).into_iter().zip(shown(&new)) {
        assert_eq!(x.0, y.0);
        for (i, (p, q)) in x.1.iter().zip(&y.1).enumerate() {
            assert_eq!(p, q, "{} の {i}行目", x.0);
        }
        assert_eq!(x.1.len(), y.1.len(), "{}", x.0);
    }
    // 色とメモも（空行の数は違ってよい）
    for (x, y) in s.book().tabs.iter().filter(|t| !t.hidden).zip(new.book().tabs.iter().filter(|t| !t.hidden)) {
        for (r, c) in (0..x.paints.len().max(y.paints.len())).flat_map(|r| (0..60).map(move |c| (r, c))) {
            assert_eq!(x.paint(r, c), y.paint(r, c), "{} の {r}行 {c}列", x.title);
        }
    }
    assert_settled(&s, &mut a);
}

/// 変わっていない表示用のタブには、何も書かない
#[test]
fn unchanged_tabs_are_not_written() {
    let (s, mut a, _) = start();
    let all = *s.batches().last().unwrap();
    a.sync(&s);
    let idle = *s.batches().last().unwrap();
    assert!(idle < all / 2, "{all} → {idle}");
    // 1つのタブだけを直せば、ほかのタブには書かない。直したものは次の同期で落ち着く
    s.edit(|b| b.tab("日程").put(1, S_MEMO, json!("2層から")));
    a.sync(&s);
    assert_eq!(a.schedule.sessions[0].memo, "2層から");
    assert!(*s.batches().last().unwrap() > idle, "{:?}", s.batches());
    a.sync(&s);
    assert_eq!(*s.batches().last().unwrap(), idle, "{:?}", s.batches());
}

/// 読んでから書くまでに、同じところが両方で直された: 上書きせずに、選んでもらう
#[test]
fn the_same_field_edited_after_reading_is_a_conflict() {
    let (s, mut a, _) = start();
    let id = a.plan.events[0].id.clone();
    a.plan.event_mut(&id).unwrap().name = "アプリの名前".into();
    s.before_values(|s| s.edit(|b| rename_attack(b, "全体攻撃", "シートの名前")));
    assert!(matches!(a.try_sync(&s), Ok(SyncOutcome::Conflicts(c)) if c.len() == 1));
    s.edit(|b| assert!(attack_row(b, "シートの名前") > 0));
}

/// 書いている最中に、人が行を挿入した: 番号のずれた行に書いてしまうので、前の表を残して作り直す
#[test]
fn a_row_inserted_while_writing_does_not_corrupt_the_plan() {
    let (s, mut a, _) = start();
    let id = a.plan.events.iter().find(|e| e.name == "強攻撃").unwrap().id.clone();
    a.plan.event_mut(&id).unwrap().name = "新しい名前".into();
    s.before_batch(|s| {
        s.edit(|b| {
            let r = attack_row(b, "全体攻撃");
            b.tab("軽減表").resize(true, true, r, r + 1).unwrap();
            b.tab("軽減表").put(r, COL_NAME, json!("書きかけ"));
        })
    });
    let r = a.sync(&s);
    let names: Vec<&str> = a.plan.events.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["全体攻撃", "新しい名前"]);
    assert!(r.notes.iter().any(|n| n.contains("軽減表（読めなかった分）")), "{:?}", r.notes);
    let mut book = s.book();
    let left = book.tab("軽減表（読めなかった分）");
    assert!(!left.hidden && left.cells.iter().any(|r| r.get(COL_NAME).is_some_and(|v| v == "書きかけ")));
    assert!(book.tab("軽減表").cells.iter().any(|r| r.get(COL_NAME).is_some_and(|v| v == "新しい名前")), "新しく作り直した表");
    a.sync(&s);
    assert_eq!(a.plan.events.len(), 2);
}

/// 2人のアプリの同期が重なった。どこで割り込んでも、両方の変更が残る
#[test]
fn two_apps_syncing_at_once_keep_both_changes() {
    for at in 0..5 {
        let (s, mut a, mut b) = start();
        a.plan.add_placement("m1", "rampart", 10.0);
        let mut other = b.clone();
        other.plan.add_placement("m2", "war_shake_it_off", 30.0);
        let mut n = 0;
        s.on_request(Some(Box::new(move |s| {
            if n == at {
                // 割り込んだ人が先に印を付けていれば書き終わり、あとなら待つ
                assert!(matches!(other.try_sync(s), Ok(SyncOutcome::Done(_) | SyncOutcome::Busy(_))));
                s.edit(|_| ());
            }
            n += 1;
            true
        })));
        a.sync(&s);
        s.on_request(None);
        b.plan.add_placement("m2", "war_shake_it_off", 30.0);
        b.sync(&s);
        a.sync(&s);
        assert!(has(&a.plan, "rampart") && has(&a.plan, "war_shake_it_off"), "{at}");
        assert!(has(&b.plan, "rampart") && has(&b.plan, "war_shake_it_off"), "{at}");
        assert_settled(&s, &mut a);
    }
}

/// 先に印を付けた人がいれば、何も書かずに待ってもらう。期限の切れた印は数えない
#[test]
fn the_first_lock_wins() {
    let (s, mut a, _) = start();
    let lock = |v: &'static str| {
        s.edit(move |b| {
            let t = b.tab(canon::META);
            let r = t.below();
            t.resize(true, true, r, r + 1).unwrap();
            t.put(r, 0, json!("lock"));
            t.put(r, 1, json!(v));
        })
    };
    lock("c|999");
    assert!(matches!(a.try_sync(&s), Ok(SyncOutcome::Done(_))));
    assert!(meta(&mut s.book()).locks().is_empty(), "書き終えたら印は残らない");
    lock("b|1020");
    lock("a|1030");
    assert!(matches!(a.try_sync(&s), Ok(SyncOutcome::Busy(who)) if who == "b"));
}

/// アプリで足して同期していないスキルと、シートで足されたスキルに、同じ ID を付けない
#[test]
fn additions_on_both_sides_do_not_share_an_id() {
    let (s, mut a, _) = start();
    a.plan.add_placement("m2", "war_shake_it_off", 30.0);
    s.edit(|b| check(b, "強攻撃", "m1|rampart"));
    a.sync(&s);
    assert!(has(&a.plan, "rampart") && has(&a.plan, "war_shake_it_off"));
}

/// 読めない書き込みは、どのタブでも、書いた場所に残る
#[test]
fn unreadable_writing_stays_where_it_was_typed() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let day = b.tab("日程");
        let st = day.cells[0].iter().position(|v| v == "ST").unwrap();
        day.put(1, st, json!("たぶん行ける"));
        day.put(5, S_DATE, json!("来週の金曜"));
        day.put(5, S_START, json!("22時くらい"));
        b.tab("コメント").put(4, 1, json!("0:30"));
        b.tab("コメント").put(4, 2, json!("MT"));
        b.tab("メンバー").put(3, M_NAME, json!("MT"));
        b.tab("メンバー").put(3, M_NAME + 1, json!("白魔道士"));
    });
    for _ in 0..3 {
        a.sync(&s);
        let mut book = s.book();
        assert_eq!(book.tab("日程").cells[5][S_DATE], "来週の金曜");
        assert_eq!(book.tab("コメント").cells[4][1], "0:30");
        assert_eq!(book.tab("メンバー").cells[3][M_NAME + 1], "白魔道士");
        let all: String = book.tabs.iter().filter(|t| !t.hidden).map(|t| format!("{:?}", t.cells)).collect();
        for text in ["たぶん行ける", "来週の金曜", "22時くらい", "0:30", "白魔道士"] {
            assert_eq!(all.matches(text).count(), 1, "{text}");
        }
    }
    assert_eq!((a.schedule.sessions.len(), a.plan.comments.len(), a.plan.members.len()), (1, 0, 2));
    // 直せば取り込まれ、写しは残らない
    s.edit(|b| {
        b.tab("日程").put(5, S_DATE, json!("2027/1/15"));
        b.tab("日程").put(5, S_START, json!("22:00"));
        b.tab("コメント").put(4, 4, json!("続きを書いた"));
    });
    a.sync(&s);
    assert_eq!((a.schedule.sessions.len(), a.plan.comments.len()), (2, 1));
    assert!(!format!("{:?}", s.book().tab("日程").cells).contains("2027/1/15"));
}

/// 人が足した列（メモなど）は、同期しても消えない。行が動けば一緒に動き、表の途中に足した列は右に移る
#[test]
fn columns_people_added_are_kept() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        let t = b.tab("軽減表");
        let end = t.cells[KEY_ROW].len();
        t.resize(true, false, end, end + 1).unwrap();
        t.put(r, end, json!("右のメモ"));
        t.resize(true, false, COL_NAME + 1, COL_NAME + 2).unwrap();
        t.put(0, COL_NAME + 1, json!("メモ欄"));
        t.put(r, COL_NAME + 1, json!("途中のメモ"));
        t.dress(r, end + 1, bg(YELLOW));
        t.dress(r, COL_NAME + 1, json!({ "note": "列のメモ", "backgroundColor": rgb(YELLOW) }));
    });
    let id = a.plan.events.iter().find(|e| e.name == "強攻撃").unwrap().id.clone();
    for t in [70.0, 5.0, 80.0] {
        a.plan.event_mut(&id).unwrap().time = t;
        a.sync(&s);
        let mut book = s.book();
        let r = attack_row(&mut book, "強攻撃");
        let cells = &book.tab("軽減表").cells;
        let find = |text: &str| -> Vec<(usize, usize)> {
            let row =
                |(r, x): (usize, &Vec<Value>)| x.iter().enumerate().filter(|(_, v)| *v == text).map(|(c, _)| (r, c)).collect::<Vec<_>>();
            cells.iter().enumerate().flat_map(row).collect()
        };
        for text in ["右のメモ", "途中のメモ"] {
            let at = find(text);
            let table = cells[KEY_ROW].iter().rposition(|v| !v.is_null() && v != "").unwrap();
            assert!(at.len() == 1 && at[0].0 == r && at[0].1 > table, "{t} {text}: {at:?} {r} {table}");
        }
        assert_eq!(find("メモ欄").len(), 1);
        // 付けた色とメモも、行・列と一緒に動く
        let (right, middle) = (find("右のメモ")[0], find("途中のメモ")[0]);
        assert_eq!(mine(&mut book, "軽減表", right.0, right.1), json!({ "userEnteredFormat": bg(YELLOW) }));
        assert_eq!(mine(&mut book, "軽減表", middle.0, middle.1), json!({ "userEnteredFormat": bg(YELLOW), "note": "列のメモ" }));
    }
}

/// 人が打った式は、計算した値で読む（計算しないこの偽物では、読めない値として扱われるだけで、消えない）
#[test]
fn a_typed_formula_triggers_reading_computed_values() {
    let (s, _, _) = start();
    let raw = |s: &FakeSheets, t: &str| s.book().tab(t).cells.clone();
    for (kind, t) in [("mitigation", "軽減表"), ("schedule", "日程"), ("comments", "コメント")] {
        assert!(!has_typed_formula(kind, &raw(&s, t)), "{t}: アプリの式だけ");
        s.edit(|b| {
            let r = b.tab(t).below();
            b.tab(t).put(r, 4, json!("=A1"))
        });
        assert!(has_typed_formula(kind, &raw(&s, t)), "{t}");
    }
}

/// でたらめな割り込み: 2台の PC が同期するあいだ、通信の前にも、まとめた書き込みの処理中にも、ブラウザでの書き込みが起きる。
/// アプリが途中で終わることもある。書いたコメントは、どれも最後に正本にある
#[test]
fn nothing_written_is_lost_under_random_interleaving() {
    use std::sync::atomic::{AtomicU64, Ordering};
    for seed in 1..=8_u64 {
        let (s, a, b) = start();
        let mut apps = [a, b];
        let state = AtomicU64::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let rnd = std::sync::Arc::new(move |n: u64| {
            let x = state.load(Ordering::Relaxed).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            state.store(x, Ordering::Relaxed);
            (x >> 33) % n
        });
        let typed = std::sync::Arc::new(AtomicU64::new(0));
        let write = {
            let (r, t) = (rnd.clone(), typed.clone());
            // 書いている最中は、挿入されたばかりの行には書けない（まだ見えない）ので、下のほうの空行に書く
            move |b: &mut Book, writing: bool| {
                let text = format!("<web{}>", t.fetch_add(1, Ordering::Relaxed) + 1);
                let tab = b.tab("コメント");
                let row = tab.below() + if writing { 5 } else { 0 } + r(3) as usize;
                tab.put(row, 2, json!("全体"));
                tab.put(row, 4, json!(text));
            }
        };
        for turn in 0..8 {
            let app = &mut apps[rnd(2) as usize];
            let time = rnd(120) as f32;
            app.plan.add_comment(raid_room_core::CommentTarget::Time(time), "app", &format!("<app{turn}>"));
            let (r, w) = (rnd.clone(), write.clone());
            let mut dead = false;
            s.on_request(Some(Box::new(move |s| {
                if r(3) == 0 {
                    s.edit(|b| w(b, false));
                }
                let (r2, w2) = (r.clone(), w.clone());
                s.during_batch(move |b| {
                    if r2(60) == 0 {
                        w2(b, true);
                    }
                });
                dead |= r(12) == 0;
                !dead
            })));
            if let Ok(SyncOutcome::Done(r)) = app.try_sync(&s) {
                (app.plan, app.base) = (r.plan.clone(), Some(r.plan));
                (app.schedule, app.schedule_base) = (r.schedule.clone(), Some(r.schedule));
            }
            s.on_request(None);
            s.during_batch(|_| ());
            // 途中で終わったアプリの印は、時間が切れたことにする
            s.edit(|b| {
                let t = b.tab(canon::META);
                t.cells.retain(|r| r[0] != "lock");
            });
        }
        apps[0].sync(&s);
        apps[1].sync(&s);
        apps[0].sync(&s);
        let mut bodies: Vec<&str> = apps[0].plan.comments.iter().map(|c| c.body.as_str()).collect();
        bodies.sort();
        let mut all: Vec<String> = (1..=typed.load(Ordering::Relaxed)).map(|n| format!("<web{n}>")).collect();
        all.extend((0..8).map(|n| format!("<app{n}>")));
        all.sort();
        assert_eq!(bodies, all, "seed {seed}");
    }
}

// ─── 人が付けた色とメモ ───

fn bg(hex: u32) -> Value {
    json!({ "backgroundColor": rgb(hex) })
}

const YELLOW: u32 = 0xffff00;

/// 人が付けたものだけ
fn mine(book: &mut Book, tab: &str, r: usize, c: usize) -> Value {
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
