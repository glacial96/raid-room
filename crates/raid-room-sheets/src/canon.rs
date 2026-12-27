//! 正本タブ（docs/specs/sheet-sync.md の 3）。1行 ＝ 1件。列は名前で読み書きする。
//!
//! - 1行目は列の名前。2行目から1件ずつ
//! - 知らない列は読み飛ばし、書くときも残す（新しい版が足した列を、古い版が消さない）
//! - 1つのスプレッドシートに複数のプランを入れられる（`plan` 列）。書くときは、そのプランの行だけを入れ替える
//! - 値はすべて文字列（書式なしテキストで書く）。時刻は秒の小数、真偽は true / false

use std::collections::{BTreeMap, HashMap};

use raid_room_core::{Autos, BossEvent, Comment, CommentTarget, DamageType, Logged, Member, Phase, Placement, Plan, SlotRole};

use crate::layout::{Grid, cell_str};

/// 正本の形式の版（`_meta` の `schema`）。列の意味・形を変えるときだけ上げる。列やタブを足すだけなら上げない
///
/// - 1: 最初の版
/// - 2: 部屋に1つの「メンバー」（`_people`）。前の版が、やめたタブを作り直さないように上げた
pub const SCHEMA: u32 = 2;

pub const META: &str = "_meta";
pub const PLANS: &str = "_plans";
pub const MEMBERS: &str = "_members";
pub const PHASES: &str = "_phases";
pub const EVENTS: &str = "_events";
pub const PLACEMENTS: &str = "_placements";
pub const COMMENTS: &str = "_comments";
pub const BARRIERS: &str = "_barriers";
/// 日程と出欠（部屋に1つ。プランの列はない）
pub const SCHEDULE: &str = "_schedule";
pub const ATTENDANCE: &str = "_attendance";
/// 部屋のメンバー（部屋に1つ。軽減表の枠は `_members`）
pub const PEOPLE: &str = "_people";

/// 正本タブの名前と、アプリが書く列（この順に並べる。知らない列はこの後ろに残る）
pub const TABS: [(&str, &[&str]); 11] = [
    (META, &["key", "value"]),
    (PLANS, &["id", "title", "short", "order", "next_id", "game_version"]),
    (MEMBERS, &["plan", "id", "order", "name", "job", "slot_role", "max_hp", "person", "own_job"]),
    (PHASES, &["plan", "id", "name", "start", "log_name"]),
    (
        EVENTS,
        &[
            "plan",
            "id",
            "time",
            "name",
            "damage_type",
            "raidwide",
            "tankbuster",
            "memo",
            "hits",
            "max_damage",
            "party_damage",
            "tank_damage",
            "takers",
            "autos_secs",
            "autos_count",
            "log_name",
            "log_damage_type",
            "log_raidwide",
            "log_tankbuster",
            "log_autos_secs",
            "log_autos_count",
            "log_added",
        ],
    ),
    (PLACEMENTS, &["plan", "id", "member", "skill", "time", "target", "event"]),
    (COMMENTS, &["plan", "id", "target_type", "target", "member", "time", "author", "body", "reply_to"]),
    (BARRIERS, &["plan", "skill", "amount"]),
    (SCHEDULE, &["id", "date", "start", "end", "memo"]),
    (ATTENDANCE, &["session", "member", "status", "note"]),
    (PEOPLE, &["id", "order", "name", "job"]),
];

/// `_placements` の `event`: 一緒に動く攻撃が「なし」。空は、この列を持つ前の版が書いた行で、まだ決めていない
const NO_EVENT: &str = "-";

pub use raid_room_core::Person;

/// 軽減表の枠と、そこに入る部屋の人
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seat {
    pub plan: String,
    pub member: String,
    /// 枠の名前とジョブ（最後に同期したときの、部屋の人の名前とジョブ）
    pub name: String,
    pub job: String,
    /// 部屋の人の ID。前の版のシートなら空
    pub person: String,
    /// ふだんのジョブに付いていかない、この軽減表だけのジョブか
    pub own: bool,
}

/// 1件（列の名前 → 値）
pub type Record = BTreeMap<String, String>;

