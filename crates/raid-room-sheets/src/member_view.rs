//! 「メンバー」タブのジョブの欄と、枠への当て方（docs/specs/sheet-sync.md の 4・5.2）。タブの形は [`crate::roster`]。
//! 前の版の、軽減表ごとの「メンバー」タブを読むのもここ。
//! 通信には依存しないので、ここだけでテストできる。

use std::collections::HashSet;

use raid_room_core::job::{Role, all_jobs, job_name, role_of};
use raid_room_core::{Member, Plan, SkillBook, SlotRole};
use serde::{Deserialize, Serialize};

use crate::layout::{Grid, IN_MEMBERS, Line, Notice, SheetEdits, cell_str, whose};

/// 前の版のタブの見出し。左の2列（枠の ID と書き出したときの値）は非表示
pub const MEMBER_HEADERS: [&str; 4] = ["ID", "書き出し", "名前", "ジョブ"];
pub const M_ID: usize = 0;
pub const M_SNAP: usize = 1;
pub const M_NAME: usize = 2;
pub const M_JOB: usize = 3;
/// 空き枠のジョブの欄
pub(crate) const EMPTY_SLOT: &str = "空き";

/// 書き出したときの値（隠し列に JSON で書く）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct MemberSnap {
    /// 並び順（0始まり）
    #[serde(rename = "i")]
    index: usize,
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "j")]
    job: String,
}

pub fn snapshot(index: usize, m: &Member) -> String {
    serde_json::to_string(&MemberSnap { index, name: m.name.clone(), job: m.job_label() }).unwrap_or_default()
}

/// 枠に入るもの: ジョブか、ジョブ未定のロール（None なら空き枠）
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    Job(&'static str),
    Role(Option<SlotRole>),
}

fn slots() -> impl Iterator<Item = Slot> {
    all_jobs().map(Slot::Job).chain(SlotRole::ALL.into_iter().map(|r| Slot::Role(Some(r)))).chain([Slot::Role(None)])
}

/// ジョブの欄に書く文字（`Member::job_label` と同じ）
fn slot_label(s: Slot) -> String {
    match s {
        Slot::Job(j) => job_name(j).unwrap_or(j).to_string(),
        Slot::Role(Some(r)) => format!("{}（未定）", r.label()),
        Slot::Role(None) => EMPTY_SLOT.to_string(),
    }
}

/// ジョブの欄のプルダウンの値
pub fn job_choices() -> Vec<String> {
    slots().map(slot_label).collect()
}

/// ジョブの欄を読む。略称（PLD）と、「（未定）」のないロールの名前も読む
fn parse_slot(s: &str) -> Option<Slot> {
    slots().find(|x| {
        slot_label(*x) == s
            || match x {
                Slot::Job(j) => j.eq_ignore_ascii_case(s),
                Slot::Role(r) => r.is_some_and(|r| r.label() == s),
            }
    })
}

/// ジョブの欄の文字を、決まった書き方（`Member::job_label` と同じ）に。読めなければ None
pub fn job_text(s: &str) -> Option<String> {
    parse_slot(s).map(slot_label)
}

/// ジョブまで決まっているか
pub fn has_job(s: &str) -> bool {
    matches!(parse_slot(s), Some(Slot::Job(_)))
}

/// ジョブの欄の文字の、ロール（色を付けるため）
pub fn role_of_label(s: &str) -> Option<Role> {
    match parse_slot(s)? {
        Slot::Job(j) => role_of(j),
        Slot::Role(r) => r?.role(),
    }
}

/// 枠のジョブを変え、置けなくなって外れたスキルの件数を返す
fn set_slot(plan: &mut Plan, book: &SkillBook, id: &str, slot: Slot) -> usize {
    match slot {
        Slot::Job(j) => plan.set_member_job(book, id, j),
        Slot::Role(r) => plan.set_member_slot_role(book, id, r),
    }
}

/// 枠1つぶんの行（軽減表1つについて、「メンバー」タブに今書かれているもの）
pub struct SlotRow {
    /// 書かれている行（知らせの場所）
    pub at: Option<usize>,
    /// 枠の ID。まだ枠がなければ空
    pub id: String,
    /// 書き出したときの名前とジョブ
    pub was: Option<(String, String)>,
    /// 枠に入る人（部屋の人の ID）。替えなければ None
    pub person: Option<String>,
    pub name: String,
    /// ジョブの欄の文字。この軽減表に参加しないなら None
    pub job: Option<String>,
}

