//! 3者の合わせ（docs/specs/sheet-sync.md の 5.3）。
//!
//! 前回の同期の控え（base）・アプリの今（local）・シートの正本に人の編集を当てたもの（remote）を、
//! 1件ずつ（ID で）、項目ごとに合わせる。両方が同じ項目を違う値に変えたときだけ「ぶつかり」にする。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use raid_room_core::{CommentTarget, Member, Placement, Plan, SkillBook, format_time, shifted};
use serde::Deserialize as _;
use serde_json::{Map, Value};

/// ぶつかりをどちらにするか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Local,
    Remote,
}

/// ぶつかり（両方が同じ項目を違う値に変えた）
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// 選んだ結果を渡すときの鍵（種類:ID:項目:両方の値）。値も入れるので、選んだあとにどちらかの値が変わると、
    /// 別のぶつかりとして聞き直す（見ていない値を、前の選択で消さないように）
    pub key: String,
    /// 何がぶつかったか（例: 「コメント『散開』の内容」）
    pub label: String,
    pub local: String,
    pub remote: String,
}

impl Conflict {
    /// 日程のぶつかりか（そうでなければ軽減表）
    pub fn in_schedule(&self) -> bool {
        ["schedule:", "replies:"].iter().any(|k| self.key.starts_with(k))
    }
}

/// 合わせた結果の、知らせること（片方が消し、もう片方が直したので残した、など）
#[derive(Debug, Default, Clone, PartialEq)]
pub struct MergeNotes(Vec<Note>);

#[derive(Debug, Clone, PartialEq)]
enum Note {
    /// 相手が消したが、手元で直していたので残した（何を）
    KeptLocal(String),
    /// 手元で消したが、相手が直していたので残した（何を）
    KeptRemote(String),
    /// そのほか
    Other(String),
}

impl MergeNotes {
    /// 起きたこと（1行目）と、その中身（メモなど。1行に1件）を知らせる
    fn tell(&mut self, head: String, details: impl IntoIterator<Item = String>) {
        self.0.push(Note::Other(std::iter::once(head).chain(details).collect::<Vec<_>>().join("\n")));
    }

    /// 片方が消したものを、もう片方が直していたので残したか
    pub(crate) fn kept(&self) -> bool {
        self.0.iter().any(|n| matches!(n, Note::KeptLocal(_) | Note::KeptRemote(_)))
    }

    /// 知らせる文（1行目が起きたこと、2行目からがその中身）。`local` と `remote` は、手元と相手の呼び方（「アプリ」と「シート」など）
    pub fn texts(self, local: &str, remote: &str) -> impl Iterator<Item = String> {
        self.0.into_iter().map(move |n| match n {
            Note::KeptLocal(what) => format!("{what}（{remote}で消されましたが、{local}で直していたので残しました）"),
            Note::KeptRemote(what) => format!("{what}（{local}で消しましたが、{remote}で直されていたので残しました）"),
            Note::Other(text) => text,
        })
    }
}

pub(crate) const KINDS: [&str; 5] = ["members", "phases", "events", "placements", "comments"];

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "members" => "列",
        "phases" => "フェーズ",
        "events" => "攻撃",
        "placements" => "スキル",
        "comments" => "コメント",
        "barriers" => "バリアの量",
        _ => "プラン",
    }
}

pub(crate) fn field_label(field: &str) -> &str {
    match field {
        "name" => "名前",
        "job" => "ジョブ",
        "slot_role" => "ロール",
        "time" => "時刻",
        "start" => "開始",
        "body" => "内容",
        "author" => "書いた人",
        "target" => "対象",
        "damage_type" => "種類",
        "raidwide" => "全体",
        "tankbuster" => "T強",
        "takers" => "受ける人",
        "autos" => "長さと回数",
        "memo" => "メモ",
        "title" => "タイトル",
        "reply_to" => "返信先",
        "resolved" => "解決済み",
        "max_hp" => "最大 HP",
        "member_id" => "メンバー",
        "skill_id" => "スキル",
        "event" => "タイミングを合わせる攻撃",
        "game_version" => "パッチ",
        "date" => "日付",
        "end" => "終了",
        "answer" => "答え",
        f => f,
    }
}

/// 種類ごとの、ID → 項目（`plan` は JSON にしたプラン）
pub(crate) fn items(plan: &Value, kind: &str) -> Vec<(String, Map<String, Value>)> {
    let item = |x: &Value| {
        let mut item = x.as_object()?.clone();
        if kind == "members" {
            // 呼び名はジョブと並びから決まるので、合わせたあとに付け直す
            item.remove("name");
        }
        Some((x["id"].as_str()?.to_string(), item))
    };
    plan[kind].as_array().into_iter().flatten().filter_map(item).collect()
}

/// 人に見せる値
fn show(field: &str, v: Option<&Value>, names: &HashMap<String, String>) -> String {
    match v {
        Some(Value::Array(ids)) if field == "takers" => {
            ids.iter().filter_map(Value::as_str).map(|id| names.get(id).map_or(id, String::as_str)).collect::<Vec<_>>().join("・")
        }
        None | Some(Value::Null) => "（なし）".into(),
        Some(Value::Number(n)) if field == "time" || field == "start" => n.as_f64().map(|t| format_time(t as f32)).unwrap_or_default(),
        Some(v) if field == "autos" => {
            let shown = |a: raid_room_core::Autos| format!("{:.0}秒・{}回", a.secs, a.count);
            serde_json::from_value(v.clone()).map(shown).unwrap_or_default()
        }
        Some(v) if field == "answer" => {
            serde_json::from_value::<raid_room_core::Reply>(v.clone()).map(|r| crate::schedule_view::reply_text(&r)).unwrap_or_default()
        }
        Some(Value::String(id)) if field == "event" => names.get(id).unwrap_or(id).clone(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => (if *b { "はい" } else { "いいえ" }).into(),
        Some(v) => v.to_string(),
    }
}

/// ぶつかりの説明に使う、その件の名前
fn describe(kind: &str, item: &Map<String, Value>, plan: &Plan, book: &SkillBook) -> String {
    let s = |k: &str| item.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    match kind {
        "members" => plan.member(&s("id")).map(|m| format!("「{}」の列", m.name)).unwrap_or_default(),
        "phases" | "events" => format!("{}「{}」", kind_label(kind), s("name")),
        "placements" => {
            let who = plan.member(&s("member_id")).map(|m| m.name.clone()).unwrap_or_default();
            let skill = book.get(&s("skill_id")).map(|k| k.name.clone()).unwrap_or_else(|| s("skill_id"));
            format!("{who} の {skill}")
        }
        "comments" => {
            let body: String = s("body").chars().take(12).collect();
            format!("コメント「{body}」")
        }
        _ => kind_label(kind).to_string(),
    }
}

struct Ctx<'a> {
    /// メンバーと攻撃の ID → 名前（ぶつかりの説明で、ID のまま見せないように）
    names: HashMap<String, String>,
    choices: &'a HashMap<String, Choice>,
    conflicts: Vec<Conflict>,
    notes: MergeNotes,
}

/// ぶつかりの鍵（`Conflict::key`）
fn conflict_key(prefix: &str, field: &str, l: Option<&Value>, r: Option<&Value>) -> String {
    let text = |v: Option<&Value>| v.map(Value::to_string).unwrap_or_default();
    format!("{prefix}:{field}:{}|{}", text(l), text(r))
}

type Item = Map<String, Value>;