/// 1つの正本タブの中身
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawTab {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl RawTab {
    pub fn from_grid(grid: &Grid) -> Self {
        let mut rows = grid.iter().map(|r| r.iter().map(cell_str).collect::<Vec<_>>());
        let headers = rows.next().unwrap_or_default();
        Self { headers, rows: rows.filter(|r| r.iter().any(|c| !c.is_empty())).collect() }
    }

    pub fn records(&self) -> Vec<Record> {
        self.rows
            .iter()
            .map(|r| {
                self.headers
                    .iter()
                    .enumerate()
                    .filter(|(_, h)| !h.is_empty())
                    .map(|(i, h)| (h.clone(), r.get(i).cloned().unwrap_or_default()))
                    .collect()
            })
            .collect()
    }

    /// 書かれている内容が同じか（API は行の末尾の空のセルを返さないので、その違いは見ない）
    pub fn same_as(&self, other: &RawTab) -> bool {
        let grid = |t: &RawTab| -> Vec<Vec<String>> {
            let trim = |r: Vec<String>| r[..r.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1)].to_vec();
            t.to_grid().into_iter().map(trim).collect()
        };
        grid(self) == grid(other)
    }

    /// 1行目（列の名前）と中身を、書く形にする
    pub fn to_grid(&self) -> Vec<Vec<String>> {
        std::iter::once(self.headers.clone()).chain(self.rows.iter().cloned()).collect()
    }
}

/// スプレッドシートの正本タブすべて（タブ名 → 中身）。ないタブは空
#[derive(Debug, Clone, Default)]
pub struct Canon {
    pub tabs: HashMap<String, RawTab>,
}

/// プランの一覧の1件
#[derive(Debug, Clone, PartialEq)]
pub struct PlanSummary {
    pub id: String,
    pub title: String,
    pub short: String,
}

fn num(v: f32) -> String {
    let r = (v as f64 * 1000.0).round() / 1000.0;
    format!("{r}")
}
fn opt<T: ToString>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}
fn flag(v: bool) -> String {
    (if v { "true" } else { "false" }).into()
}
fn rec(pairs: &[(&str, String)]) -> Record {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}
fn key_of<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}
fn from_key<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

impl Canon {
    pub fn tab(&self, name: &str) -> RawTab {
        self.tabs.get(name).cloned().unwrap_or_default()
    }

    /// `_meta` の値
    pub fn meta(&self, key: &str) -> Option<String> {
        self.tab(META).records().into_iter().find(|r| r.get("key").map(String::as_str) == Some(key)).and_then(|r| r.get("value").cloned())
    }

    /// 正本があるか（`_meta` があれば、正本の形のシート）
    pub fn exists(&self) -> bool {
        self.tabs.contains_key(META)
    }

    pub fn schema(&self) -> u32 {
        self.meta("schema").and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    pub fn revision(&self) -> u64 {
        self.meta("revision").and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    pub fn plans(&self) -> Vec<PlanSummary> {
        let mut v: Vec<(f64, PlanSummary)> = self
            .tab(PLANS)
            .records()
            .into_iter()
            .filter(|r| r.get("id").is_some_and(|s| !s.is_empty()))
            .map(|r| {
                let get = |k: &str| r.get(k).cloned().unwrap_or_default();
                (get("order").parse().unwrap_or(0.0), PlanSummary { id: get("id"), title: get("title"), short: get("short") })
            })
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, p)| p).collect()
    }

