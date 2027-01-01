//! 同期の最中にほかの人が書いても、だれの書き込みも消えないことを確かめる（docs/specs/sheet-sync.md の 5.4・5.5）。

use raid_room_core::{Attend, DamageType, Member};

use super::fake::{Book, FakeSheets, run};
use super::people_tests::{YELLOW, bg, mine, row_of};
use super::*;
use crate::layout::{COL_MEMO, COL_TIME, column_key, note_key};
use crate::roster::R_NAME;
use crate::schedule_view::{S_DATE, S_MEMO, S_START};

/// アプリ1つ分（1台の PC）の状態
#[derive(Clone)]
pub(super) struct App {
    name: &'static str,
    pub(super) plan: Plan,
    base: Option<Plan>,
    pub(super) schedule: Schedule,
    schedule_base: Option<Schedule>,
    pub(super) people: Vec<Person>,
    people_base: Vec<Person>,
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
            today: "2026-12-24",
            schedule: &self.schedule,
            schedule_base: self.schedule_base.as_ref(),
            people: &self.people,
            people_base: &self.people_base,
        };
        run(sync(&s.sheets(), &SkillLibrary::bundled(), &req))
    }

    pub(super) fn sync(&mut self, s: &FakeSheets) -> SyncReport {
        match self.try_sync(s) {
            Ok(SyncOutcome::Done(r)) => {
                (self.plan, self.base) = (r.plan.clone(), Some(r.plan.clone()));
                (self.schedule, self.schedule_base) = (r.schedule.clone(), Some(r.schedule.clone()));
                (self.people, self.people_base) = (r.people.clone(), r.people.clone());
                *r
            }
            o => panic!("{o:?}"),
        }
    }
}

fn two_people() -> Vec<Person> {
    let person = |id: &str, name: &str, job: &str| Person { id: id.into(), name: name.into(), job: job.into(), subs: Vec::new() };
    vec![person("u1", "MT", "ナイト"), person("u2", "ST", "戦士")]
}

/// 同期を済ませたシートと、2台の PC
pub(super) fn start() -> (FakeSheets, App, App) {
    let mut plan = Plan { title: "1層".into(), ..Default::default() }.with_id_salt("a");
    plan.members.push(Member::with_job("m1", "", "PLD"));
    plan.members.push(Member::with_job("m2", "", "WAR"));
    plan.add_event("全体攻撃", 20.0, DamageType::Magic);
    plan.add_event("強攻撃", 60.0, DamageType::Physical);
    plan.add_placement("m1", "reprisal", 19.0);
    let mut schedule = Schedule::default();
    schedule.add("2027-01-08", "21:00", "24:00", "a");
    let s = FakeSheets::default();
    let mut a = App { name: "a", plan, base: None, schedule, schedule_base: None, people: two_people(), people_base: Vec::new() };
    a.sync(&s);
    let mut b = App { name: "b", ..a.clone() };
    b.plan.id_salt = "b".into();
    (s, a, b)
}

/// 軽減表の、その名前の攻撃の行
pub(super) fn attack_row(book: &mut Book, name: &str) -> usize {
    book.tab("1層").cells.iter().position(|r| r.get(COL_NAME).is_some_and(|v| v == name)).unwrap()
}

/// 軽減表のメモの列（`member` なら、その人の列）に書く
pub(super) fn memo(book: &mut Book, row: usize, member: Option<&str>, text: &str) {
    let key = member.map_or(FIXED_KEYS[COL_MEMO].to_string(), note_key);
    let t = book.tab("1層");
    let c = t.cells[KEY_ROW].iter().position(|v| *v == key).unwrap();
    t.put(row, c, json!(text));
}

/// 軽減表の、その名前の攻撃の行に、そのスキルのチェックを入れる
fn check(book: &mut Book, attack: &str, key: &str) {
    let r = attack_row(book, attack);
    let t = book.tab("1層");
    let c = t.cells[KEY_ROW].iter().position(|v| v == key).unwrap();
    t.put(r, c, json!(true));
}

pub(super) fn rename_attack(book: &mut Book, from: &str, to: &str) {
    let r = attack_row(book, from);
    book.tab("1層").put(r, COL_NAME, json!(to));
}

fn has(p: &Plan, skill: &str) -> bool {
    p.placements.iter().any(|x| x.skill_id == skill)
}

fn meta(book: &mut Book) -> Canon {
    Canon { tabs: HashMap::from([(canon::META.to_string(), RawTab::from_grid(&book.tab(canon::META).cells))]) }
}

