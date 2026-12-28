//! 部屋に1つの「メンバー」のタブ（名前と、メイン・サブのジョブ。docs/specs/sheet-sync.md の 4・5.12）。
//!
//! 部屋の人は、タブの1行。軽減表の枠（ジョブの列）とは結び付けない。日程の出欠とは、名前で結ぶ。
//! アプリの変更との合わせは [`crate::people`]。通信には依存しないので、ここだけでテストできる。

use std::collections::HashSet;

use raid_room_core::job::{job_name, job_named};
use raid_room_core::{MAX_JOBS, Person, is_slot_name, is_undecided, people_from_older};
use serde::{Deserialize, Serialize};

use crate::canon::Canon;
use crate::layout::{Grid, IN_MEMBERS, Kept, Line, Notice, SheetEdits, cell_str, kept_line, rehomed, whose};
use crate::people::merge_people;

/// 「メンバー」タブの見出し。左の2列（人の ID と書き出したときの値）は非表示
pub const ROSTER_HEADERS: [&str; 6] = ["ID", "書き出し", "名前", "ジョブ", "サブ1", "サブ2"];
pub const R_ID: usize = 0;
pub const R_SNAP: usize = 1;
pub const R_NAME: usize = 2;
/// ジョブの列（メイン）。サブの列は、このあとに [`MAX_JOBS`] まで
pub const R_JOB: usize = 3;
const _: () = assert!(ROSTER_HEADERS.len() == R_JOB + MAX_JOBS);

/// 部屋の人1人
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    /// 今の行（タブになければ None）
    at: Option<usize>,
    /// 名前とジョブ。読めないジョブは、書かれたまま
    pub person: Person,
}

/// 書き出したときの値（隠し列に JSON で書く）
#[derive(Serialize, Deserialize)]
struct RowSnap {
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "j")]
    job: String,
    #[serde(rename = "s", default)]
    subs: Vec<String>,
}

/// 名前とジョブの、タブの列の並び（`R_NAME` から）
fn cells(name: &str, job: &str, subs: &[String]) -> Vec<String> {
    let subs = (0..MAX_JOBS - 1).map(|i| subs.get(i).cloned().unwrap_or_default());
    [name.to_string(), job.to_string()].into_iter().chain(subs).collect()
}

/// ジョブの欄の文字を、ジョブの名前に。前の版の「空き」「タンク（未定）」は、決めていない（空）。読めなければ書かれたまま
fn job_cell(text: &str) -> String {
    match job_named(text).and_then(job_name) {
        Some(n) => n.into(),
        None if is_undecided(text) => String::new(),
        None => text.into(),
    }
}

fn person(id: String, cells: &[String]) -> Person {
    let mut jobs = cells[1..].iter().map(|c| job_cell(c));
    let job = jobs.next().unwrap_or_default();
    let mut subs: Vec<String> = Vec::new();
    for j in jobs.filter(|j| !j.is_empty() && *j != job) {
        if !subs.contains(&j) {
            subs.push(j);
        }
    }
    Person { id, name: cells[0].clone(), job, subs }
}

impl Row {
    pub fn snapshot(&self) -> String {
        let p = &self.person;
        serde_json::to_string(&RowSnap { name: p.name.clone(), job: p.job.clone(), subs: p.subs.clone() }).unwrap_or_default()
    }

    /// 名前とジョブの、タブに書く文字（`R_NAME` から）
    pub fn cells(&self) -> Vec<String> {
        cells(&self.person.name, &self.person.job, &self.person.subs)
    }
}

/// 部屋のメンバー
#[derive(Debug, Default)]
pub struct Roster {
    /// この順に書く
    pub rows: Vec<Row>,
    /// タブの編集
    pub edits: SheetEdits,
    /// 前に正本に書いた人
    before: Vec<Person>,
    /// 足す人の ID の末尾
    salt: String,
}