    /// プランを組み立てる。ないプランなら None。読めない行は飛ばして警告に
    pub fn read_plan(&self, plan_id: &str, warnings: &mut Vec<String>) -> Option<Plan> {
        let head = self.tab(PLANS).records().into_iter().find(|r| r.get("id").map(String::as_str) == Some(plan_id))?;
        let mine = |tab: &str| -> Vec<Record> {
            self.tab(tab).records().into_iter().filter(|r| r.get("plan").map(String::as_str) == Some(plan_id)).collect()
        };
        let g = |r: &Record, k: &str| r.get(k).cloned().unwrap_or_default();
        let f = |r: &Record, k: &str| r.get(k).and_then(|v| v.parse::<f32>().ok());
        let u = |r: &Record, k: &str| r.get(k).and_then(|v| v.parse::<u64>().ok());
        let b = |r: &Record, k: &str| g(r, k) == "true";
        let mut bad = |tab: &str, r: &Record| warnings.push(format!("{tab} の {} が読めませんでした", g(r, "id")));

        let mut plan = Plan {
            title: g(&head, "title"),
            next_id: u(&head, "next_id").unwrap_or(0),
            game_version: g(&head, "game_version"),
            ..Default::default()
        };
        let mut members: Vec<(f32, Member)> = Vec::new();
        for r in mine(MEMBERS) {
            let slot_role = from_key::<SlotRole>(&g(&r, "slot_role"));
            members.push((
                f(&r, "order").unwrap_or(0.0),
                Member {
                    id: g(&r, "id"),
                    name: g(&r, "name"),
                    job: g(&r, "job"),
                    slot_role,
                    max_hp: u(&r, "max_hp").map(|v| v as u32),
                    person: g(&r, "person"),
                },
            ));
        }
        members.sort_by(|a, b| a.0.total_cmp(&b.0));
        plan.members = members.into_iter().map(|(_, m)| m).collect();
        for r in mine(PHASES) {
            match f(&r, "start") {
                Some(start) => {
                    let logged = Some(g(&r, "log_name")).filter(|s| !s.is_empty());
                    plan.phases.push(Phase { id: g(&r, "id"), name: g(&r, "name"), start, logged })
                }
                None => bad(PHASES, &r),
            }
        }
        // オートアタックの区間（この列を持つ前の版が書いた行は、どれも区間ではない）
        let autos = |r: &Record, of: &str| {
            let (secs, count) = (f(r, &format!("{of}autos_secs"))?, u(r, &format!("{of}autos_count"))?);
            Some(Autos { secs, count: count as u32 })
        };
        for r in mine(EVENTS) {
            let Some(time) = f(&r, "time") else {
                bad(EVENTS, &r);
                continue;
            };
            plan.events.push(BossEvent {
                id: g(&r, "id"),
                time,
                name: g(&r, "name"),
                damage_type: from_key(&g(&r, "damage_type")).unwrap_or(DamageType::Unknown),
                raidwide: b(&r, "raidwide"),
                tankbuster: b(&r, "tankbuster"),
                memo: g(&r, "memo"),
                hits: u(&r, "hits").map(|v| v as u32),
                max_damage: u(&r, "max_damage"),
                party_damage: u(&r, "party_damage"),
                tank_damage: u(&r, "tank_damage"),
                takers: g(&r, "takers").split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect(),
                autos: autos(&r, ""),
                // 控えがあるかは種類で見る
                logged: from_key(&g(&r, "log_damage_type")).map(|damage_type| Logged {
                    name: g(&r, "log_name"),
                    damage_type,
                    raidwide: b(&r, "log_raidwide"),
                    tankbuster: b(&r, "log_tankbuster"),
                    autos: autos(&r, "log_"),
                    added: b(&r, "log_added"),
                }),
            });
        }
        // 結び付きの列を持つ前の版が書いた行
        let mut unlinked = Vec::new();
        for r in mine(PLACEMENTS) {
            let Some(time) = f(&r, "time") else {
                bad(PLACEMENTS, &r);
                continue;
            };
            let event = g(&r, "event");
            if event.is_empty() {
                unlinked.push(g(&r, "id"));
            }
            plan.placements.push(Placement {
                id: g(&r, "id"),
                member_id: g(&r, "member"),
                skill_id: g(&r, "skill"),
                time,
                target: Some(g(&r, "target")).filter(|s| !s.is_empty()),
                event: Some(event).filter(|e| e != NO_EVENT && !e.is_empty()),
            });
        }
        for r in mine(COMMENTS) {
            let target = match g(&r, "target_type").as_str() {
                "event" => CommentTarget::Event(g(&r, "target")),
                "placement" => CommentTarget::Placement(g(&r, "target")),
                "time" => match f(&r, "time") {
                    Some(t) => CommentTarget::Time(t),
                    None => {
                        bad(COMMENTS, &r);
                        continue;
                    }
                },
                "member" => CommentTarget::Member { member: g(&r, "member"), time: f(&r, "time").unwrap_or(0.0) },
                "plan" => CommentTarget::Plan,
                _ => {
                    bad(COMMENTS, &r);
                    continue;
                }
            };
            plan.comments.push(Comment {
                id: g(&r, "id"),
                target,
                author: g(&r, "author"),
                body: g(&r, "body"),
                reply_to: Some(g(&r, "reply_to")).filter(|s| !s.is_empty()),
            });
        }
        for r in mine(BARRIERS) {
            if let Some(a) = u(&r, "amount") {
                plan.barriers.insert(g(&r, "skill"), a as u32);
            }
        }
        plan.sort();
        plan.link_overlapped(unlinked.iter().map(String::as_str));
        plan.clear_missing_links();
        Some(plan)
    }