/// 枠の行を軽減表に当てる。足した枠（`rows` の番号, 枠の ID）を返す。同じものを2回当てても結果は同じ
///
/// - 名前・ジョブを直した: 枠を直す（新しいジョブで使えないスキルは外れる。アプリで変えたときと同じ）
/// - 名前を消した・参加をやめた: 枠を消す（その枠のスキルとメモも消える）
/// - 枠のない行: 枠を足す
pub fn apply_slots(plan: &mut Plan, book: &SkillBook, rows: &[SlotRow], out: &mut SheetEdits) -> Vec<(usize, String)> {
    let mut added = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let say = |why: String| row.at.map_or_else(|| Notice::from(why.clone()), |at| Notice::row(IN_MEMBERS, at, why.clone()));
        let name = &row.name;
        let Some((was_name, was_job)) = &row.was else {
            if plan.members.iter().any(|m| m.name == *name) {
                out.warnings.push(say(format!("「{name}」はもういるので、追加しませんでした")));
                continue;
            }
            let new = plan.add_member(name, None);
            let job = row.job.clone().unwrap_or_default();
            match parse_slot(&job) {
                Some(slot) => {
                    set_slot(plan, book, &new, slot);
                }
                None if job.is_empty() => {}
                None => out.warnings.push(say(unreadable_job(&job))),
            }
            added.push((i, new));
            out.added += 1;
            continue;
        };
        let Some(m) = plan.member(&row.id) else { continue }; // ほかで消された枠
        let (old_name, old_job) = (m.name.clone(), m.job_label());
        if (name.is_empty() && !was_name.is_empty()) || row.job.is_none() {
            let skills = plan.placements.iter().filter(|p| p.member_id == row.id).count();
            if plan.remove_member(&row.id) {
                out.removed += 1;
                if skills > 0 {
                    out.dropped.push(format!("「{old_name}」の枠を消したので、スキル {skills}件も外れました"));
                }
                continue;
            }
            out.warnings.push(say("最後の枠は消せません".into()));
        } else if name != was_name && *name != old_name {
            if let Some(p) = &row.person {
                plan.change_person(&row.id, p, name);
            } else if let Some(m) = plan.members.iter_mut().find(|m| m.id == row.id) {
                m.name = name.clone();
            }
            out.changed += 1;
        }
        let Some(job) = row.job.as_ref().filter(|j| *j != was_job && **j != old_job) else { continue };
        match parse_slot(job) {
            Some(slot) => {
                let dropped = set_slot(plan, book, &row.id, slot);
                out.changed += 1;
                if dropped > 0 {
                    let job = slot_label(slot);
                    let what = if row.person.is_some() {
                        format!("「{old_name}」を「{name}（{job}）」に替えた")
                    } else {
                        format!("「{old_name}」を{job}にした")
                    };
                    out.dropped.push(format!("{what}ので、使えないスキル {dropped}件が外れました"));
                }
            }
            None if job.is_empty() => {
                out.warnings.push(say(format!("ジョブが空なので、変えませんでした（決まっていない枠は「{EMPTY_SLOT}」を選んでください）")))
            }
            None => out.warnings.push(say(unreadable_job(job))),
        }
    }
    let mut names = HashSet::new();
    if *out != SheetEdits::default() {
        for m in plan.members.iter().filter(|m| !names.insert(m.name.as_str())) {
            out.warnings.push(
                format!("「{}」という名前の枠が2つあります。スキルの対象や出欠を取り違えないよう、名前を分けてください", m.name).into(),
            );
        }
    }
    added
}

fn unreadable_job(job: &str) -> String {
    format!("ジョブ「{job}」が読めないので、変えませんでした")
}