impl Roster {
    /// 正本と、「メンバー」タブ（あれば）から読む。タブの見出しが見つからなければ Err（理由）
    pub fn read(canon: &Canon, grid: Option<&Grid>, salt: &str) -> Result<Roster, String> {
        let mut out = Roster { before: people_before(canon, salt), salt: salt.into(), ..Default::default() };
        let seen = grid.map(|g| out.read_rows(g)).transpose()?.unwrap_or_default();
        // 名前を消した人は、部屋から外れる
        let gone: HashSet<String> = out.rows.iter().filter(|r| r.person.name.is_empty()).map(|r| r.person.id.clone()).collect();
        out.edits.removed += gone.len();
        out.rows.retain(|r| !r.person.name.is_empty());
        // タブにない人（行ごと消された、タブを作り直す）。前の人のあとに
        let mut left = 0;
        for p in out.before.clone().into_iter().filter(|p| !gone.contains(&p.id)) {
            left = match out.rows.iter().position(|r| r.person.id == p.id) {
                Some(i) => i + 1,
                None => {
                    if grid.is_some() && !seen.contains(&p.id) {
                        out.edits.deleted_rows.push((IN_MEMBERS, p.id.clone()));
                    }
                    out.rows.insert(left, Row { at: None, person: p });
                    left + 1
                }
            };
        }
        Ok(out)
    }

