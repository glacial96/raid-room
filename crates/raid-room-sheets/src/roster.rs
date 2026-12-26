//! 部屋に1つの「メンバー」（名前とジョブ）と、軽減表ごとの参加者の結び付き（docs/specs/sheet-sync.md の 4・5.12）。
//!
//! 部屋の人は、「メンバー」タブの1行。軽減表の枠（`Plan::members`）は、正本の `_members` に人の ID を持つ（[`Seat`]）。
//! だれが参加するかは軽減表のもので、「メンバー」タブには書かない。
//!
//! 同期は軽減表1つずつなので、名前やジョブの直しは、それぞれの軽減表の同期で枠に当てる。枠の名前・ジョブが部屋の人と違うあいだは、
//! まだ当てていないと分かる（どこで止まっても、残りは次の同期で当たる）。通信には依存しないので、ここだけでテストできる。

use std::collections::{HashMap, HashSet};

use raid_room_core::{Member, Plan, SkillBook, is_slot_name};
use serde::{Deserialize, Serialize};

use crate::canon::{Canon, Person, Seat};
use crate::layout::{Grid, HeadEdit, IN_MEMBERS, IN_MITIGATION, Kept, Line, Notice, SheetEdits, cell_str, kept_line, rehomed, whose};
use crate::member_view::{EMPTY_SLOT, SlotRow, apply_slots, has_job, job_text};

/// 「メンバー」タブの見出し。左の2列（人の ID と書き出したときの値）は非表示
pub const ROSTER_HEADERS: [&str; 4] = ["ID", "書き出し", "名前", "ジョブ"];
pub const R_ID: usize = 0;
pub const R_SNAP: usize = 1;
pub const R_NAME: usize = 2;
pub const R_JOB: usize = 3;

/// 部屋の人1人。名前とジョブは、シートの今（人が直したまま）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub id: String,
    /// 今の行（タブになければ None）
    at: Option<usize>,
    /// 空なら、人が消した（すべての軽減表から外れるまで残る）
    pub name: String,
    pub job: String,
}

/// 書き出したときの値（隠し列に JSON で書く）
#[derive(Serialize, Deserialize)]
struct RowSnap {
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "j")]
    job: String,
}

impl Row {
    pub fn snapshot(&self) -> String {
        serde_json::to_string(&RowSnap { name: self.name.clone(), job: self.job.clone() }).unwrap_or_default()
    }
}

/// アプリで名前を直した人（前の名前, 新しい名前）。前回の同期で部屋にいた人（`before`）の名前にした枠は、交代なので入れない
pub fn app_renames(before: &[Person], base: &Plan, plan: &Plan) -> Vec<(String, String)> {
    let mut out = base.renames_to(plan);
    out.retain(|(_, new)| !before.iter().any(|p| p.name == *new));
    out
}

/// 手元の日程の名前が、今のだれの名前になったか（手元の名前, 今の名前）。`before` と `now` は、前回と今回の同期の部屋のメンバー。
/// `mine` は、そのあいだにアプリで直した名前（[`app_renames`]）。手元の日程には、前の名前と新しい名前のどちらもありうる
/// （途中で止まった同期のあとは、まだ書いていない軽減表で直した名前が、前のままになっている）
pub fn people_renames(before: &[Person], mine: &[(String, String)], now: &[Person]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for p in before {
        let Some(n) = now.iter().find(|n| n.id == p.id && !n.name.is_empty()) else { continue };
        let new = mine.iter().filter(|(old, _)| *old == p.name).map(|x| &x.1);
        out.extend(new.chain([&p.name]).filter(|old| **old != n.name).map(|old| (old.clone(), n.name.clone())));
    }
    out
}

/// アプリで部屋の人を入れた枠の、入った人。ID は、もう部屋にいない人なら空
#[derive(Debug, Clone, PartialEq)]
struct Swap {
    person: String,
    name: String,
}

/// 部屋のメンバーと、軽減表の枠
#[derive(Debug, Default)]
pub struct Roster {
    /// この順に書く
    pub rows: Vec<Row>,
    /// すべての軽減表の枠
    seats: Vec<Seat>,
    /// タブの編集のうち、軽減表によらないもの
    pub edits: SheetEdits,
    /// 前に正本に書いた人
    before: Vec<Person>,
    /// 足す人の ID の末尾
    salt: String,
    /// アプリで部屋の人を入れた枠（枠の ID → 人）
    swaps: HashMap<String, Swap>,
}