    /// プランを書き込んだ形にする（そのプランの行だけを入れ替える。ほかのプランの行・知らない列は残す）。
    /// `order` は新しいプランの並び順（すでにあるプランは今の順のまま）
    pub fn write_plan(&mut self, plan_id: &str, plan: &Plan, short: &str) {
        let existing = self.tab(PLANS).records().into_iter().find(|r| r.get("id").map(String::as_str) == Some(plan_id));
        let order = existing.as_ref().and_then(|r| r.get("order").cloned()).unwrap_or_else(|| self.next_order().to_string());
        self.put(
            PLANS,
            None,
            plan_id,
            &["id"],
            vec![rec(&[
                ("id", plan_id.into()),
                ("title", plan.title.clone()),
                ("short", short.to_string()),
                ("order", order),
                ("next_id", plan.next_id.to_string()),
                ("game_version", plan.game_version.clone()),
            ])],
        );
        let p = || ("plan", plan_id.to_string());
        let members = plan
            .members
            .iter()
            .enumerate()
            .map(|(i, m)| {
                rec(&[
                    p(),
                    ("id", m.id.clone()),
                    ("order", i.to_string()),
                    ("name", m.name.clone()),
                    ("job", m.job.clone()),
                    ("slot_role", m.slot_role.map(|r| key_of(&r)).unwrap_or_default()),
                    ("max_hp", opt(m.max_hp)),
                    ("person", m.person.clone()),
                ])
            })
            .collect();
        self.put(MEMBERS, Some("plan"), plan_id, &["id"], members);
        let phases = plan
            .phases
            .iter()
            .map(|ph| {
                rec(&[
                    p(),
                    ("id", ph.id.clone()),
                    ("name", ph.name.clone()),
                    ("start", num(ph.start)),
                    ("log_name", ph.logged.clone().unwrap_or_default()),
                ])
            })
            .collect();
        self.put(PHASES, Some("plan"), plan_id, &["id"], phases);
        let events = plan
            .events
            .iter()
            .map(|e| {
                let log = e.logged.as_ref();
                rec(&[
                    p(),
                    ("id", e.id.clone()),
                    ("time", num(e.time)),
                    ("name", e.name.clone()),
                    ("damage_type", key_of(&e.damage_type)),
                    ("raidwide", flag(e.raidwide)),
                    ("tankbuster", flag(e.tankbuster)),
                    ("memo", e.memo.clone()),
                    ("hits", opt(e.hits)),
                    ("max_damage", opt(e.max_damage)),
                    ("party_damage", opt(e.party_damage)),
                    ("tank_damage", opt(e.tank_damage)),
                    ("takers", e.takers.join(",")),
                    ("autos_secs", e.autos.map(|a| num(a.secs)).unwrap_or_default()),
                    ("autos_count", opt(e.autos.map(|a| a.count))),
                    ("log_name", log.map(|l| l.name.clone()).unwrap_or_default()),
                    ("log_damage_type", log.map(|l| key_of(&l.damage_type)).unwrap_or_default()),
                    ("log_raidwide", log.map(|l| flag(l.raidwide)).unwrap_or_default()),
                    ("log_tankbuster", log.map(|l| flag(l.tankbuster)).unwrap_or_default()),
                    ("log_autos_secs", log.and_then(|l| l.autos).map(|a| num(a.secs)).unwrap_or_default()),
                    ("log_autos_count", opt(log.and_then(|l| l.autos).map(|a| a.count))),
                    ("log_added", log.map(|l| flag(l.added)).unwrap_or_default()),
                ])
            })
            .collect();
        self.put(EVENTS, Some("plan"), plan_id, &["id"], events);
        let placements = plan
            .placements
            .iter()
            .map(|x| {
                rec(&[
                    p(),
                    ("id", x.id.clone()),
                    ("member", x.member_id.clone()),
                    ("skill", x.skill_id.clone()),
                    ("time", num(x.time)),
                    ("target", x.target.clone().unwrap_or_default()),
                    ("event", x.event.clone().unwrap_or_else(|| NO_EVENT.into())),
                ])
            })
            .collect();
        self.put(PLACEMENTS, Some("plan"), plan_id, &["id"], placements);
        let comments = plan
            .comments
            .iter()
            .map(|c| {
                let (ty, target, member, time) = match &c.target {
                    CommentTarget::Event(id) => ("event", id.clone(), String::new(), String::new()),
                    CommentTarget::Placement(id) => ("placement", id.clone(), String::new(), String::new()),
                    CommentTarget::Time(t) => ("time", String::new(), String::new(), num(*t)),
                    CommentTarget::Member { member, time } => ("member", String::new(), member.clone(), num(*time)),
                    CommentTarget::Plan => ("plan", String::new(), String::new(), String::new()),
                };
                rec(&[
                    p(),
                    ("id", c.id.clone()),
                    ("target_type", ty.into()),
                    ("target", target),
                    ("member", member),
                    ("time", time),
                    ("author", c.author.clone()),
                    ("body", c.body.clone()),
                    ("reply_to", c.reply_to.clone().unwrap_or_default()),
                ])
            })
            .collect();
        self.put(COMMENTS, Some("plan"), plan_id, &["id"], comments);
        let barriers = plan.barriers.iter().map(|(k, v)| rec(&[p(), ("skill", k.clone()), ("amount", v.to_string())])).collect();
        self.put(BARRIERS, Some("plan"), plan_id, &["skill"], barriers);
    }

    /// 新しいプランの並び順（いちばん後ろ。途中のプランが消えて番号が空いていても、重ならないように）
    fn next_order(&self) -> f64 {
        let orders = self.tab(PLANS).records();
        orders.iter().filter_map(|r| r.get("order")?.parse::<f64>().ok()).fold(-1.0, f64::max) + 1.0
    }

