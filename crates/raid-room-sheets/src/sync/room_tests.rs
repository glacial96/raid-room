//! 部屋をまとめて同期するときの決まり（docs/specs/sheet-sync.md の 5.11）。

use raid_room_core::{DamageType, Member};

use super::fake::{FakeSheets, run};
use super::*;
use crate::layout::COL_NAME;

/// アプリ1つ分（1台の PC）の、部屋の状態
#[derive(Default)]
pub(super) struct Pc {
    name: &'static str,
    /// (ファイルの ID, 今, 控え, シートの中の ID)
    pub(super) plans: Vec<(String, Plan, Option<Plan>, String)>,
    pub(super) removed: Vec<(String, Plan)>,
    title: Option<String>,
    order: Option<Vec<String>>,
    pub(super) schedule: Schedule,
    schedule_base: Option<Schedule>,
    pub(super) people: Vec<Person>,
    people_base: Vec<Person>,
}

impl Pc {
    pub(super) fn new(name: &'static str) -> Self {
        Self { name, ..Default::default() }
    }

    fn sync(&mut self, s: &FakeSheets) -> RoomReport {
        self.try_sync(s, None).unwrap()
    }

    /// 同期する。`choices` は、ぶつかりで選んだほう。通信が途切れたら、書いたかもしれないのに結果が分からないまま Err
    pub(super) fn try_sync(&mut self, s: &FakeSheets, choices: Option<(String, HashMap<String, Choice>)>) -> Result<RoomReport, Error> {
        let plans = self.plans.iter().map(|(key, plan, base, id)| RoomPlan {
            key: key.clone(),
            plan: plan.clone(),
            base: base.clone(),
            id: id.clone(),
        });
        let req = RoomRequest {
            plans: plans.collect(),
            removed: self.removed.clone(),
            title: self.title.take(),
            order: self.order.take(),
            choices,
            schedule: &self.schedule,
            schedule_base: self.schedule_base.as_ref(),
            people: &self.people,
            people_base: &self.people_base,
            id_salt: self.name,
            client: self.name,
            now: || 1000.0,
            today: "2026-12-24",
        };
        let r = run(sync_room(&s.sheets(), &SkillLibrary::bundled(), &req))?;
        if let Some(p) = &r.people {
            (self.people, self.people_base) = (p.clone(), p.clone());
        }
        for t in &r.plans {
            let (plan, id) = (&t.report.plan, &t.report.plan_id);
            match t.key.as_ref().and_then(|k| self.plans.iter_mut().find(|p| &p.0 == k)) {
                Some(p) => (p.1, p.2) = (plan.clone(), Some(plan.clone())),
                None => self.plans.push((id.clone(), plan.clone(), Some(plan.clone()), id.clone())),
            }
        }
        self.plans.retain(|p| !r.gone.contains(&p.0));
        self.removed.clear();
        if let Some(sc) = &r.schedule {
            (self.schedule, self.schedule_base) = (sc.clone(), Some(sc.clone()));
        }
        Ok(r)
    }

    /// 同期しなくても、シート側の新しいものに気づくか
    fn news(&self, s: &FakeSheets) -> bool {
        let seen = RoomSeen {
            title: "火曜固定".into(),
            plans: self.plans.iter().map(|p| (p.3.clone(), p.2.clone().unwrap())).collect(),
            removed: self.removed.iter().map(|r| r.0.clone()).collect(),
            schedule: self.schedule_base.clone().unwrap(),
            people: self.people_base.clone(),
            id_salt: self.name.into(),
            today: "2026-12-24".into(),
        };
        run(room_has_news(&s.sheets(), &SkillLibrary::bundled(), &seen)).unwrap()
    }

    pub(super) fn ok(&mut self, s: &FakeSheets) -> RoomReport {
        let r = self.sync(s);
        assert!(r.stop.is_none(), "{r:?}");
        r
    }

    /// アプリで部屋の人の名前を直す。出欠の名前も変わる
    pub(super) fn rename(&mut self, old: &str, new: &str) {
        self.people.iter_mut().find(|p| p.name == old).unwrap().name = new.into();
        self.schedule.rename_members(&[(old.into(), new.into())]);
    }

    pub(super) fn plan(&mut self, id: &str) -> &mut Plan {
        &mut self.plans.iter_mut().find(|p| p.3 == id).unwrap().1
    }

    fn titles(&self) -> Vec<&str> {
        self.plans.iter().map(|p| p.1.title.as_str()).collect()
    }
}