impl Roster {
    /// 正本と、「メンバー」タブ（あれば）から読む。タブの見出しが見つからなければ Err（理由）
    pub fn read(canon: &Canon, grid: Option<&Grid>, salt: &str) -> Result<Roster, String> {
        let mut out = Roster { before: canon.read_people(), seats: canon.seats(), salt: salt.into(), ..Default::default() };
        let seen = grid.map(|g| out.read_rows(g)).transpose()?.unwrap_or_default();
        // タブにない人（行ごと消された、タブを作り直す）。前の人のあとに
        let mut left = 0;
        for p in out.before.clone() {
            left = match out.rows.iter().position(|r| r.id == p.id) {
                Some(i) => i + 1,
                None => {
                    if grid.is_some() && !seen.contains(&p.id) {
                        out.edits.deleted_rows.push((IN_MEMBERS, p.id.clone()));
                    }
                    out.rows.insert(left, Row { id: p.id, at: None, name: p.name, job: p.job });
                    left + 1
                }
            };
        }
        out.seat_everyone();
        Ok(out)
    }

    /// タブの行を読む。返すのは、行のあった人の ID（中身が読めなくても）
    fn read_rows(&mut self, grid: &Grid) -> Result<HashSet<String>, String> {
        let head: Vec<String> = grid.first().map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
        let cols: Option<Vec<usize>> = ROSTER_HEADERS.iter().map(|h| head.iter().position(|x| x == h)).collect();
        let Some(c) = cols else {
            return Err("メンバーのタブの見出しが見つかりません".into());
        };
        let get = |r: usize, i: usize| grid[r].get(c[i]).map(cell_str).unwrap_or_default();
        let line = |r: usize| Line {
            id: get(r, R_ID),
            now: vec![get(r, R_NAME), get(r, R_JOB)],
            was: serde_json::from_str::<RowSnap>(&get(r, R_SNAP)).ok().map(|s| vec![s.name, s.job]),
        };
        let lines: Vec<Line> = (0..grid.len()).map(|r| if r == 0 { Line::default() } else { line(r) }).collect();
        let owners = whose(&lines, 1);
        self.edits.adopted = rehomed(&lines, &owners).map(|(r, id)| (IN_MEMBERS, r, id)).collect();
        for r in 1..grid.len() {
            let owner = owners[r];
            let (name, job) = (get(r, R_NAME), get(r, R_JOB));
            let same = owner.from.is_some_and(|j| lines[j].was.as_ref() == Some(&lines[r].now));
            let id = owner.from.filter(|_| !owner.copy).map(|j| lines[j].id.clone());
            if let Some(id) = id {
                if let Some(was) = self.before.iter().find(|p| p.id == id) {
                    // ほかの人と同じ名前にはできない（出欠や対象を取り違える）
                    let others = |x: &usize| *x != r && get(*x, R_NAME) == name && owners[*x].from.is_some();
                    let taken = name != was.name && !name.is_empty() && (1..grid.len()).any(|x| others(&x));
                    let mut row = Row { id, at: Some(r), name, job };
                    if taken {
                        let why = format!("「{}」という名前の人がもういるので、変えませんでした", row.name);
                        self.edits.warnings.push(Notice::row(IN_MEMBERS, r, &why));
                        let (key, value) = (ROSTER_HEADERS[R_NAME].into(), std::mem::replace(&mut row.name, was.name.clone()));
                        self.edits.kept.push(Kept::Cell { row_id: row.id.clone(), key, value, reason: why });
                    }
                    self.rows.push(row);
                    continue;
                }
                if same {
                    continue; // 部屋から外れた人の、前の行
                }
            }
            let mut warn = |why: String| self.edits.warnings.push(Notice::row(IN_MEMBERS, r, why));
            if owner.copy && same {
                warn(format!(
                    "「{name}」の行がコピーされています。元の行と同じなので、追加しませんでした（人を追加するときは、名前を変えてください）"
                ));
                continue;
            }
            let mut keep = |why: &str| {
                let skip = [ROSTER_HEADERS[R_ID], ROSTER_HEADERS[R_SNAP]];
                self.edits.kept.extend(kept_line(IN_MEMBERS, &head, r, &grid[r], &skip, why));
            };
            if name.is_empty() {
                if !owner.copy && !job.is_empty() {
                    warn("名前がないので、追加しませんでした".into());
                    keep("名前がないので、追加していません。名前を書いてください");
                }
                continue;
            }
            if (1..grid.len()).any(|x| x != r && get(x, R_NAME) == name && (owners[x].from.is_some() || x < r)) {
                warn(format!("「{name}」はもういるので、追加しませんでした"));
                keep("同じ名前の人がもういるので、追加していません。別の人なら、名前を変えてください");
                continue;
            }
            let job = if job.is_empty() { EMPTY_SLOT.into() } else { job };
            let id = self.new_id();
            self.edits.adopted.push((IN_MEMBERS, r, id.clone()));
            self.edits.added += 1;
            self.rows.push(Row { id, at: Some(r), name, job });
        }
        Ok(lines.into_iter().map(|l| l.id).collect())
    }