    /// プランを `ids` の順に並べる。`ids` にないもの（ほかの人が足したばかりのもの）は、今の順のまま後ろに
    pub fn sort_plans(&mut self, ids: &[String]) {
        let mut now: Vec<String> = self.plans().into_iter().map(|p| p.id).collect();
        now.sort_by_key(|id| ids.iter().position(|x| x == id).unwrap_or(usize::MAX));
        let mut recs = self.tab(PLANS).records();
        for r in &mut recs {
            if let Some(i) = now.iter().position(|id| r.get("id") == Some(id)) {
                r.insert("order".into(), i.to_string());
            }
        }
        let tab = self.tab(PLANS);
        self.tabs.insert(PLANS.into(), rebuild(PLANS, &tab, recs));
    }

    /// `_meta` の値を入れる
    pub fn set_meta(&mut self, key: &str, value: &str) {
        let mut recs: Vec<Record> = self.tab(META).records();
        match recs.iter_mut().find(|r| r.get("key").map(String::as_str) == Some(key)) {
            Some(r) => {
                r.insert("value".into(), value.into());
            }
            None => recs.push(rec(&[("key", key.into()), ("value", value.into())])),
        }
        let tab = self.tab(META);
        self.tabs.insert(META.into(), rebuild(META, &tab, recs));
    }

    /// 同期中の印（`_meta` の `lock` の行）を、書かれた順に。同期する人ごとに1行ある（docs/specs/sheet-sync.md の 5.5）
    pub fn locks(&self) -> Vec<String> {
        let lock = |r: Record| (r.get("key").map(String::as_str) == Some("lock")).then(|| r.get("value").cloned()).flatten();
        self.tab(META).records().into_iter().filter_map(lock).filter(|v| !v.is_empty()).collect()
    }

    /// 同期中の印をすべて外す
    pub fn clear_locks(&mut self) {
        let mut tab = self.tab(META);
        let key = tab.headers.iter().position(|h| h == "key");
        tab.rows.retain(|r| key.and_then(|c| r.get(c)).map(String::as_str) != Some("lock"));
        self.tabs.insert(META.into(), tab);
    }

    /// タブの、そのプランの行（`plan_col` が None なら `id` が `plan_id` の行）を `new` に入れ替える。
    /// 入れ替える行に知らない列の値があれば、同じ件（`keys` の列で見分ける）に残す
    /// 日程と出欠を組み立てる（部屋に1つ）。読めない行は飛ばして警告に
    pub fn read_schedule(&self, warnings: &mut Vec<String>) -> raid_room_core::Schedule {
        use raid_room_core::{Attend, Reply, Schedule, Session};
        let g = |r: &Record, k: &str| r.get(k).cloned().unwrap_or_default();
        let mut s = Schedule::default();
        for r in self.tab(SCHEDULE).records() {
            let id = g(&r, "id");
            if id.is_empty() || raid_room_core::schedule::parse_date(&g(&r, "date")).is_none() {
                warnings.push(format!("{SCHEDULE} の {id} が読めませんでした"));
                continue;
            }
            s.sessions.push(Session {
                id,
                date: g(&r, "date"),
                start: g(&r, "start"),
                end: g(&r, "end"),
                memo: g(&r, "memo"),
                replies: Default::default(),
            });
        }
        for r in self.tab(ATTENDANCE).records() {
            let Some(status) = from_key::<Attend>(&g(&r, "status")) else { continue };
            if let Some(x) = s.get_mut(&g(&r, "session")) {
                x.replies.insert(g(&r, "member"), Reply { status, note: g(&r, "note") });
            }
        }
        s.sort();
        s
    }

    /// 日程と出欠を書き込んだ形にする（知らない列は残す）
    pub fn write_schedule(&mut self, s: &raid_room_core::Schedule) {
        let sessions = s
            .sessions
            .iter()
            .map(|x| {
                rec(&[
                    ("id", x.id.clone()),
                    ("date", x.date.clone()),
                    ("start", x.start.clone()),
                    ("end", x.end.clone()),
                    ("memo", x.memo.clone()),
                ])
            })
            .collect();
        self.put_where(SCHEDULE, |_| true, &["id"], sessions);
        let replies = s
            .sessions
            .iter()
            .flat_map(|x| {
                x.replies.iter().map(move |(m, r)| {
                    rec(&[("session", x.id.clone()), ("member", m.clone()), ("status", key_of(&r.status)), ("note", r.note.clone())])
                })
            })
            .collect();
        self.put_where(ATTENDANCE, |_| true, &["session", "member"], replies);
    }

    /// 部屋のメンバー（並び順に）
    pub fn read_people(&self) -> Vec<Person> {
        let get = |r: &Record, k: &str| r.get(k).cloned().unwrap_or_default();
        let person = |r: Record| {
            let order = get(&r, "order").parse::<usize>().unwrap_or(usize::MAX);
            (order, Person { id: get(&r, "id"), name: get(&r, "name"), job: get(&r, "job") })
        };
        let mut out: Vec<(usize, Person)> = self.tab(PEOPLE).records().into_iter().map(person).filter(|p| !p.1.id.is_empty()).collect();
        out.sort_by_key(|p| p.0);
        out.into_iter().map(|p| p.1).collect()
    }