fn plan(title: &str) -> Plan {
    let mut p = Plan { title: title.into(), ..Default::default() }.with_id_salt("a");
    p.members.push(Member::with_job("m1", "MT", "PLD"));
    p.add_event("全体攻撃", 20.0, DamageType::Magic);
    p.add_placement("m1", "reprisal", 19.0);
    p
}

/// 2つの軽減表と練習日のある部屋と、それを作った PC・リンクから入った PC
fn start() -> (FakeSheets, Pc, Pc) {
    let s = FakeSheets::default();
    let mut a = Pc::new("a");
    for (id, t) in [("p1", "1層"), ("p2", "2層")] {
        a.plans.push((id.into(), plan(t), None, id.into()));
    }
    a.people.push(Person { id: "u1".into(), name: "MT".into(), ..Default::default() });
    a.schedule.add("2027-01-08", "21:00", "", "a");
    a.title = Some("火曜固定".into());
    a.ok(&s);
    let mut b = Pc::new("b");
    let r = b.ok(&s);
    assert_eq!((r.title.as_str(), r.plans.len()), ("火曜固定", 2));
    (s, a, b)
}

fn tabs(s: &FakeSheets) -> Vec<String> {
    let mut v: Vec<String> = s.book().tabs.into_iter().filter(|t| !t.hidden).map(|t| t.title).collect();
    v.sort();
    v
}

/// リンクから入ると、軽減表と日程が全部そろう。どれも変わっていなければ、シートに何も書かない
#[test]
fn everything_in_the_room_arrives_at_once_and_then_stays_quiet() {
    let (s, mut a, mut b) = start();
    assert_eq!(b.titles(), ["1層", "2層"]);
    assert_eq!(b.schedule, a.schedule);
    assert!(tabs(&s).contains(&"1層".to_string()) && tabs(&s).contains(&"2層".to_string()), "{:?}", tabs(&s));
    // 2つ目を足したので、1つ目のタブに名前が付く分を書き終えてから
    a.ok(&s);
    b.ok(&s);
    let n = s.batches().len();
    for pc in [&mut a, &mut b] {
        let r = pc.ok(&s);
        assert!(r.plans.is_empty() && r.gone.is_empty(), "{r:?}");
    }
    assert_eq!(s.batches().len(), n);
}

/// 同期する前に、シート側に新しいものがあると分かる。自分の直しと、自分の同期が書いたものは数えず、シートにも書かない
#[test]
fn news_on_the_sheet_is_noticed_without_syncing() {
    let (s, mut a, mut b) = start();
    a.ok(&s);
    b.ok(&s);
    assert!(!a.news(&s) && !b.news(&s));
    // まだ同期していない自分の直し
    a.plan("p2").add_placement("m1", "rampart", 30.0);
    a.schedule.add("2027-01-15", "21:00", "", "a");
    assert!(!a.news(&s));
    a.ok(&s);
    assert!(!a.news(&s) && b.news(&s));
    b.ok(&s);
    assert!(!b.news(&s));
    let n = s.batches().len();
    // ブラウザで、軽減表・日程・メンバー・部屋の名前を直す
    let edits: [fn(&mut super::fake::Book); 4] = [
        |book| {
            let t = book.tab("1層");
            let r = t.cells.iter().position(|r| r.get(COL_NAME).is_some_and(|v| v == "全体攻撃")).unwrap();
            t.put(r, COL_NAME, json!("ブラウザで直した"));
        },
        |book| {
            let t = book.tab("日程");
            let (r, c) = find_cell(t, "21:00");
            t.put(r, c, json!("22:00"));
        },
        |book| book.tab("メンバー").put(1, crate::roster::R_NAME, json!("H1")),
        |book| book.title = "木曜固定".into(),
    ];
    for (i, edit) in edits.into_iter().enumerate() {
        let was = s.book();
        s.edit(edit);
        assert!(a.news(&s), "{i}番目の直し");
        s.edit(|book| *book = was);
        assert!(!a.news(&s));
    }
    // 新しい版のアプリが書いたシートも、そろっているようには見せない
    let was = s.book();
    s.edit(|book| {
        let t = book.tab("_meta");
        let (r, _) = find_cell(t, "schema");
        t.put(r, 1, json!("999"));
    });
    assert!(a.news(&s));
    s.edit(|book| *book = was);
    assert_eq!(s.batches().len(), n, "シートには書かない");
    // 軽減表を消した・並べ替えた
    b.order = Some(vec!["p2".into(), "p1".into()]);
    b.ok(&s);
    assert!(a.news(&s));
    a.plans.reverse();
    assert!(!a.news(&s));
    let gone = a.plans.remove(0);
    a.removed.push((gone.3, gone.2.unwrap()));
    assert!(!a.news(&s), "自分で消した、まだ同期していないもの");
    a.ok(&s);
    assert!(!a.news(&s) && b.news(&s));
}