impl Ctx<'_> {
    /// 枠を合わせる。ジョブと、ジョブが決まっていないときのロールは、まとめて1つの項目として比べる
    /// （別々に合わせると、違うジョブとロールが混ざる）
    fn merge_seat(&mut self, key: &str, label: &str, b: &Item, l: &Item, r: &Item) -> Item {
        let seat = |m: &Item| Member::deserialize(m).map(|m| m.job_label()).unwrap_or_default();
        let joined = |m: &Item| {
            let mut out = m.clone();
            out.remove("slot_role");
            out.insert("job".into(), Value::from(seat(m)));
            out
        };
        let mut out = self.merge_item(key, label, &joined(b), &joined(l), &joined(r));
        if let Some(from) = [l, r].into_iter().find(|m| out.get("job").and_then(Value::as_str) == Some(&seat(m))) {
            for f in ["job", "slot_role"] {
                match from.get(f) {
                    Some(v) => out.insert(f.into(), v.clone()),
                    None => out.remove(f),
                };
            }
        }
        out
    }

    /// 両方が配置を違う時刻に動かしていたら、一緒に動く攻撃は、選んだ時刻のほうのものにする
    /// （項目ごとに合わせると、離れた攻撃に結び付く。聞くのも時刻だけでよい）
    fn one_link(&self, key: &str, b: &Item, l: &Item, r: &Item) -> (Item, Item) {
        let (mut l, mut r) = (l.clone(), r.clone());
        let time = |x: &Item| x.get("time").cloned();
        if time(&l) != time(&r) && time(&l) != time(b) && time(&r) != time(b) {
            let picked = self.choices.get(&conflict_key(key, "time", l.get("time"), r.get("time")));
            let (from, to) = if picked == Some(&Choice::Remote) { (&r, &mut l) } else { (&l, &mut r) };
            to.insert("event".into(), from.get("event").cloned().unwrap_or(Value::Null));
        }
        (l, r)
    }

    /// 1件を項目ごとに合わせる
    fn merge_item(
        &mut self,
        key_prefix: &str,
        label: &str,
        b: &Map<String, Value>,
        l: &Map<String, Value>,
        r: &Map<String, Value>,
    ) -> Map<String, Value> {
        let fields: BTreeSet<&String> = b.keys().chain(l.keys()).chain(r.keys()).collect();
        let mut out = Map::new();
        for f in fields {
            let (bv, lv, rv) = (b.get(f), l.get(f), r.get(f));
            let v = if lv == rv || rv == bv {
                lv
            } else if lv == bv {
                rv
            } else if f == "logged" {
                // ログの値の控えは人が書いたものではないので、選んでもらわない
                lv
            } else {
                let key = conflict_key(key_prefix, f, lv, rv);
                match self.choices.get(&key) {
                    Some(Choice::Local) => lv,
                    Some(Choice::Remote) => rv,
                    None => {
                        self.conflicts.push(Conflict {
                            key,
                            label: format!("{label}の{}", field_label(f)),
                            local: show(f, lv, &self.names),
                            remote: show(f, rv, &self.names),
                        });
                        lv
                    }
                }
            };
            if let Some(v) = v {
                out.insert(f.clone(), v.clone());
            }
        }
        out
    }
}

/// 3者を合わせる。ぶつかりがあれば、その一覧も返す（選ばれていない項目はアプリの値にしてある）
pub fn merge3(
    base: &Plan,
    local: &Plan,
    remote: &Plan,
    book: &SkillBook,
    choices: &HashMap<String, Choice>,
) -> (Plan, Vec<Conflict>, MergeNotes) {
    let mut names: HashMap<String, String> = HashMap::new();
    for p in [base, remote, local] {
        names.extend(p.members.iter().map(|m| (m.id.clone(), m.name.clone())));
        names.extend(p.events.iter().map(|e| (e.id.clone(), format!("{}（{}）", e.name, format_time(e.time)))));
    }
    // ジョブを変えて外れたスキルも、置いてあるものと同じように1件ずつ合わせ、終わってから外し直す
    let whole = |p: &Plan| {
        let mut p = p.clone();
        p.unpark_all();
        p
    };
    let (given_base, as_placed, given_remote) = (base, local, remote);
    let (base, local, remote) = (&whole(base), &whole(local), &whole(remote));
    let mut cx = Ctx { names, choices, conflicts: Vec::new(), notes: MergeNotes::default() };
    let (mine, theirs) = (keep_contents(base, local, remote), keep_contents(base, remote, local));
    let mut out = serde_json::to_value(remote).unwrap_or(Value::Null);
    let empty = Map::new();
    // メンバーは先に合わせてある。枠ごとなくなるスキルは残らず、使えないジョブになった枠のスキルは外れる（`drop_orphans`）
    let stays = |kind: &str, item: &Map<String, Value>, out: &Value| {
        let s = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or_default();
        kind != "placements" || {
            let members = out["members"].as_array().into_iter().flatten();
            let member = members.filter(|m| m["id"] == s("member_id")).find_map(|m| Member::deserialize(m).ok());
            member.is_some_and(|m| !job_changed(&m, base) || book.for_member(&m).iter().any(|k| k.id == s("skill_id")))
        }
    };
    let json = |p: &Plan| serde_json::to_value(p).unwrap_or(Value::Null);
    let (base_json, mine_json, theirs_json) = (json(base), json(&mine), json(&theirs));
    for kind in KINDS {
        let (mut b, mut l, mut r) = (items(&base_json, kind), items(&mine_json, kind), items(&theirs_json, kind));
        if kind == "placements" {
            // 攻撃は先に合わせてある。結び付いた配置は、攻撃からの差で比べる
            for (list, side) in [(&mut b, base), (&mut l, local), (&mut r, remote)] {
                follow_events(list, side, base, &out);
            }
        }
        let bm: HashMap<&str, &Map<String, Value>> = b.iter().map(|(k, v)| (k.as_str(), v)).collect();
        let lm: HashMap<&str, &Map<String, Value>> = l.iter().map(|(k, v)| (k.as_str(), v)).collect();
        let rm: HashMap<&str, &Map<String, Value>> = r.iter().map(|(k, v)| (k.as_str(), v)).collect();
        // 並び: メンバーはアプリで並べ替えていればアプリの順、そうでなければシートの順。アプリだけにある件はその間に入れる
        let base_order: Vec<&str> = b.iter().map(|(k, _)| k.as_str()).collect();
        let local_order: Vec<&str> = l.iter().map(|(k, _)| k.as_str()).collect();
        let local_reordered = kind == "members" && {
            let common: Vec<&str> = local_order.iter().copied().filter(|k| bm.contains_key(k)).collect();
            let base_common: Vec<&str> = base_order.iter().copied().filter(|k| lm.contains_key(k)).collect();
            common != base_common
        };
        let mut order: Vec<&str> = if local_reordered { local_order.clone() } else { r.iter().map(|(k, _)| k.as_str()).collect() };
        // 足した枠は、アプリで左隣にいた枠の右に（消した枠を戻したときに、元の場所に戻る）
        for (i, k) in local_order.iter().enumerate() {
            if !order.contains(k) {
                let left = local_order[..i].iter().rev().find_map(|x| order.iter().position(|o| o == x));
                order.insert(left.map_or(0, |at| at + 1), k);
            }
        }
        for (k, _) in &r {
            if !order.contains(&k.as_str()) {
                order.push(k);
            }
        }
        let mut merged: Vec<Value> = Vec::new();
        for id in order {
            let (bo, lo, ro) = (bm.get(id).copied(), lm.get(id).copied(), rm.get(id).copied());
            let item = match (bo, lo, ro) {
                (None, Some(l), None) => Some(l.clone()),
                (None, None, Some(r)) => Some(r.clone()),
                (None, Some(l), Some(r)) => {
                    let label = describe(kind, l, local, book);
                    let key = format!("{kind}:{id}");
                    Some(if kind == "members" {
                        cx.merge_seat(&key, &label, &empty, l, r)
                    } else {
                        cx.merge_item(&key, &label, &empty, l, r)
                    })
                }
                (Some(_), None, None) | (None, None, None) => None,
                // シートで消した: アプリで直していなければ消す。直していれば残して知らせる
                (Some(b), Some(l), None) => (l != b).then(|| {
                    if stays(kind, l, &out) {
                        cx.notes.0.push(Note::KeptLocal(describe(kind, l, local, book)));
                    }
                    l.clone()
                }),
                // アプリで消した: シートで直していなければ消す
                (Some(b), None, Some(r)) => (r != b).then(|| {
                    if stays(kind, r, &out) {
                        cx.notes.0.push(Note::KeptRemote(describe(kind, r, remote, book)));
                    }
                    r.clone()
                }),
                (Some(b), Some(l), Some(r)) => {
                    // 直す前の名前で説明する（両方が違う内容に変えているので）
                    let label = describe(kind, b, base, book);
                    let key = format!("{kind}:{id}");
                    let linked = (kind == "placements").then(|| cx.one_link(&key, b, l, r));
                    let (l, r) = linked.as_ref().map_or((l, r), |(l, r)| (l, r));
                    Some(if kind == "members" { cx.merge_seat(&key, &label, b, l, r) } else { cx.merge_item(&key, &label, b, l, r) })
                }
            };
            if let Some(i) = item {
                merged.push(Value::Object(i));
            }
        }
        out[kind] = Value::Array(merged);
    }
    // プラン全体の項目
    let (bv, lv, rv) = (serde_json::to_value(base).unwrap_or_default(), serde_json::to_value(local).unwrap_or_default(), out.clone());
    const PLAN_FIELDS: [&str; 2] = ["title", "game_version"];
    let pick = |v: &Value| -> Map<String, Value> { PLAN_FIELDS.iter().filter_map(|f| Some((f.to_string(), v.get(*f)?.clone()))).collect() };
    let m = cx.merge_item("plan:plan", "プラン", &pick(&bv), &pick(&lv), &pick(&rv));
    for f in PLAN_FIELDS {
        match m.get(f) {
            Some(x) => out[f] = x.clone(),
            None => {
                if let Some(o) = out.as_object_mut() {
                    o.remove(f);
                }
            }
        }
    }
    // バリアの量（スキルごと）
    let bar = |p: &Plan| -> Map<String, Value> { p.barriers.iter().map(|(k, v)| (k.clone(), Value::from(*v))).collect() };
    let barriers = cx.merge_item("barriers:barriers", "バリアの量", &bar(base), &bar(local), &bar(remote));
    out["barriers"] = Value::Object(barriers);
    out["next_id"] = Value::from(base.next_id.max(local.next_id).max(remote.next_id));
    let mut plan: Plan = serde_json::from_value(out).unwrap_or_else(|_| remote.clone());
    plan.id_salt = local.id_salt.clone();
    plan.label_members();
    // 外したスキルのあった枠と、ジョブの変わった枠
    let parked = |id: &str| [as_placed, given_remote, given_base].iter().any(|p| p.member(id).is_some_and(|m| !m.parked.is_empty()));
    let check: Vec<String> = plan.members.iter().filter(|m| parked(&m.id) || job_changed(m, base)).map(|m| m.id.clone()).collect();
    for id in check {
        plan.park_unusable(book, &id);
    }
    drop_orphans(&mut plan, base, (as_placed, local), remote, book, &mut cx.notes);
    keep_authors(&mut plan, local, remote);
    plan.fix_replies();
    plan.reopen_unseen([local, remote]);
    plan.sort();
    tell_moved_takers(&plan, local, &mut cx.notes);
    (plan, cx.conflicts, cx.notes)
}

