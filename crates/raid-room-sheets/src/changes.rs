//! 同期の前後を比べて、変わったものを1つずつ並べる（docs/specs/sheet-sync.md の 5.13）。
//!
//! なぜ変わったか（どの編集を、どう取り込んだか）は見ない。前と後だけを比べるので、想定していない動きも必ず出る。
//! 項目を足したときも、ここに名前を足さなくても「そのほか」として出る。
//! 出さないのは、見た目に表れない ID と、別の行で分かるもの（攻撃と一緒に動いた軽減など。件数を添える）だけ。

use std::collections::{BTreeSet, HashMap};

use raid_room_core::schedule::day_label;
use raid_room_core::{Attend, BossEvent, Comment, CommentTarget, Person, Placement, Plan, Schedule, Session, SkillBook, format_time};
use serde_json::Value;

use crate::merge::field_label;
use crate::schedule_view::reply_text;

/// 変わったもの1つ。「`what` `subject` `from` → `to`（`detail`）」と読む
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Change {
    /// 何が起きたか（「追加」「移動」「時刻」など）
    pub what: String,
    /// 使う人・答えた人。`subject` の前に付く
    pub owner: String,
    pub subject: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub detail: String,
    /// スキルの ID（アイコンを出すため）
    pub skill: Option<String>,
    /// 関わる人の名前（「自分に関わるもの」を先に出すため）
    pub who: Vec<String>,
}

impl Change {
    fn new(what: &str, subject: impl Into<String>) -> Self {
        Self { what: what.into(), subject: subject.into(), ..Default::default() }
    }

    fn values(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        (self.from, self.to) = (Some(from.into()), Some(to.into()));
        self
    }

    fn detail(mut self, text: impl Into<String>) -> Self {
        self.detail = text.into();
        self
    }

    fn who(mut self, names: impl IntoIterator<Item = String>) -> Self {
        self.who.extend(names);
        self
    }

    /// 1行の文（テストと、画面の外で使う）
    pub fn text(&self) -> String {
        let value = match (&self.from, &self.to) {
            (Some(a), Some(b)) => format!("{a} → {b}"),
            (a, b) => a.clone().or_else(|| b.clone()).unwrap_or_default(),
        };
        let parts = [&self.what, &self.owner, &self.subject, &value, &self.detail];
        parts.into_iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ")
    }
}

const ADDED: &str = "追加";
const REMOVED: &str = "削除";
const MOVED: &str = "移動";
/// 変わっても出さない項目: 見た目に表れない ID と、ログから取り込んだときの値の控え（人が書いたものではない）、ジョブを変えて外れたスキル
const SILENT: [&str; 3] = ["id", "logged", "parked"];
/// 時刻を同じとみなす幅
const EPS: f32 = 0.05;

fn same_time(a: f32, b: f32) -> bool {
    (a - b).abs() < EPS
}

fn or_none(s: &str) -> String {
    if s.is_empty() { "なし".into() } else { s.into() }
}

/// 「軽減 2件・メモ 1件」。どちらもなければ空
fn count(list: &[(&str, usize)]) -> String {
    list.iter().filter(|(_, n)| *n > 0).map(|(what, n)| format!("{what} {n}件")).collect::<Vec<_>>().join("・")
}

/// 軽減表の前と後を比べる
pub fn plan_changes(before: &Plan, after: &Plan, book: &SkillBook) -> Vec<Change> {
    let before = &with_ids_of(before, after);
    let cx = Diff { before, after, book };
    let mut out = cx.plan();
    out.extend(cx.members());
    out.extend(cx.phases());
    let (placements, along) = cx.placements();
    out.extend(cx.events(&along));
    out.extend(placements);
    out.extend(cx.comments());
    out
}

/// `a` にだけある ID を、`b` にだけある、同じ中身（`key`）のものの ID にする対応
fn same_items(a: Vec<(String, String)>, b: Vec<(String, String)>) -> HashMap<String, String> {
    let only = |x: &[(String, String)], y: &[(String, String)]| -> Vec<(String, String)> {
        x.iter().filter(|(id, _)| y.iter().all(|o| o.0 != *id)).cloned().collect()
    };
    let (gone, mut new) = (only(&a, &b), only(&b, &a));
    let mut ids = HashMap::new();
    for (id, key) in gone {
        if let Some(i) = new.iter().position(|x| x.1 == key) {
            ids.insert(id, new.remove(i).0);
        }
    }
    ids
}