/// 前の版の「メンバー」タブ（軽減表ごと）の、人の編集を正本のプランに当てる。1度だけ読み、そのあとは部屋の「メンバー」にまとめる。
///
/// ほかのタブは書き出したときの名前でメンバーを指すので、軽減表とコメントを読んだあとに当てる。
/// 見出しが見つからなければ Err（理由）
pub fn apply_member_edits(plan: &mut Plan, book: &SkillBook, grid: &Grid) -> Result<SheetEdits, String> {
    let mut out = SheetEdits::default();
    let head: Vec<String> = grid.first().map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
    let cols: Option<Vec<usize>> = MEMBER_HEADERS.iter().map(|h| head.iter().position(|x| x == h)).collect();
    let Some(c) = cols else {
        return Err("メンバーのタブの見出しが見つかりません".into());
    };
    let get = |row: &Vec<serde_json::Value>, i: usize| row.get(i).map(cell_str).unwrap_or_default();
    let snap_of = |row: &Vec<serde_json::Value>| serde_json::from_str::<MemberSnap>(&get(row, c[M_SNAP])).ok();
    let trace = |row: &Vec<serde_json::Value>| Line {
        id: get(row, c[M_ID]),
        now: vec![get(row, c[M_NAME]), get(row, c[M_JOB])],
        was: snap_of(row).map(|s| vec![s.name, s.job]),
    };
    let lines: Vec<Line> = grid.iter().enumerate().map(|(r, x)| if r == 0 { Line::default() } else { trace(x) }).collect();
    // 中身がどの枠のものか（並べ替えとコピー）
    let owners = whose(&lines, 1);
    let (mut rows, mut places) = (Vec::new(), Vec::new());
    for (ri, row) in grid.iter().enumerate().skip(1) {
        let (name, job) = (get(row, c[M_NAME]), get(row, c[M_JOB]));
        let from = owners[ri].from.filter(|_| !owners[ri].copy);
        let snap = from.and_then(|j| snap_of(&grid[j]));
        let copied = owners[ri].copy && lines[owners[ri].from.unwrap_or(ri)].was.as_ref() == Some(&lines[ri].now);
        if copied || (from.is_none() && name.is_empty()) {
            continue;
        }
        let Some(from) = from else {
            rows.push(SlotRow { at: None, id: String::new(), was: None, person: None, name, job: Some(job) });
            places.push(None);
            continue;
        };
        let Some(snap) = snap else {
            out.warnings.push(format!("メンバーのタブの「{name}」の行は読めないので、取り込んでいません").into());
            continue;
        };
        places.push(Some(snap.index));
        rows.push(SlotRow { at: None, id: lines[from].id.clone(), was: Some((snap.name, snap.job)), person: None, name, job: Some(job) });
    }
    for (i, id) in apply_slots(plan, book, &rows, &mut out) {
        rows[i].id = id;
    }
    let order: Vec<(String, Option<usize>)> = rows.into_iter().map(|r| r.id).zip(places).collect();
    if reordered(&order) {
        // タブにない枠は、今の順のまま後ろに
        plan.members.sort_by_key(|m| order.iter().position(|(id, _)| *id == m.id).unwrap_or(usize::MAX));
        out.changed += 1;
    }
    Ok(out)
}