/// 結び付いた配置の時刻を、攻撃が合わせた結果（`out`）の時刻に動いたときのものにする。
/// 片方が攻撃を動かしただけなら、どちらの配置も同じ時刻になり、「配置を動かした」とは数えない
fn follow_events(list: &mut [(String, Item)], side: &Plan, base: &Plan, out: &Value) {
    let times: HashMap<&str, f32> = (out["events"].as_array().into_iter().flatten())
        .filter_map(|e| Some((e["id"].as_str()?, f32::deserialize(&e["time"]).ok()?)))
        .collect();
    for (_, item) in list {
        let Some(id) = item.get("event").and_then(Value::as_str) else { continue };
        let Some((was, now)) = side.event(id).or_else(|| base.event(id)).zip(times.get(id)) else { continue };
        let Some(t) = item.get("time").and_then(|t| f32::deserialize(t).ok()) else { continue };
        item.insert("time".into(), serde_json::to_value(shifted(t, was.time, *now)).unwrap_or_default());
    }
}

/// 同じ使い方か。結び付いた攻撃と一緒に動いただけなら、同じ
fn same_use((a, in_a): (&Placement, &Plan), (b, in_b): (&Placement, &Plan)) -> bool {
    let event = |p: &Placement, plan: &Plan| p.event.as_deref().and_then(|id| plan.event(id)).map(|e| e.time);
    let time = match (event(a, in_a), event(b, in_b)) {
        (Some(from), Some(to)) if a.event == b.event => shifted(a.time, from, to),
        _ => a.time,
    };
    Placement { time, ..a.clone() } == *b
}

/// 片方が消した（返信を残して本文を空けた）コメントで、もう片方の直した本文を選んだら、書いた人もそちらのものにする。
/// 項目ごとに合わせると、書いた人だけが消えたほうになる
fn keep_authors(plan: &mut Plan, local: &Plan, remote: &Plan) {
    for (removed, other) in [(local, remote), (remote, local)] {
        for c in plan.comments.iter_mut().filter(|c| c.author.is_empty() && !c.is_removed()) {
            if removed.comments.iter().any(|x| x.id == c.id && x.is_removed())
                && let Some(o) = other.comments.iter().find(|x| x.id == c.id)
            {
                c.author = o.author.clone();
            }
        }
    }
}

/// 相手がタンクを足した・消したために、T強を受ける人が変わったことを知らせる（攻撃ごとに、前と後）
fn tell_moved_takers(plan: &Plan, local: &Plan, notes: &mut MergeNotes) {
    let names = |p: &Plan, e: &raid_room_core::BossEvent| {
        p.takers(e).map_or("未定".to_string(), |t| t.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join("・"))
    };
    let moved = plan.takers_moved(local);
    let rows = moved.iter().filter_map(|e| {
        let before = names(local, local.event(&e.id)?);
        Some(format!("{}（{}）{before} → {}", e.name, format_time(e.time), names(plan, e)))
    });
    if !moved.is_empty() {
        notes.tell(format!("タンクが変わったので、T強 {}件の受ける人が変わりました", moved.len()), rows);
    }
}