    /// 部屋のメンバーを書き込んだ形にする（知らない列は残す）
    pub fn write_people(&mut self, people: &[Person]) {
        let row = |(i, p): (usize, &Person)| {
            rec(&[("id", p.id.clone()), ("order", i.to_string()), ("name", p.name.clone()), ("job", p.job.clone())])
        };
        self.put_where(PEOPLE, |_| true, &["id"], people.iter().enumerate().map(row).collect());
    }

    /// すべての軽減表の枠（軽減表の順、枠の順に）
    pub fn seats(&self) -> Vec<Seat> {
        let records = self.tab(MEMBERS).records();
        let get = |r: &Record, k: &str| r.get(k).cloned().unwrap_or_default();
        let link = |plan: &str, id: &str| records.iter().find(|r| get(r, "plan") == plan && get(r, "id") == id);
        let mut out = Vec::new();
        for p in self.plans() {
            for m in self.read_plan(&p.id, &mut Vec::new()).unwrap_or_default().members {
                let of = |k: &str| link(&p.id, &m.id).map(|r| get(r, k)).unwrap_or_default();
                let (person, own) = (of("person"), of("own_job") == "true");
                out.push(Seat { plan: p.id.clone(), name: m.name.clone(), job: m.job_label(), person, own, member: m.id });
            }
        }
        out
    }

    /// 枠に入る人を書き込んだ形にする（枠そのものは `write_plan` で書く）
    pub fn write_seats(&mut self, seats: &[Seat]) {
        let mut records = self.tab(MEMBERS).records();
        for r in &mut records {
            let is = |k: &str, v: &String| r.get(k) == Some(v);
            if let Some(s) = seats.iter().find(|s| is("plan", &s.plan) && is("id", &s.member)) {
                r.insert("person".into(), s.person.clone());
                r.insert("own_job".into(), if s.own { flag(true) } else { String::new() });
            }
        }
        let tab = self.tab(MEMBERS);
        self.tabs.insert(MEMBERS.into(), rebuild(MEMBERS, &tab, records));
    }