/// 何も直さずにもう一度同期して、何も変わらない。余分なタブも同期中の印も残っていない
pub(super) fn assert_settled(s: &FakeSheets, a: &mut App) {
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

/// 使い始めたばかりの回復魔法の列に、同期が書いているあいだ（どの要求のあいだでも）に続けて入れたチェックは、消えない
#[test]
fn checks_in_a_newly_used_heal_spell_survive() {
    for spell in ["whm_cure3", "whm_cure2"] {
        for at in (0..).step_by(17) {
            let (s, mut a, _) = start();
            let h1 = a.plan.add_member(None);
            a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), &h1, "WHM");
            a.plan.add_event("あとの攻撃", 200.0, DamageType::Magic);
            a.sync(&s);
            let key = column_key(&h1, spell);
            let put = move |b: &mut Book, attack: &str, key: &str| {
                let r = attack_row(b, attack);
                let t = b.tab("1層");
                let c = t.cells[KEY_ROW].iter().position(|v| v == key).unwrap();
                // ケアルラは対象を選ぶ列
                t.put(r, c, if key.ends_with("cure2") { json!("ナイト") } else { json!(true) });
            };
            s.edit(|b| put(b, "強攻撃", &key));
            let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let (n, k) = (count.clone(), key.clone());
            s.during_batch(move |b| {
                if n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == at {
                    put(b, "あとの攻撃", &k);
                }
            });
            a.sync(&s);
            a.sync(&s);
            let uses = a.plan.placements.iter().filter(|p| p.skill_id == spell).count();
            if count.load(std::sync::atomic::Ordering::Relaxed) <= at {
                assert!(at > 0);
                break;
            }
            assert_eq!(uses, 2, "{spell} {at}");
            assert_settled(&s, &mut a);
        }
    }
}

/// アプリが書いているあいだ（どの要求のあいだでも）に、ブラウザで3つのタブに書かれた。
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
        let h1 = a.plan.add_member(None);
        a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), &h1, "WHM");
        a.plan.add_comment(raid_room_core::CommentTarget::Plan, "app", "アプリのメモ");
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = count.clone();
        s.during_batch(move |b| {
            if n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) != at {
                return;
            }
            check(b, "強攻撃", "m1|rampart");
            let r = attack_row(b, "全体攻撃");
            memo(b, r, None, "散開は北");
            memo(b, r, Some("m1"), "無敵は次に");
            let t = b.tab("メンバー");
            let st = t.cells.iter().position(|r| r.get(R_NAME).is_some_and(|v| v == "ST")).unwrap();
            t.put(st, R_NAME, json!("サブ"));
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
        assert_eq!(bodies, ["アプリのメモ", "散開は北", "無敵は次に"], "{at}");
        assert_eq!(a.people[1].name, "サブ", "{at}");
        // 出欠は、直した名前に付いてくる
        let day = &a.schedule.sessions[0];
        let answer = day.replies.get("サブ").unwrap_or_else(|| panic!("{at}: {:?}", day.replies));
        assert_eq!((day.memo.as_str(), answer.status, answer.note.as_str()), ("2層から", Attend::Maybe, "30分遅れ"));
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
    let h1 = a.plan.add_member(None);
    a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), &h1, "WHM");
    a.sync(&s);
    a.plan.set_member_job(&raid_room_core::SkillBook::bundled(), "m2", "DRK");
    let first = a.plan.events.iter().find(|e| e.name == "全体攻撃").unwrap().id.clone();
    a.plan.event_mut(&first).unwrap().time = 100.0;
    a.plan.members.swap(0, 1);
    a.schedule.add("2027-01-01", "21:00", "", "a");
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        memo(b, r, None, "あ");
        memo(b, r, Some("m2"), "い");
        let r = b.tab("1層").below();
        b.tab("1層").put(r + 2, COL_NAME, json!("手で足した攻撃"));
        b.tab("1層").put(r + 2, COL_TIME, json!(50.0 / 1440.0));
    });
    a.sync(&s);
    assert_eq!((a.plan.events.len(), a.plan.comments.len()), (4, 2));
    let new = FakeSheets::default();
    let mut c = App { base: None, schedule_base: None, people_base: Vec::new(), ..a.clone() };
    c.sync(&new);
    for (x, y) in shown(&s).into_iter().zip(shown(&new)) {
        assert_eq!(x.0, y.0);
        for (i, (p, q)) in x.1.iter().zip(&y.1).enumerate() {
            // 人の ID は、足した順に付くので違ってよい
            let (p, q) = if x.0 == "メンバー" { (&p[1..], &q[1..]) } else { (&p[..], &q[..]) };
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
            b.tab("1層").resize(true, true, r, r + 1).unwrap();
            b.tab("1層").put(r, COL_NAME, json!("書きかけ"));
        })
    });
    let r = a.sync(&s);
    let names: Vec<&str> = a.plan.events.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["全体攻撃", "新しい名前"]);
    assert!(r.notes.iter().any(|n| n.contains("1層（読めなかった分）")), "{:?}", r.notes);
    let mut book = s.book();
    let left = book.tab("1層（読めなかった分）");
    assert!(!left.hidden && left.cells.iter().any(|r| r.get(COL_NAME).is_some_and(|v| v == "書きかけ")));
    assert!(book.tab("1層").cells.iter().any(|r| r.get(COL_NAME).is_some_and(|v| v == "新しい名前")), "新しく作り直した表");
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
        let r = b.tab("1層").below() + 2;
        b.tab("1層").put(r, COL_TIME, json!("中盤あたり"));
        memo(b, r, None, "散開は北");
        b.tab("メンバー").put(3, R_NAME, json!("MT"));
        b.tab("メンバー").put(3, R_NAME + 1, json!("白魔道士"));
    });
    for _ in 0..3 {
        a.sync(&s);
        let mut book = s.book();
        assert_eq!(book.tab("日程").cells[5][S_DATE], "来週の金曜");
        let r = row_of(&mut book, "1層", "中盤あたり");
        assert_eq!(book.tab("1層").cells[r][COL_MEMO], "散開は北");
        assert_eq!(book.tab("メンバー").cells[3][R_NAME + 1], "白魔道士");
        // 隠し列の「書き出したときの値」は数えない
        let seen = |v: &&Value| !v.as_str().is_some_and(|v| v.starts_with('{'));
        let all: String =
            book.tabs.iter().filter(|t| !t.hidden).flat_map(|t| t.cells.iter().flatten().filter(seen)).map(|v| v.to_string()).collect();
        for text in ["たぶん行ける", "来週の金曜", "22時くらい", "中盤あたり", "散開は北", "白魔道士"] {
            assert_eq!(all.matches(text).count(), 1, "{text}");
        }
    }
    assert_eq!((a.schedule.sessions.len(), a.plan.comments.len(), a.plan.members.len()), (1, 0, 2));
    // 直せば取り込まれ、写しは残らない
    s.edit(|b| {
        b.tab("日程").put(5, S_DATE, json!("2027/1/15"));
        b.tab("日程").put(5, S_START, json!("22:00"));
        let r = row_of(b, "1層", "中盤あたり");
        b.tab("1層").put(r, COL_TIME, json!("0:40"));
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
        let t = b.tab("1層");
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
        let cells = &book.tab("1層").cells;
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
        assert_eq!(mine(&mut book, "1層", right.0, right.1), json!({ "userEnteredFormat": bg(YELLOW) }));
        assert_eq!(mine(&mut book, "1層", middle.0, middle.1), json!({ "userEnteredFormat": bg(YELLOW), "note": "列のメモ" }));
    }
}