/// 片方が消した枠・攻撃・スキルを、もう片方が直していたので残すとき、そこに付いていたスキルとメモも残す。
/// 消した側（`gone`）に、付いていたものを控えから戻して返す（残すものだけが残り、中身が消えないように）
fn keep_contents(base: &Plan, gone: &Plan, other: &Plan) -> Plan {
    let mut out = gone.clone();
    let mut kept: BTreeSet<&str> = BTreeSet::new();
    for m in base.members.iter().filter(|m| gone.member(&m.id).is_none() && other.member(&m.id).is_some_and(|x| x != *m)) {
        kept.insert(&m.id);
        for p in base.placements.iter().filter(|p| p.member_id == m.id && gone.placement(&p.id).is_none()) {
            kept.insert(&p.id);
            out.placements.push(p.clone());
        }
    }
    kept.extend(
        base.events.iter().filter(|e| gone.event(&e.id).is_none() && other.event(&e.id).is_some_and(|x| x != *e)).map(|e| e.id.as_str()),
    );
    // 枠ごとなくなるスキルは、残らない
    let stays = |member: &str| gone.member(member).is_some() || kept.contains(member);
    let edited = |p: &&Placement| {
        gone.placement(&p.id).is_none() && stays(&p.member_id) && other.placement(&p.id).is_some_and(|x| !same_use((p, base), (x, other)))
    };
    let placements: Vec<&str> = base.placements.iter().filter(edited).map(|p| p.id.as_str()).collect();
    kept.extend(placements);
    // 残す攻撃に結び付いていたスキルは、結び付きも残す（攻撃を消したときに外れただけなので）
    for p in out.placements.iter_mut().filter(|p| p.event.is_none()) {
        if let Some(was) = base.placement(&p.id).filter(|b| b.time == p.time && b.event.as_deref().is_some_and(|e| kept.contains(e))) {
            p.event.clone_from(&was.event);
        }
    }
    for c in &base.comments {
        let on = match &c.target {
            CommentTarget::Event(id) | CommentTarget::Placement(id) | CommentTarget::Member { member: id, .. } => {
                kept.contains(id.as_str())
            }
            CommentTarget::Time(_) | CommentTarget::Plan => false,
        };
        if on && out.comments.iter().all(|x| x.id != c.id) {
            out.comments.push(c.clone());
        }
    }
    out
}

/// 前回の同期からジョブが変わったか
fn job_changed(m: &Member, before: &Plan) -> bool {
    before.member(&m.id).is_some_and(|b| (&b.job, b.slot_role) != (&m.job, m.slot_role))
}

/// 「スキル 2件とメモ 1件」。どちらもなければ None
fn count(skills: usize, memos: usize) -> Option<String> {
    let of = |what: &str, n: usize| (n > 0).then(|| format!("{what} {n}件"));
    let parts: Vec<String> = of("スキル", skills).into_iter().chain(of("メモ", memos)).collect();
    (!parts.is_empty()).then(|| parts.join("と"))
}

/// 人に見せる、スキルの場所（「H2 の アクアヴェール（0:50）」）。その枠がなければ None
fn skill_place(p: &Placement, plan: &Plan, book: &SkillBook) -> Option<String> {
    let skill = book.get(&p.skill_id).map_or(p.skill_id.as_str(), |k| k.name.as_str());
    Some(format!("{} の {skill}（{}）", plan.member(&p.member_id)?.name, format_time(p.time)))
}

/// 人に見せる、コメントの付いていた場所
fn place_of(target: &CommentTarget, plan: &Plan, book: &SkillBook) -> Option<String> {
    match target {
        CommentTarget::Event(id) => plan.event(id).map(|e| format!("{}（{}）", e.name, format_time(e.time))),
        CommentTarget::Placement(id) => skill_place(plan.placement(id)?, plan, book),
        CommentTarget::Member { member, time } => plan.member(member).map(|m| format!("{}（{}）", m.name, format_time(*time))),
        CommentTarget::Time(_) | CommentTarget::Plan => None,
    }
}

/// 枠・攻撃・スキルがなくなった、ジョブが変わったために、行き先のなくなったものを片付けて知らせる。
/// - スキル: 外す。いない枠に向けていたスキルは、使う人自身に向ける。メモ: 新しく書いた・直したものは、プラン全体のコメントに移す
/// - 相手が消したのに巻き込まれて消えた手元のメモ（前に同期したものも）は、書いた本人がもう一度書けるように、中身つきで知らせる
/// - `local` はアプリの今と、それの外したスキルも置いたことにしたもの。使えなくなったスキルは、もう外してある
fn drop_orphans(plan: &mut Plan, base: &Plan, (local, whole): (&Plan, &Plan), remote: &Plan, book: &SkillBook, notes: &mut MergeNotes) {
    let mut moved = Vec::new();
    let (stay, lost): (Vec<_>, Vec<_>) =
        std::mem::take(&mut plan.placements).into_iter().partition(|p| plan.member(&p.member_id).is_some());
    plan.placements = stay;
    plan.clear_missing_targets();
    plan.clear_missing_links();
    let dangling: Vec<bool> = plan.comments.iter().map(|c| !plan.has_target(&c.target)).collect();
    for (c, _) in plan.comments.iter_mut().zip(dangling).filter(|(_, d)| *d) {
        let place = [local, remote, base].iter().find_map(|p| place_of(&c.target, p, book)).unwrap_or_default();
        moved.push(format!("{place}「{}」", c.body));
        c.target = CommentTarget::Plan;
    }

    // 手元にあったのに、付いていたものごと消えたメモ（自分で消したものは手元にない）
    let gone: Vec<&raid_room_core::Comment> =
        local.comments.iter().filter(|c| !c.is_removed() && plan.comments.iter().all(|x| x.id != c.id)).collect();
    let memos = |on: &dyn Fn(&CommentTarget) -> bool| -> Vec<String> {
        gone.iter().filter(|c| on(&c.target)).map(|c| format!("「{}」", c.body)).collect()
    };
    let known = |m: &Member| base.member(&m.id).is_some() && plan.member(&m.id).is_none();
    for m in local.members.iter().filter(|m| known(m)) {
        let theirs: BTreeSet<&str> = local.placements.iter().filter(|p| p.member_id == m.id).map(|p| p.id.as_str()).collect();
        let memos = memos(&|t| match t {
            CommentTarget::Member { member, .. } => *member == m.id,
            CommentTarget::Placement(id) => theirs.contains(id.as_str()),
            _ => false,
        });
        // この枠に向けていた、ほかの人のスキル（自分で消したときは、消した場で知らせている）
        let to_them = |p: &&Placement| p.target.as_ref() == Some(&m.id) && plan.placement(&p.id).is_some();
        let aimed: Vec<String> = local.placements.iter().filter(to_them).filter_map(|p| skill_place(p, plan, book)).collect();
        let head = match count(theirs.len(), memos.len()) {
            Some(n) => format!("「{}」の列が消え、{n}もなくなりました", m.name),
            None if aimed.is_empty() => continue,
            None => format!("「{}」の列が消えました", m.name),
        };
        let aimed = (!aimed.is_empty()).then(|| format!("対象が外れたスキル: {}", aimed.join("、")));
        notes.tell(head, memos.into_iter().chain(aimed));
    }
    // 相手がジョブを変えて、使えなくなったスキル
    let parked: BTreeSet<&str> = plan.members.iter().flat_map(|m| &m.parked).map(|p| p.placement.id.as_str()).collect();
    let unusable = |p: &Placement| parked.contains(p.id.as_str());
    for m in &plan.members {
        let theirs: BTreeSet<&str> =
            local.placements.iter().filter(|p| p.member_id == m.id && unusable(p)).map(|p| p.id.as_str()).collect();
        let memos = memos(&|t| matches!(t, CommentTarget::Placement(id) if theirs.contains(id.as_str())));
        if let Some(n) = count(theirs.len(), memos.len()) {
            let was = local.member(&m.id).map_or_else(String::new, Member::job_label);
            notes.tell(format!("「{was}」の列が{}に変わり、使えない{n}が外れました（元のジョブに戻すと戻ります）", m.job_label()), memos);
        }
    }
    for e in local.events.iter().filter(|e| plan.event(&e.id).is_none()) {
        let mut memos = memos(&|t| *t == CommentTarget::Event(e.id.clone()));
        if !e.memo.is_empty() {
            memos.insert(0, format!("「{}」", e.memo));
        }
        if let Some(n) = count(0, memos.len()) {
            notes.tell(format!("攻撃「{}」（{}）が消え、{n}もなくなりました", e.name, format_time(e.time)), memos);
        }
    }
    for p in local.placements.iter().filter(|p| plan.placement(&p.id).is_none() && !unusable(p)) {
        let Some(what) = skill_place(p, plan, book) else { continue };
        let memos = memos(&|t| *t == CommentTarget::Placement(p.id.clone()));
        if let Some(n) = count(0, memos.len()) {
            notes.tell(format!("{what}が消え、{n}もなくなりました"), memos);
        }
    }
    if !moved.is_empty() {
        notes.tell(format!("付ける先が消えたメモ {}件を、プラン全体のコメントに移しました", moved.len()), moved);
    }
    // 自分で消した枠・ジョブを変えた枠に、相手が足していたスキル
    let mut dropped: BTreeMap<&str, usize> = BTreeMap::new();
    let off = plan.members.iter().flat_map(|m| &m.parked).map(|p| &p.placement);
    for p in lost.iter().chain(off).filter(|p| whole.placement(&p.id).is_none()) {
        *dropped.entry(&p.member_id).or_default() += 1;
    }
    for (member, n) in dropped {
        let text = match plan.member(member) {
            Some(m) => {
                format!("「{}」では使えないスキル {n}件が足されていたので、外しました（使えるジョブに戻すと戻ります）", m.job_label())
            }
            None => {
                let name = [remote, base].iter().find_map(|p| p.member(member)).map_or(member, |m| m.name.as_str());
                format!("「{name}」の列が消されていたので、その列に足されていたスキル {n}件を外しました")
            }
        };
        notes.0.push(Note::Other(text));
    }
}