/// 同じ中身なのに ID だけが付け直されたもの（取り込み直した攻撃など）を「消えて足された」と読まないように、`after` の ID にそろえる。
/// 軽減は、同じ人の同じスキルなら、チェックを別の行に付け替えたもの（消して足した）も「動いた」と読む
fn with_ids_of(before: &Plan, after: &Plan) -> Plan {
    let at = |t: f32, name: &str| format!("{} {name}", format_time(t));
    let members = |p: &Plan| p.members.iter().map(|m| (m.id.clone(), m.name.clone())).collect();
    let events = |p: &Plan| p.events.iter().map(|e| (e.id.clone(), at(e.time, &e.name))).collect();
    let phases = |p: &Plan| p.phases.iter().map(|x| (x.id.clone(), at(x.start, &x.name))).collect();
    let members = same_items(members(before), members(after));
    let events = same_items(events(before), events(after));
    let phases = same_items(phases(before), phases(after));
    let to = |ids: &HashMap<String, String>, id: &mut String| {
        if let Some(new) = ids.get(id) {
            id.clone_from(new);
        }
    };
    let mut out = before.clone();
    out.members.iter_mut().for_each(|m| to(&members, &mut m.id));
    out.phases.iter_mut().for_each(|p| to(&phases, &mut p.id));
    for e in &mut out.events {
        to(&events, &mut e.id);
        e.takers.iter_mut().for_each(|t| to(&members, t));
    }
    for p in &mut out.placements {
        to(&members, &mut p.member_id);
        p.target.iter_mut().for_each(|t| to(&members, t));
        p.event.iter_mut().for_each(|e| to(&events, e));
    }
    let placements = moved_checks(&out, after);
    out.placements.iter_mut().for_each(|p| to(&placements, &mut p.id));
    for c in &mut out.comments {
        match &mut c.target {
            CommentTarget::Event(id) => to(&events, id),
            CommentTarget::Placement(id) => to(&placements, id),
            CommentTarget::Member { member, .. } => to(&members, member),
            CommentTarget::Time(_) | CommentTarget::Plan => {}
        }
    }
    let comments = |p: &Plan| p.comments.iter().map(|c| (c.id.clone(), format!("{:?} {}", c.target, c.line()))).collect();
    let comments = same_items(comments(&out), comments(after));
    for c in &mut out.comments {
        to(&comments, &mut c.id);
        c.reply_to.iter_mut().for_each(|r| to(&comments, r));
    }
    out
}