fn find_cell(t: &super::fake::Tab, text: &str) -> (usize, usize) {
    let at = |(r, row): (usize, &Vec<Value>)| row.iter().position(|v| v == text).map(|c| (r, c));
    t.cells.iter().enumerate().find_map(at).unwrap()
}

/// 別々の軽減表と日程を直しても、1回の同期で全部伝わる。直したものだけが書かれる
#[test]
fn edits_to_any_plan_travel_in_one_sync() {
    let (s, mut a, mut b) = start();
    a.ok(&s);
    a.plan("p2").add_placement("m1", "rampart", 30.0);
    a.schedule.add("2027-01-15", "21:00", "", "a");
    s.edit(|book| {
        let t = book.tab("1層");
        let r = t.cells.iter().position(|r| r.get(COL_NAME).is_some_and(|v| v == "全体攻撃")).unwrap();
        t.put(r, COL_NAME, json!("ブラウザで直した"));
    });
    a.ok(&s);
    let r = b.ok(&s);
    assert_eq!(r.plans.len(), 2);
    for pc in [&mut a, &mut b] {
        assert_eq!(pc.plan("p1").events[0].name, "ブラウザで直した");
        assert_eq!(pc.plan("p2").placements.len(), 2);
        assert_eq!(pc.schedule.sessions.len(), 2);
    }
    // 日程だけを直したときも
    a.schedule.sessions[0].memo = "集合は20時".into();
    a.ok(&s);
    b.ok(&s);
    assert_eq!(b.schedule.sessions[0].memo, "集合は20時");
}

/// 消すと、ほかの人の手元では「部屋から消えた」と分かる。シートのタブは隠すだけで残す。残りが1つなら、タブの名前は短くなる
#[test]
fn a_removed_plan_leaves_the_room() {
    let (s, mut a, mut b) = start();
    let gone = a.plans.remove(1);
    a.removed.push((gone.3, gone.2.unwrap()));
    let r = a.ok(&s);
    assert_eq!((r.removed, r.kept.len()), (vec!["p2".to_string()], 0));
    assert_eq!(tabs(&s), ["1層", "メンバー", "日程"]);
    assert!(s.book().tabs.iter().any(|t| t.hidden && t.title == "2層（消した軽減表）"));
    let r = b.ok(&s);
    assert_eq!(r.gone, ["p2"]);
    assert_eq!(b.titles(), ["1層"]);
    assert!(a.ok(&s).plans.is_empty());
}

/// 消したあとの同期までに、ほかの人が直していたら、消さずに戻す
#[test]
fn a_plan_edited_by_others_is_not_removed() {
    let (s, mut a, mut b) = start();
    b.plan("p2").add_placement("m1", "rampart", 30.0);
    b.ok(&s);
    let gone = a.plans.remove(1);
    a.removed.push((gone.3, gone.2.unwrap()));
    let r = a.ok(&s);
    assert_eq!((r.kept, r.removed.len()), (vec![("p2".to_string(), "2層".to_string())], 0));
    assert_eq!(a.plan("p2").placements.len(), 2);
    // シートで直しただけのときも
    s.edit(|book| {
        let t = book.tab("1層");
        let r = t.cells.iter().position(|r| r.get(COL_NAME).is_some_and(|v| v == "全体攻撃")).unwrap();
        t.put(r, COL_NAME, json!("ブラウザで直した"));
    });
    let gone = b.plans.remove(0);
    b.removed.push((gone.3, gone.2.unwrap()));
    assert_eq!(b.ok(&s).kept, [("p1".to_string(), "1層".to_string())]);
    assert_eq!(b.plan("p1").events[0].name, "ブラウザで直した");
}

/// 部屋の名前は、アプリから変えられる。ブラウザで変えた名前も伝わる
#[test]
fn the_room_can_be_renamed_from_either_side() {
    let (s, mut a, mut b) = start();
    a.title = Some("絶の固定".into());
    assert_eq!(a.ok(&s).title, "絶の固定");
    assert_eq!(s.book().title, "絶の固定");
    // 2人が別々に変えたら、あとの人に、前の人の名前を伝える
    b.title = Some("水曜固定".into());
    assert_eq!(b.ok(&s).replaced_title.as_deref(), Some("絶の固定"));
    s.edit(|book| book.title = "ブラウザで".into());
    assert_eq!(b.ok(&s).title, "ブラウザで");
}