/// 日程の項目を、合わせやすい形（ID → 項目）にする。練習日と答え（「練習日ID|名前」）を別の種類として持つ
/// ID → 項目（合わせるときの形）
type Items = Vec<(String, Map<String, Value>)>;

fn schedule_items(s: &raid_room_core::Schedule) -> (Items, Items) {
    let mut sessions = Vec::new();
    let mut replies = Vec::new();
    for x in &s.sessions {
        // 項目を足したら、ここでコンパイルが止まる（書き忘れると、合わせるたびにその項目が消える）
        let raid_room_core::Session { id, date, start, end, memo, replies: answers } = x;
        let m: Map<String, Value> = [("date", date), ("start", start), ("end", end), ("memo", memo)]
            .iter()
            .map(|(k, v)| (k.to_string(), Value::from(v.as_str())))
            .collect();
        sessions.push((id.clone(), m));
        for (name, r) in answers {
            // 印と一言はひと組。別々に合わせると、アプリの △ にシートの「行けます」が付く
            let v = serde_json::to_value(r).unwrap_or_default();
            replies.push((format!("{id}|{name}"), Map::from_iter([("answer".to_string(), v)])));
        }
    }
    (sessions, replies)
}

/// 日程を3者で合わせる（`merge3` と同じ決まり。練習日は項目ごと、答えは1人ずつ）。
/// ぶつかりの鍵は「schedule:練習日ID:項目:値」「replies:練習日ID|名前:answer:値」（印と一言はひと組）
pub fn merge_schedule(
    base: &raid_room_core::Schedule,
    local: &raid_room_core::Schedule,
    remote: &raid_room_core::Schedule,
    choices: &HashMap<String, Choice>,
) -> (raid_room_core::Schedule, Vec<Conflict>, MergeNotes) {
    use raid_room_core::{Reply, Schedule, Session};
    let mut cx = Ctx { names: HashMap::new(), choices, conflicts: Vec::new(), notes: MergeNotes::default() };
    // 片方が消した練習日を、もう片方で直していた・出欠に答えていたら、消さずに出欠ごと残す（出欠だけを別に見ると、消えてしまう）
    let mut keep = |gone: &Schedule, other: &Schedule, note: fn(String) -> Note| -> Schedule {
        let mut out = gone.clone();
        for b in base.sessions.iter().filter(|b| gone.get(&b.id).is_none()) {
            if let Some(x) = other.get(&b.id).filter(|x| *x != b) {
                cx.notes.0.push(note(format!("練習日「{}」", x.label())));
                out.sessions.push(b.clone());
            }
        }
        out
    };
    let kept_local = keep(local, remote, Note::KeptRemote);
    let kept_remote = keep(remote, local, Note::KeptLocal);
    let (local, remote) = (&kept_local, &kept_remote);
    let (bs, br) = schedule_items(base);
    let (ls, lr) = schedule_items(local);
    let (rs, rr) = schedule_items(remote);
    let label_of = |id: &str| -> String {
        [local, remote, base].iter().find_map(|s| s.get(id)).map(|x| format!("練習日「{}」", x.label())).unwrap_or_else(|| "練習日".into())
    };
    let mut merge_kind = |kind: &str,
                          b: &[(String, Map<String, Value>)],
                          l: &[(String, Map<String, Value>)],
                          r: &[(String, Map<String, Value>)]|
     -> Vec<(String, Map<String, Value>)> {
        let find = |v: &[(String, Map<String, Value>)], k: &str| v.iter().find(|(x, _)| x == k).map(|(_, m)| m.clone());
        let mut ids: Vec<String> = Vec::new();
        for (k, _) in r.iter().chain(l.iter()).chain(b.iter()) {
            if !ids.contains(k) {
                ids.push(k.clone());
            }
        }
        let empty = Map::new();
        let mut out = Vec::new();
        for id in ids {
            let session_id = id.split('|').next().unwrap_or_default().to_string();
            let label = match id.split_once('|') {
                Some((_, name)) => format!("{}の {name} の出欠", label_of(&session_id)),
                None => label_of(&session_id),
            };
            let item = match (find(b, &id), find(l, &id), find(r, &id)) {
                (None, Some(l), None) => Some(l),
                (None, None, Some(r)) => Some(r),
                (None, Some(l), Some(r)) => Some(cx.merge_item(&format!("{kind}:{id}"), &label, &empty, &l, &r)),
                (Some(_), None, None) | (None, None, None) => None,
                (Some(b), Some(l), None) => (l != b).then(|| {
                    cx.notes.0.push(Note::KeptLocal(label));
                    l
                }),
                (Some(b), None, Some(r)) => (r != b).then(|| {
                    cx.notes.0.push(Note::KeptRemote(label));
                    r
                }),
                (Some(b), Some(l), Some(r)) => Some(cx.merge_item(&format!("{kind}:{id}"), &label, &b, &l, &r)),
            };
            if let Some(i) = item {
                out.push((id, i));
            }
        }
        out
    };
    let sessions = merge_kind("schedule", &bs, &ls, &rs);
    let replies = merge_kind("replies", &br, &lr, &rr);
    let text = |m: &Map<String, Value>, k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let mut out = Schedule::default();
    for (id, m) in &sessions {
        let mut s = Session {
            id: id.clone(),
            date: text(m, "date"),
            start: text(m, "start"),
            end: text(m, "end"),
            memo: text(m, "memo"),
            replies: Default::default(),
        };
        for (key, rm) in &replies {
            if let Some((sid, name)) = key.split_once('|')
                && sid == id
                && let Some(Ok(r)) = rm.get("answer").map(|v| serde_json::from_value::<Reply>(v.clone()))
            {
                s.replies.insert(name.to_string(), r);
            }
        }
        out.sessions.push(s);
    }
    out.sort();
    (out, cx.conflicts, cx.notes)
}