/// 消えた軽減と足された軽減のうち、同じ人の同じスキルを、時刻の近いものどうしで組にする（消えた ID → 足された ID）
fn moved_checks(before: &Plan, after: &Plan) -> HashMap<String, String> {
    let gone: Vec<&Placement> = before.placements.iter().filter(|p| after.placement(&p.id).is_none()).collect();
    let new: Vec<&Placement> = after.placements.iter().filter(|p| before.placement(&p.id).is_none()).collect();
    let mut pairs: Vec<(f32, &str, &str)> = Vec::new();
    for g in &gone {
        for n in new.iter().filter(|n| (&n.member_id, &n.skill_id) == (&g.member_id, &g.skill_id)) {
            pairs.push(((g.time - n.time).abs(), &g.id, &n.id));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ids: HashMap<String, String> = HashMap::new();
    for (_, g, n) in pairs {
        if !ids.contains_key(g) && ids.values().all(|x| x != n) {
            ids.insert(g.into(), n.into());
        }
    }
    ids
}

/// 攻撃の動き・消えたことに連れて変わった軽減の、使う人（攻撃の行に件数で出す）
#[derive(Default)]
struct Along {
    moved: Vec<String>,
    unlinked: Vec<String>,
}

struct Diff<'a> {
    before: &'a Plan,
    after: &'a Plan,
    book: &'a SkillBook,
}

impl Diff<'_> {
    fn name(&self, member: &str) -> String {
        self.after.member(member).or_else(|| self.before.member(member)).map_or_else(String::new, |m| m.name.clone())
    }

    /// 枠の人の、前と後の名前
    fn names(&self, member: &str) -> Vec<String> {
        [self.before, self.after].iter().filter_map(|p| p.member(member)).map(|m| m.name.clone()).collect()
    }

    fn skill(&self, id: &str) -> String {
        self.book.get(id).map_or(id, |s| s.name.as_str()).to_string()
    }

    /// 名前を付けて出していない項目が違えば、項目ごとに1行（足したばかりの項目も、黙って変わらないように）
    fn rest(&self, before: Value, after: Value, told: &[&str], base: &Change) -> Vec<Change> {
        let (Value::Object(b), Value::Object(a)) = (before, after) else { return Vec::new() };
        let keys: BTreeSet<&String> = b.keys().chain(a.keys()).collect();
        let differs = |k: &str| b.get(k).unwrap_or(&Value::Null) != a.get(k).unwrap_or(&Value::Null);
        let fields = keys.into_iter().filter(|k| !told.contains(&k.as_str()) && !SILENT.contains(&k.as_str()) && differs(k));
        fields
            .map(|k| {
                let label = field_label(k);
                Change { what: if label == k { "そのほか" } else { label }.into(), ..base.clone() }
            })
            .collect()
    }

    fn plan(&self) -> Vec<Change> {
        let (b, a) = (self.before, self.after);
        let mut out = Vec::new();
        if b.title != a.title {
            out.push(Change::new("名前", "軽減表").values(&b.title, &a.title));
        }
        if b.game_version != a.game_version {
            out.push(Change::new("パッチ", "").values(or_none(&b.game_version), or_none(&a.game_version)));
        }
        let skills: BTreeSet<&String> = b.barriers.keys().chain(a.barriers.keys()).collect();
        for id in skills {
            let show = |p: &Plan| p.barriers.get(id).map_or("なし".to_string(), |v| raid_room_core::group_digits(u64::from(*v)));
            if show(b) != show(a) {
                out.push(Change::new("バリア", self.skill(id)).values(show(b), show(a)));
            }
        }
        let told = ["title", "game_version", "barriers", "members", "phases", "events", "placements", "comments", "next_id"];
        out.extend(self.rest(json(b), json(a), &told, &Change::new("", "軽減表")));
        out
    }

    fn members(&self) -> Vec<Change> {
        let mut out = Vec::new();
        for m in &self.before.members {
            let Some(now) = self.after.member(&m.id) else {
                let theirs = |p: &&Placement| p.member_id == m.id;
                let lost = self.before.placements.iter().filter(theirs).count();
                let memos = self.before.comments.iter().filter(|c| !c.is_removed() && self.gone_with(c) == Some(m.id.as_str())).count();
                let row = Change::new(REMOVED, &m.name).detail(count(&[("軽減", lost), ("メモ", memos)]));
                out.push(row.who([m.name.clone()]));
                continue;
            };
            let row = |what: &str| Change::new(what, &now.name).who(self.names(&m.id));
            if (&m.job, m.slot_role) != (&now.job, now.slot_role) {
                let lost = self.before.placements.iter().filter(|p| self.lost_by_job(p)).filter(|p| p.member_id == m.id).count();
                let detail = if lost > 0 { format!("使えない軽減 {lost}件は外れた") } else { String::new() };
                out.push(Change { subject: String::new(), ..row("ジョブ") }.values(m.job_label(), now.job_label()).detail(detail));
            }
            out.extend(self.rest(json(m), json(now), &["name", "job", "slot_role"], &row("")));
        }
        for m in self.after.members.iter().filter(|m| self.before.member(&m.id).is_none()) {
            out.push(Change::new(ADDED, &m.name).who([m.name.clone()]));
        }
        let order = |p: &Plan, other: &Plan| -> Vec<String> {
            p.members.iter().map(|m| m.id.clone()).filter(|id| other.member(id).is_some()).collect()
        };
        if order(self.before, self.after) != order(self.after, self.before) {
            out.push(Change::new("並び順", "列"));
        }
        out
    }

    /// ジョブが変わって使えなくなり、外れた軽減か
    fn lost_by_job(&self, p: &Placement) -> bool {
        let Some((was, now)) = self.before.member(&p.member_id).zip(self.after.member(&p.member_id)) else { return false };
        self.after.placement(&p.id).is_none()
            && (&was.job, was.slot_role) != (&now.job, now.slot_role)
            && !self.book.for_member(now).iter().any(|s| s.id == p.skill_id)
    }

    fn phases(&self) -> Vec<Change> {
        let mut out = Vec::new();
        let place = |p: &raid_room_core::Phase| format!("フェーズ「{}」", p.name);
        for p in &self.before.phases {
            let Some(now) = self.after.phases.iter().find(|x| x.id == p.id) else {
                out.push(Change::new(REMOVED, place(p)).detail(format_time(p.start)));
                continue;
            };
            if p.name != now.name {
                out.push(Change::new("名前", "フェーズ").values(&p.name, &now.name));
            }
            if !same_time(p.start, now.start) {
                out.push(Change::new("時刻", place(now)).values(format_time(p.start), format_time(now.start)));
            }
            out.extend(self.rest(json(p), json(now), &["name", "start"], &Change::new("", place(now))));
        }
        let new = self.after.phases.iter().filter(|p| self.before.phases.iter().all(|x| x.id != p.id));
        out.extend(new.map(|p| Change::new(ADDED, place(p)).detail(format_time(p.start))));
        out
    }

    fn events(&self, along: &HashMap<String, Along>) -> Vec<Change> {
        let mut out = Vec::new();
        let none = Along::default();
        let people = |names: &[String]| names.iter().collect::<BTreeSet<_>>().into_iter().cloned().collect::<Vec<_>>().join("・");
        let kind = |e: &BossEvent| match (e.raidwide, e.tankbuster) {
            (true, true) => "全体・T強",
            (true, false) => "全体",
            (false, true) => "T強",
            (false, false) => "なし",
        };
        for e in &self.before.events {
            let with = along.get(&e.id).unwrap_or(&none);
            let takers = |p: &Plan| -> Vec<String> {
                p.event(&e.id).into_iter().flat_map(|e| &e.takers).filter_map(|t| p.member(t)).map(|m| m.name.clone()).collect()
            };
            let (was, is) = (takers(self.before), takers(self.after));
            // 決めていないT強は、受けることになるタンク
            let hit = |p: &Plan| -> Vec<String> {
                let to = p.event(&e.id).filter(|e| e.tankbuster).and_then(|e| p.takers(e));
                to.into_iter().flatten().map(|m| m.name.clone()).collect()
            };
            let hit = [hit(self.before), hit(self.after)].concat();
            let who = || was.iter().chain(&is).chain(&hit).cloned();
            let Some(now) = self.after.event(&e.id) else {
                let on_it = |c: &&Comment| !c.is_removed() && self.gone_with(c) == Some(e.id.as_str());
                let memos = self.before.comments.iter().filter(on_it).count() + usize::from(!e.memo.is_empty());
                let left = if with.unlinked.is_empty() { String::new() } else { format!("軽減 {}件は残る", with.unlinked.len()) };
                let detail = [count(&[("メモ", memos)]), left].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("・");
                out.push(Change::new(REMOVED, event_place(e)).detail(detail).who(who().chain(with.unlinked.iter().cloned())));
                continue;
            };
            let row = |what: &str| Change::new(what, event_place(now)).who(who());
            if !same_time(e.time, now.time) {
                let with_it = if with.moved.is_empty() { String::new() } else { format!("{} の軽減も一緒に", people(&with.moved)) };
                let row = Change { subject: event_name(now), ..row("時刻") }.values(format_time(e.time), format_time(now.time));
                out.push(row.detail(with_it).who(with.moved.iter().cloned()));
            }
            if e.name != now.name {
                out.push(
                    Change { subject: String::new(), ..row("名前") }.values(event_name(e), event_name(now)).detail(format_time(now.time)),
                );
            }
            if e.damage_type != now.damage_type {
                out.push(row("種類").values(e.damage_type.label(), now.damage_type.label()));
            }
            if kind(e) != kind(now) {
                out.push(row("区分").values(kind(e), kind(now)));
            }
            if e.autos != now.autos {
                let span = |e: &BossEvent| e.label().strip_prefix(&e.name).unwrap_or_default().trim_matches(['（', '）']).to_string();
                out.push(row("長さと回数").values(or_none(&span(e)), or_none(&span(now))));
            }
            if e.takers != now.takers {
                let list = |names: &[String]| if names.is_empty() { "未定".to_string() } else { names.join("・") };
                out.push(row("受ける人").values(list(&was), list(&is)));
            }
            if e.memo != now.memo {
                out.push(row("メモ").values(or_none(&e.memo), or_none(&now.memo)));
            }
            let log = |e: &BossEvent| (e.hits, e.max_damage, e.party_damage, e.tank_damage);
            if log(e) != log(now) {
                out.push(row("ダメージ").detail("ログの値"));
            }
            let told = [
                "time",
                "name",
                "damage_type",
                "raidwide",
                "tankbuster",
                "takers",
                "autos",
                "memo",
                "hits",
                "max_damage",
                "party_damage",
                "tank_damage",
            ];
            out.extend(self.rest(json(e), json(now), &told, &row("")));
        }
        for e in self.after.events.iter().filter(|e| self.before.event(&e.id).is_none()) {
            let to = e.takers.iter().map(|t| self.name(t));
            out.push(Change::new(ADDED, event_place(e)).who(to));
        }
        out
    }

    /// 軽減の行と、攻撃に連れて変わっただけの軽減（攻撃の ID → 使う人）
    fn placements(&self) -> (Vec<Change>, HashMap<String, Along>) {
        let mut out: Vec<(f32, Change)> = Vec::new();
        let mut along: HashMap<String, Along> = HashMap::new();
        let place = |plan: &Plan, p: &Placement| match p.event.as_deref().and_then(|e| plan.event(e)) {
            Some(e) => event_place(e),
            None => format_time(p.time),
        };
        let row = |what: &str, p: &Placement| Change {
            owner: self.name(&p.member_id),
            skill: Some(p.skill_id.clone()),
            who: std::iter::once(&p.member_id).chain(&p.target).flat_map(|m| self.names(m)).collect(),
            ..Change::new(what, self.skill(&p.skill_id))
        };
        for p in &self.before.placements {
            let Some(now) = self.after.placement(&p.id) else {
                // 枠・ジョブごとなくなったものは、メンバーの行に件数で出す
                if self.after.member(&p.member_id).is_some() && !self.lost_by_job(p) {
                    out.push((p.time, Change { from: Some(place(self.before, p)), ..row(REMOVED, p) }));
                }
                continue;
            };
            let mut push = |c: Change| out.push((now.time, c));
            let old = p.event.as_deref().and_then(|e| self.before.event(e));
            let new = now.event.as_deref().and_then(|e| self.after.event(e));
            let stayed = same_time(p.time, now.time);
            match (old, new) {
                (Some(o), Some(n)) if o.id == n.id => {
                    let with_it = same_time(raid_room_core::shifted(p.time, o.time, n.time), now.time);
                    if with_it && !stayed {
                        along.entry(o.id.clone()).or_default().moved.push(self.name(&p.member_id));
                    } else if !with_it && stayed {
                        // 攻撃だけが動いて、軽減が残った
                        push(Change { to: Some(format!("{} のまま", format_time(now.time))), ..row("時刻", now) }.detail(event_place(n)));
                    } else if !with_it {
                        push(row(MOVED, now).values(format!("{} {}", event_name(o), format_time(p.time)), format_time(now.time)));
                    }
                }
                (Some(o), None) if stayed && self.after.event(&o.id).is_none() => {
                    along.entry(o.id.clone()).or_default().unlinked.push(self.name(&p.member_id));
                }
                _ if stayed && old.map(|e| &e.id) != new.map(|e| &e.id) => {
                    let link = |e: Option<&BossEvent>| e.map_or("なし".to_string(), event_place);
                    push(row(field_label("event"), now).values(link(old), link(new)));
                }
                _ if !stayed => push(row(MOVED, now).values(place(self.before, p), place(self.after, now))),
                _ => {}
            }
            if p.member_id != now.member_id {
                push(row("使う人", now).values(self.name(&p.member_id), self.name(&now.member_id)).who(self.names(&p.member_id)));
            }
            if p.skill_id != now.skill_id {
                push(row("スキル", now).values(self.skill(&p.skill_id), self.skill(&now.skill_id)).detail(place(self.after, now)));
            }
            if p.target != now.target {
                // 自分に使えないスキルは、選んでいなければ相方のタンクに効く
                let aim = |plan: &Plan, p: &Placement| match (&p.target, self.book.get(&p.skill_id)) {
                    (Some(t), _) => self.name(t),
                    (None, Some(s)) if s.others_only => plan.aimed_at(p, s).map_or("なし".to_string(), |t| self.name(t)),
                    _ => "自分".to_string(),
                };
                let aimed = [&p.target, &now.target].into_iter().flatten().flat_map(|t| self.names(t));
                push(row("対象", now).values(aim(self.before, p), aim(self.after, now)).detail(place(self.after, now)).who(aimed));
            }
            for c in self.rest(json(p), json(now), &["time", "event", "member_id", "skill_id", "target"], &row("", now)) {
                push(c);
            }
        }
        for p in self.after.placements.iter().filter(|p| self.before.placement(&p.id).is_none()) {
            let aim = p.target.as_ref().filter(|t| **t != p.member_id).map_or_else(String::new, |t| format!("対象 {}", self.name(t)));
            out.push((p.time, Change { to: Some(place(self.after, p)), ..row(ADDED, p) }.detail(aim)));
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        (out.into_iter().map(|x| x.1).collect(), along)
    }

    /// 付いていたものごと消えたコメントなら、消えたもの（枠か攻撃）の ID。その行に件数で出す
    fn gone_with<'c>(&'c self, c: &'c Comment) -> Option<&'c str> {
        if self.after.comments.iter().any(|x| x.id == c.id) {
            return None;
        }
        let member = |id: &'c str| self.after.member(id).is_none().then_some(id);
        match &c.target {
            CommentTarget::Event(id) => self.after.event(id).is_none().then_some(id.as_str()),
            CommentTarget::Member { member: id, .. } => member(id),
            CommentTarget::Placement(id) => member(&self.before.placement(id)?.member_id),
            CommentTarget::Time(_) | CommentTarget::Plan => None,
        }
    }

    fn comments(&self) -> Vec<Change> {
        let place = |plan: &Plan, c: &Comment| match &c.target {
            CommentTarget::Event(id) => plan.event(id).map(event_place).unwrap_or_default(),
            CommentTarget::Placement(id) => plan
                .placement(id)
                .map(|p| format!("{} {} {}", self.name(&p.member_id), self.skill(&p.skill_id), format_time(p.time)))
                .unwrap_or_default(),
            CommentTarget::Member { member, time } => format!("{} {}", self.name(member), format_time(*time)),
            CommentTarget::Time(t) => format_time(*t),
            CommentTarget::Plan => "全体".into(),
        };
        // 宛てられた人と、返信なら元のコメントを書いた人
        let who = |plan: &Plan, c: &Comment| -> Vec<String> {
            let to = match &c.target {
                CommentTarget::Placement(id) => plan.placement(id).map(|p| p.member_id.as_str()),
                CommentTarget::Member { member, .. } => Some(member.as_str()),
                _ => None,
            };
            let parent = c.reply_to.as_ref().and_then(|r| plan.comments.iter().find(|x| x.id == *r)).map(|x| x.author.clone());
            to.map(|m| self.names(m)).unwrap_or_default().into_iter().chain(parent).collect()
        };
        let named = |c: &Comment| format!("{}「{}」", if c.reply_to.is_some() { "返信" } else { "メモ" }, c.line());
        let mut out = Vec::new();
        for c in self.before.comments.iter().filter(|c| !c.is_removed()) {
            let gone = Change::new(REMOVED, named(c)).detail(place(self.before, c)).who(who(self.before, c));
            let Some(now) = self.after.comments.iter().find(|x| x.id == c.id) else {
                if self.gone_with(c).is_none() {
                    out.push(gone);
                }
                continue;
            };
            if now.is_removed() {
                out.push(gone);
                continue;
            }
            let row = |what: &str| Change::new(what, named(now)).who(who(self.after, now));
            if c.body != now.body {
                let row = Change { subject: String::new(), ..row("メモ") }.values(&c.body, &now.body);
                out.push(row.detail(place(self.after, now)));
            }
            if c.author != now.author {
                out.push(row("書いた人").values(or_none(&c.author), or_none(&now.author)));
            }
            if c.target != now.target {
                let (from, to) = (place(self.before, c), place(self.after, now));
                out.push(row(MOVED).values(from, to));
            }
            if c.resolved != now.resolved {
                out.push(row(if now.resolved { "解決済み" } else { "未解決に戻した" }));
            }
            out.extend(self.rest(json(c), json(now), &["body", "author", "target", "resolved"], &row("")));
        }
        let there = |c: &&Comment| self.before.comments.iter().all(|x| x.id != c.id || x.is_removed());
        for c in self.after.comments.iter().filter(|c| !c.is_removed()).filter(there) {
            out.push(Change::new(ADDED, named(c)).detail(place(self.after, c)).who(who(self.after, c)));
        }
        out
    }
}

fn json(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap_or_default()
}

fn event_name(e: &BossEvent) -> String {
    if e.name.is_empty() { "（名前なし）".into() } else { e.name.clone() }
}

/// 「大技 1:45」
fn event_place(e: &BossEvent) -> String {
    format!("{} {}", event_name(e), format_time(e.time))
}

/// 日程の前と後を比べる
pub fn schedule_changes(before: &Schedule, after: &Schedule) -> Vec<Change> {
    let key = |s: &Schedule| s.sessions.iter().map(|x| (x.id.clone(), format!("{} {}", x.date, x.start))).collect();
    let ids = same_items(key(before), key(after));
    let id_of = |s: &Session| ids.get(&s.id).unwrap_or(&s.id).clone();
    // 日付のコピーで写った答えにも気づけるように、だれの答えが入っているかまで出す
    let inside = |s: &Session| {
        let mut parts: Vec<String> = Vec::new();
        for mark in [Attend::Yes, Attend::Maybe, Attend::No] {
            let names: Vec<&str> = s.replies.iter().filter(|(_, r)| r.status == mark).map(|(n, _)| n.as_str()).collect();
            if !names.is_empty() {
                parts.push(format!("{} {}", mark.mark(), names.join("・")));
            }
        }
        if !s.memo.is_empty() {
            parts.push(format!("「{}」", s.memo));
        }
        parts.join("  ")
    };
    let whole = |what: &str, s: &Session| Change::new(what, s.label()).detail(inside(s)).who(s.replies.keys().cloned());
    let mut out = Vec::new();
    for s in &before.sessions {
        let Some(now) = after.get(&id_of(s)) else {
            out.push(whole(REMOVED, s));
            continue;
        };
        if s.label() != now.label() || (&s.date, &s.start, &s.end) != (&now.date, &now.start, &now.end) {
            let day = day_label(&now.date);
            let time = |s: &Session| or_none(s.label().trim_start_matches(day.as_str()).trim());
            out.push(match s.date == now.date {
                true => Change::new("日時", day.as_str()).values(time(s), time(now)),
                false => Change::new("日時", "").values(s.label(), now.label()),
            });
        }
        if s.memo != now.memo {
            out.push(Change::new("メモ", now.label()).values(or_none(&s.memo), or_none(&now.memo)));
        }
        let names: BTreeSet<&String> = s.replies.keys().chain(now.replies.keys()).collect();
        for name in names {
            let show = |s: &Session| s.replies.get(name).map_or("未回答".to_string(), reply_text);
            if show(s) != show(now) {
                let row = Change::new("出欠", now.label()).values(show(s), show(now)).who([name.clone()]);
                out.push(Change { owner: name.clone(), ..row });
            }
        }
    }
    let known: BTreeSet<String> = before.sessions.iter().map(id_of).collect();
    out.extend(after.sessions.iter().filter(|s| !known.contains(&s.id)).map(|s| whole(ADDED, s)));
    out
}

/// 部屋のメンバーの前と後を比べる
pub fn people_changes(before: &[Person], after: &[Person]) -> Vec<Change> {
    let find = |list: &[Person], p: &Person| {
        list.iter().find(|x| if p.id.is_empty() || x.id.is_empty() { x.name == p.name } else { x.id == p.id }).cloned()
    };
    let jobs = |p: &Person| p.jobs().cloned().collect::<Vec<_>>().join("・");
    let mut out = Vec::new();
    for p in before {
        let Some(now) = find(after, p) else {
            out.push(Change::new(REMOVED, &p.name).who([p.name.clone()]));
            continue;
        };
        let who = || [p.name.clone(), now.name.clone()];
        if p.name != now.name {
            out.push(Change::new("名前", "").values(&p.name, &now.name).who(who()));
        }
        if jobs(p) != jobs(&now) {
            out.push(Change::new("ジョブ", &now.name).values(or_none(&jobs(p)), or_none(&jobs(&now))).who(who()));
        }
    }
    for p in after.iter().filter(|p| find(before, p).is_none()) {
        out.push(Change::new(ADDED, &p.name).detail(jobs(p)).who([p.name.clone()]));
    }
    out
}

#[cfg(test)]
mod tests;