/// 同じ名前の軽減表を2つ置いても、タブの名前を取り合わない。名前を変えたら、タブの名前も変わる
#[test]
fn plans_with_the_same_name_do_not_fight_over_tabs() {
    let s = FakeSheets::default();
    let mut a = Pc::new("a");
    for id in ["p1", "p2"] {
        a.plans.push((id.into(), plan("新しい軽減表"), None, id.into()));
    }
    a.ok(&s);
    a.ok(&s);
    let n = s.batches().len();
    assert!(a.ok(&s).plans.is_empty());
    assert_eq!(s.batches().len(), n, "{:?}", tabs(&s));
    assert!(tabs(&s).iter().all(|t| !t.contains("前のもの")));
    a.plan("p2").title = "2層".into();
    a.ok(&s);
    assert!(tabs(&s).contains(&"2層".to_string()) && tabs(&s).contains(&"新しい軽減表".to_string()), "{:?}", tabs(&s));
}

/// 固定する列の境目をまたいで結合されていても（前の版の表や、人が結合したもの）、同期できる
#[test]
fn merged_cells_do_not_stop_the_sync() {
    let (s, mut a, _) = start();
    s.edit(|book| book.tabs.iter_mut().for_each(|t| t.merged.push((0, 20))));
    a.plan("p1").events[0].name = "直した".into();
    a.schedule.add("2026-12-30", "21:00", "", "a");
    a.ok(&s);
}

/// ぶつかりは、その軽減表で止まって選んでもらう。先に済んだ分は残り、選んだ結果は同じ ID のほかの軽減表に使わない
#[test]
fn a_conflict_stops_at_its_plan() {
    let (s, mut a, mut b) = start();
    a.plan("p1").title = "1層 前半".into();
    a.plan("p2").events[0].name = "アプリ A".into();
    a.ok(&s);
    b.plan("p2").events[0].name = "アプリ B".into();
    let r = b.sync(&s);
    let Some(RoomStop::Conflicts { key, conflicts }) = r.stop else { panic!("{:?}", r.stop) };
    assert_eq!((key.as_str(), conflicts.len()), ("p2", 1));
    assert_eq!(b.plan("p1").title, "1層 前半", "先に済んだ軽減表は取り込まれている");
}

/// 書いたあとの結果を受け取れずに終わっても（閉じた、通信が切れた）、そのあと直したものは、次の同期で消えない
#[test]
fn edits_after_an_unfinished_first_sync_survive() {
    let s = FakeSheets::default();
    let mut a = Pc::new("a");
    a.plans.push(("p1".into(), plan("1層"), None, "p1".into()));
    a.schedule.add("2027-01-08", "21:00", "", "a");
    a.ok(&s);
    (a.plans[0].2, a.schedule_base) = (None, None);
    a.plan("p1").add_placement("m1", "rampart", 30.0);
    a.schedule.add("2027-01-15", "21:00", "", "a");
    a.ok(&s);
    let mut b = Pc::new("b");
    b.ok(&s);
    for pc in [&mut a, &mut b] {
        assert_eq!((pc.plan("p1").placements.len(), pc.schedule.sessions.len()), (2, 2));
    }
}

/// ほかの人が出欠を答えただけなら、軽減表は部屋から消せる。答えも残る
#[test]
fn replies_do_not_keep_a_removed_plan() {
    let (s, mut a, _) = start();
    a.ok(&s);
    s.edit(|book| {
        let t = book.tab("日程");
        let (r, c) = t.cells.iter().enumerate().find_map(|(r, row)| Some((r, row.iter().position(|v| v == "MT")?))).unwrap();
        t.put(r + 1, c, json!("○"));
    });
    let gone = a.plans.remove(1);
    a.removed.push((gone.3, gone.2.unwrap()));
    let r = a.ok(&s);
    assert_eq!((r.removed, r.kept.len()), (vec!["p2".to_string()], 0));
    assert_eq!(a.schedule.sessions[0].replies.len(), 1);
}