/// 合わせた結果の確認用: ぶつかりの鍵の一覧
pub fn conflict_keys(c: &[Conflict]) -> BTreeMap<String, String> {
    c.iter().map(|c| (c.key.clone(), c.label.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::DamageType;

    fn base() -> Plan {
        let mut p = Plan { title: "t".into(), ..Default::default() };
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.members.push(Member::with_job("m2", "H1", "WHM"));
        p.add_event("全体攻撃", 20.0, DamageType::Magic);
        p.add_placement("m1", "reprisal", 19.0);
        p.add_placement("m1", "rampart", 40.0);
        p.add_comment(CommentTarget::Plan, "A", "散開は北");
        p.label_members();
        p
    }

    fn m(b: &Plan, l: &Plan, r: &Plan) -> (Plan, Vec<Conflict>, MergeNotes) {
        merge3(b, l, r, &SkillBook::bundled(), &HashMap::new())
    }

    /// 解決済みは、みんなで1つ。解決済みにした人が見ていない返信・直しがあれば、どちらの PC で合わせても未解決に戻す
    #[test]
    fn resolving_a_comment_does_not_hide_what_others_wrote_meanwhile() {
        let b = base();
        let id = b.comments[0].id.clone();
        let with = |p: &Plan, f: &dyn Fn(&mut Plan)| {
            let mut p = p.clone();
            p.id_salt = "x".into();
            f(&mut p);
            p
        };
        let done = with(&b, &|p| p.set_resolved(&id, true));
        let replied = with(&b, &|p| drop(p.add_reply(&id, "H1", "南では？")));
        let edited = with(&b, &|p| assert!(p.edit_comment(&id, "散開は南")));
        let both = with(&replied, &|p| p.set_resolved(&id, true));
        let open = |base: &Plan, l: &Plan, r: &Plan| {
            let (p, conflicts, _) = m(base, l, r);
            assert!(conflicts.is_empty());
            p.open_notes()
        };
        for (base, one, other, want) in [
            (&b, &done, &b, 0),
            (&b, &done, &done, 0),
            (&b, &done, &replied, 1),
            (&b, &done, &edited, 1),
            // 返信を見たうえで解決済みにした
            (&b, &done, &both, 0),
            (&done, &both, &done, 0),
            // 解決済みのものを、片方が戻した
            (&done, &b, &done, 1),
        ] {
            assert_eq!((open(base, one, other), open(base, other, one)), (want, want));
        }
    }

    /// 相手が枠を消した: 手元のスキルとメモは、前に同期したものも含めて、なくなったことをメモの中身つきで知らせる
    #[test]
    fn additions_to_a_removed_member_are_dropped_with_a_note() {
        let mut b = base();
        let p = b.add_placement("m2", "whm_temperance", 20.0);
        b.add_comment(CommentTarget::Placement(p), "A", "南へ");
        let mut l = b.clone();
        l.add_placement("m2", "whm_temperance", 30.0);
        l.add_comment(CommentTarget::Member { member: "m2".into(), time: 30.0 }, "A", "メモ");
        let mut r = b.clone();
        r.remove_member("m2");
        let (p, conflicts, notes) = m(&b, &l, &r);
        assert!(conflicts.is_empty() && p.member("m2").is_none());
        assert_eq!((p.placements.len(), p.comments.len(), &p.comments[1].target), (2, 2, &CommentTarget::Plan), "書いたばかりのメモは残る");
        let notes: Vec<String> = notes.texts("アプリ", "シート").collect();
        assert_eq!(
            notes,
            [
                "「白魔道士」の列が消え、スキル 2件とメモ 1件もなくなりました\n「南へ」",
                "付ける先が消えたメモ 1件を、プラン全体のコメントに移しました\n白魔道士（0:30）「メモ」"
            ]
        );
        // 自分で消した側には、相手が足していたものの件数だけ
        let notes: Vec<String> = m(&b, &r, &l).2.texts("アプリ", "シート").collect();
        assert_eq!(
            notes,
            [
                "付ける先が消えたメモ 1件を、プラン全体のコメントに移しました\n白魔道士（0:30）「メモ」",
                "「白魔道士」の列が消されていたので、その列に足されていたスキル 1件を外しました"
            ]
        );
        // 空の枠なら何も言わない
        let mut r = b.clone();
        r.members.push(Member::with_job("m3", "D1", "DRG"));
        let with_empty = r.clone();
        r.remove_member("m3");
        assert_eq!(m(&with_empty, &with_empty, &r).2, MergeNotes::default());
    }

    /// 相手が消した枠を手元で直していたら、枠だけでなく、スキルとメモも残る
    #[test]
    fn a_kept_member_keeps_skills_and_notes() {
        let mut b = base();
        let p = b.add_placement("m2", "whm_temperance", 20.0);
        b.add_comment(CommentTarget::Placement(p), "A", "南へ");
        b.add_comment(CommentTarget::Member { member: "m2".into(), time: 30.0 }, "A", "枠のメモ");
        let mut l = b.clone();
        l.members[1].max_hp = Some(1);
        let mut r = b.clone();
        r.remove_member("m2");
        for (mine, theirs) in [(&l, &r), (&r, &l)] {
            let (p, _, notes) = m(&b, mine, theirs);
            assert_eq!((p.placements.len(), p.comments.len()), (3, 3));
            assert_eq!(notes.texts("アプリ", "シート").count(), 1, "残したことだけ知らせる");
        }
    }

    /// 相手が攻撃やスキルを消したら、付いていた手元のメモのことを知らせる
    #[test]
    fn notes_lost_with_an_event_or_a_skill_are_quoted() {
        let mut b = base();
        let (e, p) = (b.events[0].id.clone(), b.placements[0].id.clone());
        b.add_comment(CommentTarget::Event(e.clone()), "A", "頭割り");
        b.add_comment(CommentTarget::Placement(p.clone()), "A", "早めに");
        let mut r = b.clone();
        r.remove_event(&e);
        r.remove_placement(&p);
        let notes: Vec<String> = m(&b, &b, &r).2.texts("アプリ", "シート").collect();
        assert_eq!(
            notes,
            [
                "攻撃「全体攻撃」（0:20）が消え、メモ 1件もなくなりました\n「頭割り」",
                "ナイト の リプライザル（0:19）が消え、メモ 1件もなくなりました\n「早めに」"
            ]
        );
        // 自分で消した側には言わない
        assert_eq!(m(&b, &r, &b).2, MergeNotes::default());
    }

    /// 攻撃そのもののメモも、攻撃と一緒になくなったら知らせる
    #[test]
    fn the_memo_of_a_removed_event_is_quoted() {
        let mut b = base();
        b.events[0].memo = "中央に集まる".into();
        let mut r = b.clone();
        r.remove_event(&b.events[0].id);
        let notes: Vec<String> = m(&b, &b, &r).2.texts("アプリ", "シート").collect();
        assert_eq!(notes, ["攻撃「全体攻撃」（0:20）が消え、メモ 1件もなくなりました\n「中央に集まる」"]);
    }

    /// 相手がジョブを変えたら、使えなくなったスキルのことを知らせる。足したばかりの使えないスキルも、見えないまま残さない
    #[test]
    fn skills_lost_with_a_job_change_are_told() {
        let mut b = base();
        let p = b.add_placement("m2", "whm_temperance", 20.0);
        b.add_comment(CommentTarget::Placement(p), "A", "南へ");
        let mut l = b.clone();
        let fresh = l.add_placement("m2", "whm_temperance", 90.0);
        l.add_comment(CommentTarget::Placement(fresh), "A", "書いたばかり");
        let mut r = b.clone();
        r.set_member_job(&SkillBook::bundled(), "m2", "AST");
        let (p, _, notes) = m(&b, &l, &r);
        assert!(p.placements.iter().all(|x| x.member_id != "m2") && p.member("m2").unwrap().parked.len() == 2);
        assert_eq!(
            notes.texts("アプリ", "シート").collect::<Vec<_>>(),
            [
                "「白魔道士」の列が占星術師に変わり、使えないスキル 2件とメモ 2件が外れました（元のジョブに戻すと戻ります）\n「南へ」\n「書いたばかり」"
            ]
        );
        let notes: Vec<String> = m(&b, &r, &l).2.texts("アプリ", "シート").collect();
        assert_eq!(
            notes.last().unwrap(),
            "「占星術師」では使えないスキル 1件が足されていたので、外しました（使えるジョブに戻すと戻ります）"
        );
        assert_eq!(m(&b, &r, &b).2, MergeNotes::default(), "自分で変えた側には言わない");
    }

    /// 枠を消しても、ほかの人がその枠に向けていたスキルは残る。同期のあとに枠を戻すと、向きも場所も元に戻る
    #[test]
    fn skills_for_a_removed_member_stay_and_come_back() {
        let mut b = base();
        let id = b.add_placement("m2", "whm_aquaveil", 20.0);
        b.placement_mut(&id).unwrap().target = Some("m1".into());
        let mut removed = b.clone();
        removed.remove_member("m1");
        let (p, _, notes) = m(&b, &b, &removed);
        assert_eq!(p.placement(&id).unwrap().target, None);
        assert!(notes.texts("アプリ", "シート").any(|n| n.ends_with("\n対象が外れたスキル: 白魔道士 の アクアヴェール（0:20）")));
        // 消した側が同期したあとに、元に戻して同期
        let (back, conflicts, notes) = m(&removed, &b, &removed);
        assert!(conflicts.is_empty() && notes == MergeNotes::default());
        assert_eq!(back.members, b.members);
        assert_eq!(back.placement(&id).unwrap().target.as_deref(), Some("m1"));
        assert_eq!(back.placements.len(), b.placements.len());
    }

    #[test]
    fn changes_on_different_items_and_fields_both_survive() {
        let b = base();
        let mut l = b.clone().with_id_salt("a");
        let mut r = b.clone().with_id_salt("b");
        // アプリ: リプライザルを動かし、スキルを足す。シート: ランパートを消し、コメントを直し、スキルを足す
        l.placement_mut("p2").unwrap().time = 18.0;
        l.add_placement("m2", "whm_temperance", 50.0);
        r.remove_placement("p3");
        r.comments[0].body = "散開は南".into();
        r.add_placement("m1", "rampart", 60.0);
        let (p, c, _) = m(&b, &l, &r);
        assert!(c.is_empty(), "{c:?}");
        assert_eq!(p.placement("p2").unwrap().time, 18.0);
        assert!(p.placement("p3").is_none());
        assert_eq!(p.comments[0].body, "散開は南");
        assert_eq!(p.placements.len(), 3, "{:?}", p.placements);
        assert_eq!(p.id_salt, "a");
    }

    #[test]
    fn same_field_changed_both_ways_is_a_conflict_until_chosen() {
        let b = base();
        let mut l = b.clone();
        let mut r = b.clone();
        l.comments[0].body = "北".into();
        r.comments[0].body = "南".into();
        let (_, c, _) = m(&b, &l, &r);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].local.as_str(), c[0].remote.as_str()), ("北", "南"));
        assert!(c[0].label.contains("散開は北") && c[0].label.ends_with("内容"), "{}", c[0].label);
        let choices = HashMap::from([(c[0].key.clone(), Choice::Remote)]);
        let (p, c, _) = merge3(&b, &l, &r, &SkillBook::bundled(), &choices);
        assert!(c.is_empty());
        assert_eq!(p.comments[0].body, "南");
        // 選んだあとにどちらかが変わったら、聞き直す
        for change_local in [true, false] {
            let (mut l, mut r) = (l.clone(), r.clone());
            (if change_local { &mut l } else { &mut r }).comments[0].body = "東".into();
            let (_, c, _) = merge3(&b, &l, &r, &SkillBook::bundled(), &choices);
            assert_eq!(c.len(), 1);
        }
    }

    #[test]
    fn removing_a_slot_does_not_count_as_editing_its_busters() {
        let mut b = base();
        b.events[0].takers = vec!["m1".into(), "m2".into()];
        let (mut l, mut r) = (b.clone(), b.clone());
        let id = l.events[0].id.clone();
        l.remove_event(&id);
        r.remove_member("m2");
        let (p, c, _) = m(&b, &l, &r);
        assert!(c.is_empty() && p.event(&id).is_none(), "消した攻撃は戻らない");
        // 消された枠がアプリの直しで残るなら、受ける人も残る
        let mut l = b.clone();
        l.members[1].max_hp = Some(1);
        let (p, _, _) = m(&b, &l, &r);
        assert!(p.member("m2").is_some());
        assert_eq!(p.events[0].takers, vec!["m1", "m2"]);
    }

    /// 2人が違うログで差し替えても、ログの値の控えのことは聞かない
    #[test]
    fn logged_values_never_ask() {
        let mut b = base();
        b.events[0].mark_logged();
        let (mut l, mut r) = (b.clone(), b.clone());
        l.events[0].logged.as_mut().unwrap().raidwide = !b.events[0].raidwide;
        r.events[0].logged.as_mut().unwrap().name = "別の名前".into();
        let (p, c, _) = m(&b, &l, &r);
        assert!(c.is_empty());
        assert_eq!(p.events[0].logged, l.events[0].logged);
    }

    #[test]
    fn a_tank_change_on_the_other_side_tells_whose_busters_moved() {
        let mut b = base();
        b.members.push(Member::with_job("m9", "ST", "WAR"));
        (b.events[0].raidwide, b.events[0].tankbuster) = (false, true);
        b.events[0].takers = vec!["m9".into()];
        let mut r = b.clone();
        r.remove_member("m9");
        let (_, _, notes) = m(&b, &b, &r);
        let texts: Vec<String> = notes.texts("アプリ", "シート").collect();
        assert!(texts.iter().any(|t| t.contains("T強 1件") && t.contains("ST → 未定")), "{texts:?}");
        // 自分で消した側には、同期では言わない（アプリで消したときに知らせている）
        assert_eq!(m(&b, &r, &b).2, MergeNotes::default());
    }

    #[test]
    fn who_takes_a_buster_is_shown_by_name_in_conflicts() {
        let b = base();
        let (mut l, mut r) = (b.clone(), b.clone());
        l.events[0].takers = vec!["m1".into(), "m2".into()];
        r.events[0].takers = vec!["m2".into()];
        let (_, c, _) = m(&b, &l, &r);
        assert_eq!((c[0].local.as_str(), c[0].remote.as_str()), ("ナイト・白魔道士", "白魔道士"));
        assert!(c[0].label.ends_with("受ける人"));
        let (p, c, _) = m(&b, &l, &b);
        assert!(c.is_empty() && p.events[0].takers.len() == 2);
    }

    #[test]
    fn deleted_on_one_side_and_edited_on_the_other_is_kept() {
        let b = base();
        let mut l = b.clone();
        let mut r = b.clone();
        l.placement_mut("p3").unwrap().time = 41.0;
        r.remove_placement("p3");
        let (p, c, notes) = m(&b, &l, &r);
        assert!(c.is_empty());
        assert_eq!(p.placement("p3").unwrap().time, 41.0);
        assert_eq!(notes.0.len(), 1);
        // どちらも直していなければ、消したほうが通る
        let (p, _, notes) = m(&b, &b, &r);
        assert!(p.placement("p3").is_none() && notes.0.is_empty());
    }

    /// 攻撃 1:45 に結び付けたリプライザル 1:44
    fn linked() -> (Plan, String, String) {
        let mut b = Plan::default();
        b.members.push(Member::with_job("m1", "MT", "PLD"));
        let e = b.add_event("大技", 105.0, raid_room_core::DamageType::Magic);
        let p = b.add_placement("m1", "reprisal", 104.0);
        (b, e, p)
    }

    fn with<T>(b: &Plan, f: impl Fn(&mut Plan) -> T) -> Plan {
        let mut p = b.clone();
        f(&mut p);
        p
    }

    /// 攻撃の時刻がぶつかったら、選んだほうに、結び付いた軽減も付いていく（U235）
    #[test]
    fn linked_skills_follow_the_chosen_attack_time() {
        let (b, e, p) = linked();
        let l = with(&b, |x| x.move_event(&e, 106.0));
        let r = with(&b, |x| x.move_event(&e, 124.0));
        let (_, c, _) = m(&b, &l, &r);
        assert_eq!(c.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["攻撃「大技」の時刻"], "聞くのは攻撃の時刻だけ");
        for (choice, time) in [(Choice::Local, 106.0), (Choice::Remote, 124.0)] {
            let (q, c, _) = merge3(&b, &l, &r, &SkillBook::bundled(), &HashMap::from([(c[0].key.clone(), choice)]));
            assert!(c.is_empty());
            assert_eq!((q.event(&e).unwrap().time, q.placement(&p).unwrap().time), (time, time - 1.0));
        }
    }

    /// 片方が攻撃を動かし、もう片方が結び付いた軽減を直した・足した・外した・消した。どちらがアプリでも同じ
    #[test]
    fn an_attack_moved_on_one_side_takes_the_other_sides_skills_along() {
        let (b, e, p) = linked();
        let book = SkillBook::bundled();
        let moved = with(&b, |x| x.move_event(&e, 125.0));
        let earlier = with(&b, |x| x.move_placement(&book, &p, 100.0));
        let free = with(&b, |x| x.placement_mut(&p).unwrap().event = None);
        let added = with(&b, |x| x.add_placement_for("m1", "rampart", &e));
        let gone = with(&b, |x| x.remove_placement(&p));
        for swap in [false, true] {
            let run = |other: &Plan| {
                let (q, c, notes) = if swap { m(&b, other, &moved) } else { m(&b, &moved, other) };
                assert!(c.is_empty() && notes.0.is_empty(), "{c:?} {notes:?}");
                assert_eq!(q.event(&e).unwrap().time, 125.0);
                q
            };
            assert_eq!(run(&earlier).placement(&p).unwrap().time, 120.0, "4秒早めたことも残る");
            let q = run(&free);
            assert_eq!((q.placement(&p).unwrap().time, &q.placement(&p).unwrap().event), (104.0, &None), "外した軽減は動かない");
            assert!(run(&added).placements.iter().all(|x| x.time == 124.0 && x.event.as_ref() == Some(&e)));
            assert!(run(&gone).placements.is_empty(), "一緒に動いただけでは、直したことにならない");
        }
    }

    /// 両方が軽減を別の攻撃へ動かしたら、聞くのは時刻だけで、結び付きは選んだほうのもの
    #[test]
    fn a_conflicting_move_keeps_time_and_link_together() {
        let (mut b, _, p) = linked();
        let (x, y) =
            (b.add_event("X", 200.0, raid_room_core::DamageType::Magic), b.add_event("Y", 300.0, raid_room_core::DamageType::Magic));
        let book = SkillBook::bundled();
        let l = with(&b, |q| q.move_placement(&book, &p, 199.0));
        let r = with(&b, |q| q.move_placement(&book, &p, 299.0));
        let (_, c, _) = m(&b, &l, &r);
        assert_eq!(c.len(), 1, "{c:?}");
        for (choice, time, event) in [(Choice::Local, 199.0, &x), (Choice::Remote, 299.0, &y)] {
            let (q, c, _) = merge3(&b, &l, &r, &book, &HashMap::from([(c[0].key.clone(), choice)]));
            assert!(c.is_empty(), "{c:?}");
            assert_eq!((q.placement(&p).unwrap().time, q.placement(&p).unwrap().event.as_ref()), (time, Some(event)));
        }
    }

    /// 片方が消した攻撃: もう片方が動かしていれば、結び付きごと残る。そうでなければ、結び付きだけ外れる
    #[test]
    fn a_deleted_attack_keeps_or_drops_its_links() {
        let (b, e, p) = linked();
        let gone = with(&b, |x| x.remove_event(&e));
        let moved = with(&b, |x| x.move_event(&e, 125.0));
        let added = with(&b, |x| x.add_placement_for("m1", "rampart", &e));
        for (l, r) in [(&gone, &moved), (&moved, &gone)] {
            let (q, _, _) = m(&b, l, r);
            assert_eq!((q.placement(&p).unwrap().time, q.placement(&p).unwrap().event.as_ref()), (124.0, Some(&e)));
        }
        for (l, r) in [(&gone, &added), (&added, &gone)] {
            let (q, _, _) = m(&b, l, r);
            assert!(q.events.is_empty() && q.placements.len() == 2);
            assert!(q.placements.iter().all(|x| x.time == 104.0 && x.event.is_none()));
        }
    }

    #[test]
    fn member_order_follows_the_side_that_reordered() {
        let b = base();
        let mut l = b.clone();
        l.members.swap(0, 1);
        let (p, _, _) = m(&b, &l, &b);
        assert_eq!(p.members[0].id, "m2");
        let (p, _, _) = m(&b, &b, &l);
        assert_eq!(p.members[0].id, "m2", "シートの順");
    }

    #[test]
    fn schedules_merge_by_session_and_reply() {
        use raid_room_core::{Attend, Schedule};
        let mut base = Schedule::default();
        let a = base.add("2027-01-08", "21:00", "24:00", "");
        let mut local = base.clone();
        let mut remote = base.clone();
        // アプリ: MT が参加。シート: ST が不参加、メモを足し、新しい練習日
        local.set_reply(&a, "MT", Some(Attend::Yes));
        remote.set_reply(&a, "ST", Some(Attend::No));
        remote.get_mut(&a).unwrap().memo = "零式4層".into();
        remote.add("2027-01-15", "21:00", "", "r");
        let (m, c, _) = merge_schedule(&base, &local, &remote, &HashMap::new());
        assert!(c.is_empty());
        assert_eq!(m.sessions.len(), 2);
        let s = m.get(&a).unwrap();
        assert_eq!((s.replies["MT"].status, s.replies["ST"].status, s.memo.as_str()), (Attend::Yes, Attend::No, "零式4層"));
        // 同じ人の答えを両方で違うものに: ぶつかり
        let mut l2 = base.clone();
        l2.set_reply(&a, "MT", Some(Attend::Yes));
        let mut r2 = base.clone();
        r2.set_reply(&a, "MT", Some(Attend::No));
        let (_, c, _) = merge_schedule(&base, &l2, &r2, &HashMap::new());
        assert_eq!(c.len(), 1);
        assert!(c[0].key.starts_with(&format!("replies:{a}|MT:answer:")), "{}", c[0].key);
        assert!(c[0].label.contains("MT の出欠"), "{}", c[0].label);
    }

    /// 片方が返信の付いたコメントを消し、もう片方が本文を直した: 直したほうを選べば、書いた人も残る
    #[test]
    fn a_rewritten_comment_keeps_its_author_when_the_other_side_removed_it() {
        let mut b = Plan::default();
        let id = b.add_comment(CommentTarget::Plan, "A", "散開");
        b.add_reply(&id, "B", "了解");
        let (mut l, mut r) = (b.clone(), b.clone());
        l.comments[0].body = "散開は北".into();
        r.remove_comment(&id);
        let (book, none) = (SkillBook::bundled(), HashMap::new());
        let (p, conflicts, _) = merge3(&b, &l, &r, &book, &none);
        assert_eq!((p.comments[0].body.as_str(), p.comments[0].author.as_str(), conflicts.len()), ("散開は北", "A", 1));
        let choices = HashMap::from([(conflicts[0].key.clone(), Choice::Remote)]);
        let (p, _, _) = merge3(&b, &l, &r, &book, &choices);
        assert!(p.comments[0].is_removed());
    }
}