/// 人が打った式は、計算した値で読む（計算しないこの偽物では、読めない値として扱われるだけで、消えない）
#[test]
fn a_typed_formula_triggers_reading_computed_values() {
    let (s, _, _) = start();
    let raw = |s: &FakeSheets, t: &str| s.book().tab(t).cells.clone();
    for (kind, t) in [("mitigation", "1層"), ("schedule", "日程")] {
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
                let row = b.tab("1層").below() + if writing { 5 } else { 0 } + r(3) as usize;
                let time = 200 + t.load(Ordering::Relaxed);
                b.tab("1層").put(row, COL_TIME, json!(time as f64 / 1440.0));
                memo(b, row, [None, Some("m1")][r(2) as usize], &text);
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
                (app.people, app.people_base) = (r.people.clone(), r.people);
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

/// 結び付きを持つ前の版のシート（列がない）でも、2台とも同じ結び付きになり、次の同期で何も変わらない。
/// そのあと、片方がアプリで軽減を早め、もう片方がシートで攻撃を動かしても、軽減は攻撃に付いていく
#[test]
fn links_are_shared_and_follow_attacks_moved_in_the_sheet() {
    let (s, mut a, mut b) = start();
    s.edit(|b| {
        let t = b.tab(crate::canon::PLACEMENTS);
        let c = t.cells[0].iter().position(|v| v == "event").unwrap();
        t.cells.iter_mut().filter(|r| r.len() > c).for_each(|r| drop(r.remove(c)));
    });
    let event = a.plan.events[0].id.clone();
    for x in [&mut a, &mut b] {
        x.sync(&s);
        assert_eq!(x.plan.placements[0].event.as_ref(), Some(&event));
        assert_settled(&s, x);
    }
    let id = a.plan.placements[0].id.clone();
    a.plan.move_placement(&SkillBook::bundled(), &id, 15.0);
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        b.tab("1層").put(r, COL_TIME, json!(30.0 / 1440.0));
    });
    a.sync(&s);
    b.sync(&s);
    for x in [&mut a, &mut b] {
        let p = &x.plan.placements[0];
        assert_eq!((x.plan.events[0].time, p.time, p.event.as_ref()), (30.0, 25.0, Some(&event)));
        assert_settled(&s, x);
    }
}