    /// 部屋のメンバーの名前（すべてのプランの `_members`。並びは最初に出てきた順）
    pub fn member_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.tab(MEMBERS).records() {
            if let Some(n) = r.get("name").filter(|n| !n.is_empty() && !out.contains(n)) {
                out.push(n.clone());
            }
        }
        out
    }

    /// プランを正本から消す。そこに参加していた人は、部屋に残る
    pub fn remove_plan(&mut self, plan_id: &str) {
        for (tab, cols) in TABS {
            if tab == PLANS || cols.first() == Some(&"plan") {
                self.put(tab, (tab != PLANS).then_some("plan"), plan_id, &[], Vec::new());
            }
        }
    }

    fn put(&mut self, tab: &str, plan_col: Option<&str>, plan_id: &str, keys: &[&str], new: Vec<Record>) {
        let mine = |r: &Record| match plan_col {
            Some(c) => r.get(c).map(String::as_str) == Some(plan_id),
            None => r.get("id").map(String::as_str) == Some(plan_id),
        };
        self.put_where(tab, mine, keys, new);
    }

    /// `mine` の行を `new` に入れ替える（知らない列の値は、同じ鍵の行から引き継ぐ）
    fn put_where(&mut self, tab: &str, mine: impl Fn(&Record) -> bool, keys: &[&str], new: Vec<Record>) {
        let old_tab = self.tab(tab);
        let key = |r: &Record| keys.iter().map(|k| r.get(*k).cloned().unwrap_or_default()).collect::<Vec<_>>();
        let old = old_tab.records();
        let old_mine: HashMap<Vec<String>, Record> = old.iter().filter(|r| mine(r)).map(|r| (key(r), r.clone())).collect();
        let mut out: Vec<Record> = Vec::new();
        let mut placed = false;
        let mut new_with_extra: Vec<Record> = new
            .into_iter()
            .map(|mut r| {
                if let Some(o) = old_mine.get(&key(&r)) {
                    for (k, v) in o {
                        r.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                r
            })
            .collect();
        // ほかのプランの行の並びは変えず、このプランの行は、もとあった場所にまとめて入れる
        for r in old {
            if mine(&r) {
                if !placed {
                    out.append(&mut new_with_extra);
                    placed = true;
                }
            } else {
                out.push(r);
            }
        }
        if !placed {
            out.append(&mut new_with_extra);
        }
        self.tabs.insert(tab.into(), rebuild(tab, &old_tab, out));
    }
}

/// 列の名前をそろえて（アプリの列 → 今ある知らない列の順）、件をタブの形にする
fn rebuild(tab: &str, old: &RawTab, recs: Vec<Record>) -> RawTab {
    let known: &[&str] = TABS.iter().find(|(n, _)| *n == tab).map(|(_, c)| *c).unwrap_or(&[]);
    let mut headers: Vec<String> = known.iter().map(|s| s.to_string()).collect();
    for h in old.headers.iter().chain(recs.iter().flat_map(|r| r.keys())) {
        if !h.is_empty() && !headers.contains(h) {
            headers.push(h.clone());
        }
    }
    let rows = recs.iter().map(|r| headers.iter().map(|h| r.get(h).cloned().unwrap_or_default()).collect()).collect();
    RawTab { headers, rows }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::Member;

    fn sample() -> Plan {
        let mut p = Plan { title: "1層".into(), ..Default::default() };
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.members.push(Member { max_hp: Some(200_000), ..Member::with_job("m2", "H1", "") });
        p.members[1].slot_role = Some(SlotRole::Healer);
        p.phases.push(Phase { id: "ph1".into(), name: "P1".into(), start: 0.0, logged: None });
        let e = p.add_event("全体攻撃", 20.5, DamageType::Magic);
        p.event_mut(&e).unwrap().raidwide = true;
        p.event_mut(&e).unwrap().party_damage = Some(90_000);
        p.event_mut(&e).unwrap().takers = vec!["m1".into(), "m2".into()];
        let pl = p.add_placement("m1", "reprisal", 19.5);
        p.placement_mut(&pl).unwrap().target = None;
        p.add_comment(CommentTarget::Event(e.clone()), "A", "散開");
        let c = p.add_comment(CommentTarget::Member { member: "m2".into(), time: 30.0 }, "B", "ここでベル");
        p.add_reply(&c, "A", "了解");
        p.add_comment(CommentTarget::Time(12.3), "A", "時刻");
        p.add_comment(CommentTarget::Plan, "A", "全体");
        p.barriers.insert("pld_divine_veil".into(), 30_000);
        p.sort();
        p
    }

    /// ログの値の控えも往復する。人が足してからログと結べたことも残る。控えのないものは、ないまま
    #[test]
    fn logged_values_round_trip() {
        let mut p = sample();
        p.phases[0].logged = Some("P1".into());
        p.phases.push(Phase { id: "ph2".into(), name: "足した".into(), start: 9.0, logged: None });
        p.events[0].mark_logged();
        p.events[0].autos = Some(Autos { secs: 40.3, count: 12 });
        p.events[0].logged.as_mut().unwrap().autos = Some(Autos { secs: 38.0, count: 11 });
        p.events[0].name = "直した名前".into();
        let own = p.add_event("足した", 30.0, DamageType::Unknown);
        p.event_mut(&own).unwrap().logged = Some(Logged { name: "ログの名前".into(), added: true, ..Default::default() });
        p.add_event("足しただけ", 40.0, DamageType::Unknown);
        let mut c = Canon::default();
        c.write_plan("pa", &p, "");
        let q = c.read_plan("pa", &mut Vec::new()).unwrap();
        assert_eq!((q.events, q.phases), (p.events, p.phases));
    }

    /// `event` の列がない・空なら前後1秒の決まりで付け、「なし」（`-`）は、なしのまま
    #[test]
    fn rows_without_links_get_them_on_read() {
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        let e = p.add_event("攻撃", 20.0, DamageType::Magic);
        let ids = [19.0, 40.0, 20.5].map(|t| p.add_placement("m1", "reprisal", t));
        p.placement_mut(&ids[2]).unwrap().event = None;
        let mut c = Canon::default();
        c.write_plan("pa", &p, "");
        let links = |c: &Canon| {
            let q = c.read_plan("pa", &mut Vec::new()).unwrap();
            ids.clone().map(|id| q.placement(&id).unwrap().event.clone())
        };
        assert_eq!(links(&c), [Some(e.clone()), None, None]);
        // ほかの軽減表を先に同期して、列だけできている
        let tab = c.tabs.get_mut(PLACEMENTS).unwrap();
        let col = tab.headers.iter().position(|h| h == "event").unwrap();
        tab.rows.iter_mut().for_each(|r| r[col].clear());
        assert_eq!(links(&c), [Some(e.clone()), None, Some(e.clone())]);
        // 前の版のシート（列がない）
        let tab = c.tabs.get_mut(PLACEMENTS).unwrap();
        tab.headers.remove(col);
        tab.rows.iter_mut().for_each(|r| drop(r.remove(col)));
        assert_eq!(links(&c), [Some(e.clone()), None, Some(e)]);
    }

    #[test]
    fn plan_round_trips_through_tabs() {
        let p = sample();
        let mut c = Canon::default();
        c.write_plan("pa", &p, "1層");
        let mut w = Vec::new();
        let back = c.read_plan("pa", &mut w).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(back.to_json(), p.to_json());
        assert_eq!(c.plans(), vec![PlanSummary { id: "pa".into(), title: "1層".into(), short: "1層".into() }]);
    }

    /// 並べ替えても、ほかの列とほかの人が足したプランは残る。消えて番号が空いたあとに足しても、いちばん後ろに入る
    #[test]
    fn plans_can_be_sorted() {
        let mut c = Canon::default();
        for id in ["pa", "pb", "pc"] {
            c.write_plan(id, &sample(), id);
        }
        let ids = |c: &Canon| c.plans().into_iter().map(|p| p.id).collect::<Vec<_>>();
        c.sort_plans(&["pc".into(), "gone".into(), "pa".into()]);
        assert_eq!(ids(&c), ["pc", "pa", "pb"]);
        assert_eq!(c.read_plan("pa", &mut Vec::new()).unwrap().to_json(), sample().to_json());
        c.remove_plan("pa");
        c.write_plan("pd", &sample(), "pd");
        assert_eq!(ids(&c), ["pc", "pb", "pd"]);
    }

    #[test]
    fn writing_one_plan_keeps_other_plans_and_unknown_columns() {
        let p = sample();
        let mut c = Canon::default();
        c.write_plan("pa", &p, "1層");
        c.write_plan("pb", &Plan { title: "2層".into(), ..p.clone() }, "2層");
        // 新しい版が足した列（ここでは placements の note）を、古い版が書き直しても消さない
        let mut tab = c.tab(PLACEMENTS);
        tab.headers.push("note".into());
        for r in &mut tab.rows {
            r.push("あとで".into());
        }
        c.tabs.insert(PLACEMENTS.into(), tab);
        let mut changed = p.clone();
        changed.placements[0].time = 18.0;
        changed.title = "1層（改）".into();
        c.write_plan("pa", &changed, "1層");
        let recs = c.tab(PLACEMENTS).records();
        assert_eq!(recs.len(), 2);
        assert!(recs.iter().all(|r| r.get("note").map(String::as_str) == Some("あとで")));
        let mut w = Vec::new();
        assert_eq!(c.read_plan("pa", &mut w).unwrap().placements[0].time, 18.0);
        assert_eq!(c.read_plan("pb", &mut w).unwrap().placements[0].time, 19.5, "ほかのプランはそのまま");
        assert_eq!(c.plans().iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["1層（改）", "2層"]);
    }

    #[test]
    fn meta_values() {
        let mut c = Canon::default();
        assert!(!c.exists());
        c.set_meta("schema", "1");
        c.set_meta("revision", "4");
        c.set_meta("revision", "5");
        assert!(c.exists());
        assert_eq!((c.schema(), c.revision()), (1, 5));
    }

    #[test]
    fn reads_grid_with_blank_rows_and_reordered_columns() {
        use serde_json::json;
        let grid = vec![
            vec![json!("time"), json!("id"), json!("plan"), json!("member"), json!("skill")],
            vec![json!(19.5), json!("p1"), json!("pa"), json!("m1"), json!("rampart")],
            vec![],
        ];
        let tab = RawTab::from_grid(&grid);
        assert_eq!(tab.rows.len(), 1);
        let mut c = Canon::default();
        c.tabs.insert(PLACEMENTS.into(), tab);
        c.tabs.insert(PLANS.into(), RawTab { headers: vec!["id".into()], rows: vec![vec!["pa".into()]] });
        let mut w = Vec::new();
        let p = c.read_plan("pa", &mut w).unwrap();
        assert_eq!(p.placements[0].skill_id, "rampart");
        assert_eq!(p.placements[0].time, 19.5);
    }

    #[test]
    fn schedule_round_trip_keeps_unknown_columns() {
        use raid_room_core::{Attend, Schedule};
        let mut s = Schedule::default();
        let a = s.add("2027-01-08", "21:00", "24:00", "");
        s.set_reply(&a, "MT", Some(Attend::Yes));
        s.get_mut(&a).unwrap().replies.get_mut("MT").unwrap().note = "遅れる".into();
        let mut c = Canon::default();
        c.write_schedule(&s);
        // 新しい版のアプリが足した列
        let mut tab = c.tab(SCHEDULE);
        tab.headers.push("place".into());
        tab.rows[0].push("ゲーム内".into());
        c.tabs.insert(SCHEDULE.into(), tab);
        let mut w = Vec::new();
        let back = c.read_schedule(&mut w);
        assert!(w.is_empty());
        assert_eq!(back, s);
        c.write_schedule(&back);
        assert_eq!(c.tab(SCHEDULE).records()[0].get("place").map(String::as_str), Some("ゲーム内"));
    }
}