/// 人が行を並べ替えたか、もとの行より前に足したか（下に足しただけなら、そのまま後ろに付くので並べ替えではない）
fn reordered(order: &[(String, Option<usize>)]) -> bool {
    let last_old = order.iter().rposition(|(_, i)| i.is_some());
    let inserted = order.iter().position(|(_, i)| i.is_none()).is_some_and(|n| last_old.is_some_and(|l| n < l));
    let old: Vec<usize> = order.iter().filter_map(|(_, i)| *i).collect();
    inserted || old.windows(2).any(|w| w[0] > w[1])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use raid_room_core::CommentTarget;
    use serde_json::{Value, json};

    fn plan() -> Plan {
        let mut p = Plan {
            members: vec![Member::with_job("a", "MT", "PLD"), Member::with_job("b", "ST", "WAR"), Member::with_job("c", "H1", "WHM")],
            ..Default::default()
        };
        p.add_placement("b", "reprisal", 10.0);
        p.add_placement("b", "war_shake_it_off", 20.0);
        p.add_comment(CommentTarget::Member { member: "b".into(), time: 5.0 }, "x", "メモ");
        p
    }

    /// 前の版が作った「メンバー」タブの中身
    pub(crate) fn to_grid(p: &Plan) -> Grid {
        let mut g = vec![MEMBER_HEADERS.iter().map(|h| json!(h)).collect::<Vec<Value>>()];
        for (i, m) in p.members.iter().enumerate() {
            g.push(vec![json!(m.id), json!(snapshot(i, m)), json!(m.name), json!(m.job_label())]);
        }
        g.push(vec![json!(""); 4]);
        g
    }

    fn apply(p: &Plan, g: &Grid) -> (Plan, SheetEdits) {
        let mut q = p.clone();
        let e = apply_member_edits(&mut q, &SkillBook::bundled(), g).unwrap();
        (q, e)
    }

    fn names(p: &Plan) -> Vec<&str> {
        p.members.iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn unchanged_tab_is_no_edit_and_every_choice_reads_back() {
        let mut p = plan();
        p.add_member("D1", Some(SlotRole::Dps));
        p.add_member("D2", None);
        let (q, e) = apply(&p, &to_grid(&p));
        assert_eq!(e, SheetEdits::default());
        assert_eq!(q.to_json(), p.to_json());
        for (label, slot) in job_choices().iter().zip(slots()) {
            assert_eq!(parse_slot(label), Some(slot), "{label}");
        }
        assert_eq!(parse_slot("pld"), Some(Slot::Job("PLD")));
        assert!(apply_member_edits(&mut p, &SkillBook::bundled(), &vec![vec![json!("こわれた")]]).is_err());
    }

    /// 名前とジョブを直す。新しいジョブでも使えるスキルは残り、使えないものは外れて知らせる
    #[test]
    fn name_and_job_edits() {
        let p = plan();
        let mut g = to_grid(&p);
        g[1][M_NAME] = json!("タンク1");
        g[2][M_JOB] = json!("暗黒騎士");
        let (q, e) = apply(&p, &g);
        assert_eq!((e.added, e.removed, e.changed), (0, 0, 2));
        assert_eq!((q.members[0].name.as_str(), q.members[1].job.as_str()), ("タンク1", "DRK"));
        let left: Vec<&str> = q.placements.iter().map(|x| x.skill_id.as_str()).collect();
        assert_eq!(left, ["reprisal"]);
        assert_eq!(e.dropped.len(), 1);
        // もう一度当てても同じ
        let (r, e) = apply(&q, &g);
        assert_eq!(e, SheetEdits::default());
        assert_eq!(r.to_json(), q.to_json());
        // 読めないジョブは変えずに残す。空にしただけでは、スキルを外さない
        let mut g = to_grid(&p);
        g[1][M_JOB] = json!("なにか");
        g[2][M_JOB] = json!("");
        let (q, e) = apply(&p, &g);
        assert_eq!((e.warnings.len(), e.kept.len(), e.changed), (2, 0, 0));
        assert_eq!(q.to_json(), p.to_json());
    }

    /// 名前を消すと枠が消える（スキルとメモも）。行ごと消しただけでは消えない。最後の1枠は消さない
    #[test]
    fn clearing_the_name_removes_the_slot() {
        let p = plan();
        let mut g = to_grid(&p);
        g[2][M_NAME] = json!("");
        let (q, e) = apply(&p, &g);
        assert_eq!((names(&q), e.removed, e.dropped.len()), (vec!["MT", "H1"], 1, 1));
        assert!(q.placements.is_empty() && q.comments.is_empty());
        let mut g = to_grid(&p);
        g.remove(2);
        let (q, e) = apply(&p, &g);
        assert_eq!((names(&q), e), (vec!["MT", "ST", "H1"], SheetEdits::default()));
        let mut g = to_grid(&p);
        for r in &mut g[1..4] {
            r[M_NAME] = json!("");
        }
        let (q, e) = apply(&p, &g);
        assert_eq!((names(&q), e.warnings.len()), (vec!["H1"], 1));
    }

    #[test]
    fn rows_can_be_added_and_reordered() {
        let p = plan();
        // 下に足す。同じ名前・名前なし・行のコピーは足さない
        let mut g = to_grid(&p);
        g[4] = vec![json!(""), json!(""), json!("D1"), json!("忍者")];
        g.push(vec![json!(""), json!(""), json!("MT"), json!("戦士")]);
        g.push(vec![json!(""), json!(""), json!(""), json!("戦士")]);
        g.push(g[1].clone());
        let (q, e) = apply(&p, &g);
        assert_eq!((names(&q), q.members[3].job.as_str()), (vec!["MT", "ST", "H1", "D1"], "NIN"));
        assert_eq!((e.added, e.changed, e.warnings.len()), (1, 0, 1));
        // 並べ替えと、間に足す
        let mut g = to_grid(&p);
        g.swap(1, 2);
        g.insert(3, vec![json!(""), json!(""), json!("H2"), json!("ヒーラー")]);
        let (q, e) = apply(&p, &g);
        assert_eq!(names(&q), ["ST", "MT", "H2", "H1"]);
        assert_eq!(q.members[2].slot_role, Some(SlotRole::Healer));
        assert_eq!((e.added, e.changed), (1, 1));
        // アプリで並びが変わったあとの古いタブは、並べ替えとは数えない
        let mut moved = p.clone();
        moved.move_member("a", 1);
        assert_eq!(names(&apply(&moved, &to_grid(&p)).0), ["ST", "MT", "H1"]);
    }
}