    /// まだ使っていない、人の ID
    fn new_id(&self) -> String {
        let used = |id: &String| self.rows.iter().any(|r| r.id == *id) || self.before.iter().any(|p| p.id == *id);
        (self.rows.len()..).map(|n| format!("u{n}{}", self.salt)).find(|id| !used(id)).unwrap_or_default()
    }

    /// だれのものか決まっていない枠（前の版のシート）を、同じ名前の人のものにする。いなければ人を足す
    fn seat_everyone(&mut self) {
        let mut left = 0;
        for i in 0..self.seats.len() {
            let seat = self.seats[i].clone();
            let at = self.rows.iter().position(|r| r.id == seat.person).unwrap_or_else(|| {
                let at = self.free(&seat.plan, &seat.name).unwrap_or_else(|| self.insert(left, &seat.name, &seat.job));
                self.seats[i].person = self.rows[at].id.clone();
                self.seats[i].own = self.rows[at].job != seat.job;
                at
            });
            left = at + 1;
        }
    }

    /// その名前で、この軽減表に枠のない人
    fn free(&self, plan: &str, name: &str) -> Option<usize> {
        let seated = |r: &Row| self.seats.iter().any(|s| s.plan == plan && s.person == r.id);
        self.rows.iter().position(|r| !name.is_empty() && r.name == name && !seated(r))
    }

    fn insert(&mut self, at: usize, name: &str, job: &str) -> usize {
        let at = at.min(self.rows.len());
        let row = Row { id: self.new_id(), at: None, name: name.into(), job: job.into() };
        self.rows.insert(at, row);
        at
    }