/// 部屋に軽減表がなくなっても、空のものを足して、日程は伝わる
#[test]
fn the_schedule_travels_even_without_plans() {
    let (s, mut a, mut b) = start();
    for p in std::mem::take(&mut a.plans) {
        a.removed.push((p.3, p.2.unwrap()));
    }
    a.schedule.add("2027-01-15", "21:00", "", "a");
    let r = a.ok(&s);
    assert_eq!((r.removed.len(), a.titles()), (2, vec!["新しい軽減表"]));
    b.ok(&s);
    assert_eq!((b.titles(), b.schedule.sessions.len()), (vec!["新しい軽減表"], 2));
}

/// 「日程」の読めない書き込みは、軽減表がいくつあっても1回だけ、日程のこととして知らせる
#[test]
fn schedule_notices_are_told_once() {
    let (s, mut a, _) = start();
    a.ok(&s);
    s.edit(|book| {
        let t = book.tab("日程");
        let (r, c) = t.cells.iter().enumerate().find_map(|(r, row)| Some((r, row.iter().position(|v| v == "MT")?))).unwrap();
        t.put(r + 1, c, json!("参加します"));
    });
    for _ in 0..2 {
        let r = a.ok(&s);
        assert_eq!(r.room_notices.len(), 1, "{r:?}");
        assert!(r.plans.iter().all(|p| p.report.sheet_edits.warnings.is_empty()));
        assert!(r.plans.len() <= 1, "ほかの軽減表は書き直さない");
    }
}

/// 消した軽減表がほかの人に直されていて、手元に戻す前に止まったら、まだ「残した」と言わない（次の同期で戻して、言う）
#[test]
fn a_kept_plan_is_told_when_it_is_back() {
    let (s, mut a, mut b) = start();
    b.plan("p2").add_placement("m1", "rampart", 30.0);
    b.plan("p1").events[0].name = "アプリ B".into();
    b.ok(&s);
    a.plan("p1").events[0].name = "アプリ A".into();
    let gone = a.plans.remove(1);
    a.removed.push((gone.3, gone.2.unwrap()));
    let r = a.sync(&s);
    assert!(matches!(r.stop, Some(RoomStop::Conflicts { .. })) && r.kept.is_empty() && r.removed.is_empty(), "{r:?}");
}

/// 並べ替えると、部屋のみんなの順が変わり、軽減表のタブも同じ順に並ぶ。ほかのタブと、同じ軽減表のタブの並びは変わらない
#[test]
fn sorting_reaches_everyone_and_the_tabs() {
    let (s, mut a, mut b) = start();
    a.ok(&s);
    let titles = |s: &FakeSheets| s.book().tabs.into_iter().filter(|t| !t.hidden).map(|t| t.title).collect::<Vec<_>>();
    let before = titles(&s);
    a.order = Some(vec!["p2".into(), "p1".into()]);
    assert_eq!(a.ok(&s).order.unwrap(), ["p2", "p1"]);
    assert_eq!(b.ok(&s).order.unwrap(), ["p2", "p1"], "並べ替えていない人にも届く");
    let swap = |t: &String| match (t.strip_prefix("1層"), t.strip_prefix("2層")) {
        (Some(x), _) => (0, x.to_string()),
        (_, Some(x)) => (1, x.to_string()),
        _ => (2, t.clone()),
    };
    let of = |v: &[String], n: usize| v.iter().map(swap).filter(|t| t.0 == n).map(|t| t.1).collect::<Vec<_>>();
    let after = titles(&s);
    assert_ne!(before, after);
    let plans = |v: &[String]| v.iter().map(swap).map(|t| t.0).filter(|n| *n < 2).collect::<Vec<_>>();
    assert!(plans(&after).is_sorted_by(|a, b| a >= b), "{after:?}");
    assert!((0..3).all(|n| of(&before, n) == of(&after, n)), "{before:?} → {after:?}");
    let day = |v: &[String]| v.iter().position(|t| t == "日程");
    assert_eq!(day(&before), day(&after));
    // 同じ順なら、書かない。順を変えない同期でも、あとから足したものは後ろに入る
    let n = s.batches().len();
    b.order = Some(vec!["p2".into(), "p1".into()]);
    b.ok(&s);
    assert_eq!(s.batches().len(), n);
    b.plans.push(("p3".into(), plan("3層"), None, "p3".into()));
    assert_eq!(b.ok(&s).order.unwrap(), ["p2", "p1", "p3"]);
    // 知らないうちに増えていたものは、消えずに後ろに残る
    a.order = Some(vec!["p1".into(), "p2".into()]);
    assert_eq!(a.ok(&s).order.unwrap(), ["p1", "p2", "p3"]);
}