    /// タブの行を読む。返すのは、行のあった人の ID（中身が読めなくても）
    fn read_rows(&mut self, grid: &Grid) -> Result<HashSet<String>, String> {
        let head: Vec<String> = grid.first().map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
        let cols: Vec<Option<usize>> = ROSTER_HEADERS.iter().map(|h| head.iter().position(|x| x == h)).collect();
        // サブの列は、前の版のタブにはない
        if cols[..=R_JOB].contains(&None) {
            return Err("メンバーのタブの見出しが見つかりません".into());
        }
        let get = |r: usize, i: usize| cols[i].and_then(|c| grid[r].get(c)).map(cell_str).unwrap_or_default();
        let line = |r: usize| Line {
            id: get(r, R_ID),
            now: (R_NAME..ROSTER_HEADERS.len()).map(|i| get(r, i)).collect(),
            was: serde_json::from_str::<RowSnap>(&get(r, R_SNAP)).ok().map(|s| cells(&s.name, &s.job, &s.subs)),
        };
        let lines: Vec<Line> = (0..grid.len()).map(|r| if r == 0 { Line::default() } else { line(r) }).collect();
        let owners = whose(&lines, 1);
        self.edits.adopted = rehomed(&lines, &owners).map(|(r, id)| (IN_MEMBERS, r, id)).collect();
        for r in 1..grid.len() {
            let owner = owners[r];
            let name = get(r, R_NAME);
            let same = owner.from.is_some_and(|j| lines[j].was.as_ref() == Some(&lines[r].now));
            let id = owner.from.filter(|_| !owner.copy).map(|j| lines[j].id.clone());
            if let Some(id) = id {
                if let Some(was) = self.before.iter().find(|p| p.id == id) {
                    // ほかの人と同じ名前にはできない（出欠や対象を取り違える）
                    let others = |x: &usize| *x != r && get(*x, R_NAME) == name && owners[*x].from.is_some();
                    let taken = name != was.name && !name.is_empty() && (1..grid.len()).any(|x| others(&x));
                    let mut row = Row { at: Some(r), person: person(id, &lines[r].now) };
                    if taken {
                        let why = format!("「{name}」という名前の人がもういるので、変えませんでした");
                        self.edits.warnings.push(Notice::row(IN_MEMBERS, r, &why));
                        let (key, value) = (ROSTER_HEADERS[R_NAME].into(), std::mem::replace(&mut row.person.name, was.name.clone()));
                        self.edits.kept.push(Kept::Cell {
                            tab: IN_MEMBERS,
                            row: row.at,
                            row_id: row.person.id.clone(),
                            key,
                            value,
                            reason: why,
                        });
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
                if !owner.copy && lines[r].now.iter().any(|c| !c.is_empty()) {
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
            let id = self.new_id();
            self.edits.adopted.push((IN_MEMBERS, r, id.clone()));
            self.edits.added += 1;
            self.rows.push(Row { at: Some(r), person: person(id, &lines[r].now) });
        }
        Ok(lines.into_iter().map(|l| l.id).collect())
    }

    /// まだ使っていない、人の ID
    fn new_id(&self) -> String {
        let used = |id: &String| self.rows.iter().map(|r| &r.person).chain(&self.before).any(|p| p.id == *id);
        (self.rows.len()..).map(|n| format!("u{n}{}", self.salt)).find(|id| !used(id)).unwrap_or_default()
    }

    /// アプリの人（`local`）と、前回の同期の人（`base`）を合わせる。返すのは知らせ
    pub fn merge(&mut self, base: &[Person], local: &[Person]) -> Vec<String> {
        let (merged, notes) = merge_people(base, local, &self.people());
        let place = |id: &str| self.rows.iter().find(|r| r.person.id == id).and_then(|r| r.at);
        self.rows = merged.into_iter().map(|p| Row { at: place(&p.id), person: p }).collect();
        notes
    }

    /// 正本に書く
    pub fn write(&self, canon: &mut Canon) {
        canon.write_people(&self.people());
    }

    pub fn people(&self) -> Vec<Person> {
        self.rows.iter().map(|r| r.person.clone()).collect()
    }

    /// 部屋の人の名前（日程の列）
    pub fn names(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.person.name.clone()).collect()
    }

    /// 名前の変わった人（前の名前, 今の名前）。出欠の名前もそろえるため
    pub fn renames(&self) -> Vec<(String, String)> {
        raid_room_core::people_renames(&self.before, &self.people())
    }

    /// 読めないジョブの書かれたセル（人の行、列、書かれた文字）
    fn odd_jobs(&self) -> impl Iterator<Item = (&Row, usize, String)> {
        let odd = |(c, v): &(usize, String)| *c >= R_JOB && !v.is_empty() && job_named(v).is_none();
        self.rows.iter().flat_map(move |r| (R_NAME..).zip(r.cells()).filter(odd).map(move |(c, v)| (r, c, v)))
    }

    /// 読めないジョブは、書かれたまま残し、理由を書く
    pub fn unread(&self) -> Vec<Kept> {
        let kept = |(r, c, value): (&Row, usize, String)| Kept::Cell {
            tab: IN_MEMBERS,
            row: r.at,
            row_id: r.person.id.clone(),
            key: ROSTER_HEADERS[c].into(),
            value,
            reason: "ジョブが読めません。一覧から選んでください".into(),
        };
        self.odd_jobs().map(kept).collect()
    }

    /// 読めないジョブの知らせ（シートを見ていない人にも伝わるように、アプリに出す）
    pub fn unread_notices(&self) -> Vec<Notice> {
        let told = |(r, c, value): (&Row, usize, String)| {
            let why = format!("「{}」のジョブ「{value}」が読めません。一覧から選んでください", r.person.name);
            r.at.map_or_else(|| Notice::tab(IN_MEMBERS, why.clone()), |at| Notice::cell(IN_MEMBERS, at, c, why.clone()))
        };
        self.odd_jobs().map(told).collect()
    }
}

/// 前に正本に書いた人。前の版のシートは、今の形にして読む
fn people_before(canon: &Canon, salt: &str) -> Vec<Person> {
    let mut out = canon.read_people();
    if canon.schema() < 2 {
        // 部屋のメンバーがなく、名前は軽減表の枠にだけあった
        let names = canon.member_names().into_iter().filter(|n| !is_slot_name(n)).enumerate();
        out = names.map(|(i, name)| Person { id: format!("u{i}{salt}"), name, ..Default::default() }).collect();
    }
    if canon.schema() < 3 {
        // だれも入っていない枠にも、人がいた
        out = people_from_older(out);
        out.retain(|p| !p.name.is_empty() && !(p.job.is_empty() && is_slot_name(&p.name)));
        out.iter_mut().for_each(|p| p.job = job_cell(&p.job));
    }
    out
}