    fn row(&self, id: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.id == id)
    }

    /// 見出しに書かれた「名前 ジョブ」の人と、ジョブ（名前だけなら None）
    fn chosen(&self, text: &str) -> Result<(String, Option<String>), String> {
        // 同じ同期で名前を直した人は、前の名前でも探す
        let names = self.rows.iter().map(|r| (&r.id, &r.name)).chain(self.before.iter().map(|p| (&p.id, &p.name)));
        let fits = |n: &str| text.strip_prefix(n).filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
        let found =
            names.filter(|(id, n)| !n.is_empty() && self.row(id).is_some()).filter_map(|(id, n)| Some((n.len(), id, fits(n)?.trim())));
        let Some((_, id, job)) = found.max_by_key(|x| x.0) else {
            return Err(format!("「{text}」は部屋のメンバーにいないので、変えませんでした。先に「メンバー」のシートに追加してください"));
        };
        match (job, job_text(job)) {
            ("", _) => Ok((id.clone(), None)),
            (_, Some(j)) => Ok((id.clone(), Some(j))),
            _ => Err(format!("ジョブ「{job}」が読めないので、変えませんでした")),
        }
    }

    /// 人の編集（「メンバー」タブの直しと、軽減表の見出し `heads`）を、軽減表に当てる。もう当ててあるものには何もしない
    pub fn apply(&mut self, plan_id: &str, plan: &mut Plan, book: &SkillBook, heads: &[HeadEdit]) -> SheetEdits {
        let mut out = SheetEdits::default();
        let seats: Vec<Seat> = self.seats.iter().filter(|s| s.plan == plan_id).cloned().collect();
        // 枠ごとの、入る人・この軽減表だけのジョブ・外すか
        let mut to: Vec<(String, Option<String>, bool)> = seats.iter().map(|s| (s.person.clone(), None, false)).collect();
        let mut add: Vec<(usize, String, Option<String>)> = Vec::new();
        for h in heads {
            let seat = h.member.as_ref().and_then(|m| seats.iter().position(|s| s.member == *m));
            match (self.chosen(&h.text), seat) {
                (_, Some(i)) if h.text.is_empty() => to[i].2 = true,
                (Ok((person, job)), Some(i)) => to[i] = (person, job, false),
                (Ok((person, job)), None) if h.member.is_none() => add.push((h.col, person, job)),
                (Ok(_), None) => {}
                (Err(why), _) => {
                    out.warnings.push(Notice::cell(IN_MITIGATION, 0, h.col, &why));
                    out.kept.push(Kept::Head { member: h.member.clone(), value: h.text.clone(), reason: why });
                }
            }
        }
        // 同じ人は、1つの軽減表に1人だけ
        let name = |id: &str| self.row(id).map(|r| r.name.clone()).unwrap_or_default();
        let twice = |col: Option<usize>, id: &str| {
            let why = format!("「{}」はもうこの軽減表に参加しているので、変えませんでした", name(id));
            col.map_or_else(|| Notice::from(why.clone()), |c| Notice::cell(IN_MITIGATION, 0, c, &why))
        };
        while let Some(i) = (0..to.len()).find(|i| {
            let me = &to[*i];
            me.0 != seats[*i].person && !me.2 && (0..to.len()).any(|k| k != *i && !to[k].2 && to[k].0 == me.0)
        }) {
            let col = heads.iter().find(|h| h.member.as_ref() == Some(&seats[i].member)).map(|h| h.col);
            out.warnings.push(twice(col, &to[i].0));
            to[i] = (seats[i].person.clone(), None, false);
        }
        let mut slots = Vec::new();
        for (seat, (person, job, off)) in seats.iter().zip(&to) {
            let Some(row) = self.row(person) else { continue };
            let usual = (person != &seat.person || !seat.own).then(|| job_text(&row.job)).flatten();
            slots.push(SlotRow {
                at: row.at,
                id: seat.member.clone(),
                was: Some((seat.name.clone(), seat.job.clone())),
                swapped: person != &seat.person,
                name: row.name.clone(),
                job: (!off).then(|| job.clone().or(usual).unwrap_or_else(|| seat.job.clone())),
            });
        }
        let old = slots.len();
        let mut joined = Vec::new();
        for (col, person, job) in add {
            if to.iter().any(|t| t.0 == person && !t.2) || joined.contains(&person) {
                out.warnings.push(twice(Some(col), &person));
                continue;
            }
            let Some(row) = self.row(&person) else { continue };
            let job = job.or_else(|| job_text(&row.job)).unwrap_or_else(|| EMPTY_SLOT.into());
            slots.push(SlotRow { at: None, id: String::new(), was: None, swapped: false, name: row.name.clone(), job: Some(job) });
            joined.push(person);
        }
        let added = apply_slots(plan, book, &slots, &mut out);
        for (seat, (person, ..)) in seats.iter().zip(to) {
            if let Some(s) = self.seats.iter_mut().find(|s| s.plan == plan_id && s.member == seat.member) {
                s.person = person;
            }
        }
        for (i, member) in added {
            self.seats.push(Seat { plan: plan_id.into(), member, person: joined[i - old].clone(), ..Default::default() });
        }
        out
    }

    /// アプリで部屋の人を入れた枠を覚え、名前をその人の今の名前にそろえる（ほかの人がその間に直していることがある。
    /// そのままだと、前からの人の名前を直したように見える）。軽減表を合わせる前に呼ぶ。`before` は前回の同期の部屋の人、`remote` はシートの今
    pub fn follow_swaps(&mut self, before: &[Person], base: Option<&mut Plan>, local: &mut Plan, remote: Option<&Plan>) -> Vec<String> {
        let mut told = Vec::new();
        let now = |rows: &[Row], name: &str| {
            let p = before.iter().find(|p| p.name == name)?;
            let row = rows.iter().find(|r| r.id == p.id && !r.name.is_empty());
            Some(Swap { person: row.map(|r| r.id.clone()).unwrap_or_default(), name: row.map_or(name, |r| &r.name).to_string() })
        };
        let was: HashMap<String, Member> = base.iter().flat_map(|b| &b.members).map(|m| (m.id.clone(), m.clone())).collect();
        let moved: HashSet<String> =
            local.members.iter().filter(|m| was.get(&m.id).is_none_or(|w| w.name != m.name)).map(|m| m.id.clone()).collect();
        let left: HashSet<String> = was.keys().filter(|id| local.member(id).is_none()).cloned().collect();
        for m in local.members.iter_mut().filter(|m| moved.contains(&m.id)) {
            let Some(swap) = now(&self.rows, &m.name) else { continue };
            // その間に、シートでほかの枠に入っていた
            let there = remote.is_some_and(|r| {
                r.members.iter().any(|x| x.name == swap.name && x.id != m.id && !moved.contains(&x.id) && !left.contains(&x.id))
            });
            if let Some(w) = was.get(&m.id).filter(|_| there) {
                told.push(format!("「{}」は、シートでもうこの軽減表に参加していたので、「{}」との交代をやめました", swap.name, w.name));
                *m = w.clone();
                continue;
            }
            m.name = swap.name.clone();
            self.swaps.insert(m.id.clone(), swap);
        }
        // 前からの人の名前もシートで直されていたら、その改名とはぶつからない
        for m in base.into_iter().flat_map(|b| &mut b.members).filter(|m| self.swaps.contains_key(&m.id)) {
            m.name = now(&self.rows, &m.name).map_or(std::mem::take(&mut m.name), |s| s.name);
        }
        told
    }

    /// アプリの変更と合わせたあとの軽減表（`merged`）を、部屋のメンバーに書き込む。
    /// `remote` は合わせる前のシートの今（[`Self::apply`] のあと。新しい軽減表なら None）
    pub fn settle(&mut self, plan_id: &str, remote: Option<&Plan>, merged: &Plan) {
        let old: Vec<Seat> = self.seats.extract_if(.., |s| s.plan == plan_id).collect();
        let was = |id: &str| old.iter().find(|s| s.member == id).map(|s| s.person.clone());
        // アプリで名前を変えた枠・足した枠
        let renamed = |id: &str, name: &str| remote.and_then(|r| r.member(id)).is_none_or(|m| m.name != name);
        let mut who: HashMap<&str, String> = HashMap::new();
        // アプリで部屋の人を入れた枠。相手が部屋から外していた人は、また足す
        let mut back: HashSet<&str> = HashSet::new();
        for m in &merged.members {
            let Some(s) = self.swaps.get(&m.id).filter(|s| s.name == m.name) else { continue };
            let row = self.row(&s.person).or_else(|| self.rows.iter().find(|r| r.name == s.name));
            match row.filter(|r| !who.values().any(|p| *p == r.id)) {
                Some(r) => drop(who.insert(&m.id, r.id.clone())),
                None => drop(back.insert(&m.id)),
            }
        }
        for m in &merged.members {
            if !who.contains_key(m.id.as_str())
                && !back.contains(m.id.as_str())
                && let Some(p) = was(&m.id).filter(|p| !renamed(&m.id, &m.name) && !who.values().any(|x| x == p))
            {
                who.insert(&m.id, p);
            }
        }
        // 部屋にいる人の名前にしたなら、その人と交代した
        for m in &merged.members {
            if !who.contains_key(m.id.as_str())
                && !back.contains(m.id.as_str())
                && let Some(r) = self.rows.iter().find(|r| !m.name.is_empty() && r.name == m.name && !who.values().any(|p| *p == r.id))
            {
                who.insert(&m.id, r.id.clone());
            }
        }
        // そうでなければ、その人の名前を直した
        for m in &merged.members {
            if !who.contains_key(m.id.as_str())
                && !back.contains(m.id.as_str())
                && let Some(p) = was(&m.id).filter(|p| !who.values().any(|x| x == p))
            {
                who.insert(&m.id, p);
            }
        }
        // 新しい人は、この軽減表で隣にいる人の近くに。だれも部屋にいなければ、いちばん下に
        let first = merged.members.iter().find_map(|m| self.rows.iter().position(|r| Some(&r.id) == who.get(m.id.as_str())));
        let mut left = first.unwrap_or(self.rows.len());
        for m in &merged.members {
            let label = m.job_label();
            let known = who.get(m.id.as_str()).and_then(|p| self.rows.iter().position(|r| r.id == *p));
            let at = known.unwrap_or_else(|| self.insert(left, &m.name, &label));
            left = at + 1;
            if !m.name.is_empty() {
                self.rows[at].name = m.name.clone();
            }
            let person = self.rows[at].id.clone();
            self.seats.push(Seat { plan: plan_id.into(), member: m.id.clone(), name: m.name.clone(), job: label, person, own: false });
        }
        // アプリで最後の枠を消した人は、部屋からも外す（アプリには、部屋から外す操作がほかにない）。シートで外しただけなら残る
        let by_app = |s: &&Seat| merged.member(&s.member).is_none() && remote.is_some_and(|r| r.member(&s.member).is_some());
        let gone: Vec<&String> = old.iter().filter(by_app).map(|s| &s.person).collect();
        let seated: HashSet<&String> = self.seats.iter().map(|s| &s.person).collect();
        // 取り込みで全部の枠が入れ替わったときは、外したのではない
        let gone = if old.iter().any(|s| merged.member(&s.member).is_some()) { gone } else { Vec::new() };
        // ジョブも決まっていない枠の名前（「枠9」など）を、アプリで部屋の人に変えたときも
        let open = |r: &Row| old.iter().any(|s| s.person == r.id) && !has_job(&r.job) && is_slot_name(&r.name);
        self.rows.retain(|r| seated.contains(&r.id) || !(gone.contains(&&r.id) || r.name.is_empty() || open(r)));
        self.usual_jobs(plan_id);
    }

    /// ふだんのジョブ: どの軽減表でも使っていなければ、いちばん多いものにする。それと違うジョブの枠に、印を付ける
    fn usual_jobs(&mut self, synced: &str) {
        for r in &mut self.rows {
            // まだ当てていない軽減表は、ふだんのジョブになる
            let jobs: Vec<&String> =
                self.seats.iter().filter(|s| s.person == r.id).map(|s| if s.own || s.plan == synced { &s.job } else { &r.job }).collect();
            if !jobs.is_empty() && !jobs.contains(&&r.job) && (r.job.is_empty() || job_text(&r.job).is_some()) {
                let count = |j: &&&String| jobs.iter().filter(|x| x == j).count();
                r.job = jobs.iter().rev().max_by_key(count).map(|j| (*j).clone()).unwrap_or_default();
            }
            let usual = job_text(&r.job);
            for s in self.seats.iter_mut().filter(|s| s.person == r.id) {
                s.own = usual.as_ref().is_some_and(|j| *j != s.job) && (s.own || s.plan == synced);
            }
        }
    }

    /// 「メンバー」の直しがまだ当たっていない軽減表
    pub fn pending(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in &self.seats {
            let late = self.row(&s.person).is_some_and(|r| r.name != s.name || (!s.own && job_text(&r.job).is_some_and(|j| j != s.job)));
            if late && !out.contains(&s.plan) {
                out.push(s.plan.clone());
            }
        }
        out
    }

    /// 正本に書く
    pub fn write(&self, canon: &mut Canon) {
        canon.write_people(&self.people());
        canon.write_seats(&self.seats);
    }

    pub fn people(&self) -> Vec<Person> {
        self.rows.iter().map(|r| Person { id: r.id.clone(), name: r.name.clone(), job: r.job.clone() }).collect()
    }

    /// 名前の変わった人（前の名前, 今の名前）。出欠の名前もそろえるため。まだ正本に人がいないシートなら None
    pub fn renames(&self) -> Option<Vec<(String, String)>> {
        let now =
            |p: &&Person| self.row(&p.id).filter(|r| !r.name.is_empty() && r.name != p.name).map(|r| (p.name.clone(), r.name.clone()));
        (!self.before.is_empty()).then(|| self.before.iter().filter_map(|p| now(&p)).collect())
    }

    /// 部屋の人の名前（日程の列）
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.rows.iter().filter(|r| !r.name.is_empty()) {
            if !out.contains(&r.name) {
                out.push(r.name.clone());
            }
        }
        out
    }

    /// 参加者の見出しで選べるもの（「名前 ジョブ」）
    pub fn choices(&self) -> Vec<String> {
        self.rows.iter().filter(|r| !r.name.is_empty()).map(|r| format!("{} {}", r.name, r.job)).collect()
    }

    /// 読めないジョブの書かれたセル。書かれたまま残し、理由を書く
    pub fn unread(&self) -> Vec<Kept> {
        let odd = self.rows.iter().filter(|r| !r.job.is_empty() && job_text(&r.job).is_none());
        let reason = "ジョブが読めないので、変えませんでした。一覧から選んでください";
        let key = ROSTER_HEADERS[R_JOB];
        odd.map(|r| Kept::Cell { row_id: r.id.clone(), key: key.into(), value: r.job.clone(), reason: reason.into() }).collect()
    }
}
