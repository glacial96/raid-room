//! スプレッドシートとの同期（docs/specs/sheet-sync.md）。
//!
//! スプレッドシートの正本タブ（`_meta`・`_plans`・`_members`…。非表示）が正しいデータ。
//! 人が直すのは表示用のタブ（軽減表・コメント・メンバー。担当は読むだけ）。
//! 同期は1回で: 正本を読む → 表示用のタブの人の編集を当てる → アプリの変更と3者で合わせる → 正本と表示を書く。

mod request;
mod tabs;

use std::collections::HashMap;

use raid_room_core::{Plan, Schedule, SkillBook, SkillLibrary};
use serde_json::{Value, json};

use crate::Error;
use crate::api::{Sheets, quote_sheet};
use crate::canon::{self, Canon, PlanSummary, RawTab};
use crate::layout::{
    COL_NAME, COMMENT_HEADERS, COMMENT_SNAP_HEADERS, FIXED_COLS, Grid, HEADER_ROWS, Kept, SheetEdits, VISIBLE_HEADER_ROWS,
    apply_comment_edits, apply_grid_edits, build_table,
};
use crate::member_view::{MEMBER_HEADERS, apply_member_edits};
use crate::merge::{Choice, Conflict, merge_schedule, merge3};
use crate::schedule_view::{ROOM, S_WEEKDAY, SCHEDULE_HEADERS, apply_schedule_edits, columns};
use request::*;
use tabs::*;

/// 表示用のタブに付ける印（Sheets の開発者用メタデータ）の鍵。値は「プランID|種類|作り方の版」
const VIEW_META_KEY: &str = "raid-room-view";
/// 表示の作り方の版（表示の形を変えたら上げる。正本の版とは別）。
/// 上げたら、1つ前の版の表からも人の編集を読めるようにしておく（docs/specs/sheet-sync.md の 6）
/// - 1: 最初の版
const VIEW_VERSION: u32 = 1;
/// 同期中の印の有効な長さ（秒）
const LOCK_SECS: f64 = 30.0;
// ─── 同期 ───

/// 表示用のタブの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewKind {
    Mitigation,
    Comments,
    Duties,
    Members,
    /// 部屋に1つ（プランごとでない）。`ALL` には入れない
    Schedule,
}

impl ViewKind {
    const ALL: [ViewKind; 4] = [ViewKind::Mitigation, ViewKind::Comments, ViewKind::Duties, ViewKind::Members];
    fn key(self) -> &'static str {
        match self {
            ViewKind::Mitigation => "mitigation",
            ViewKind::Comments => "comments",
            ViewKind::Duties => "duties",
            ViewKind::Members => "members",
            ViewKind::Schedule => "schedule",
        }
    }
    fn label(self) -> &'static str {
        match self {
            ViewKind::Mitigation => "軽減表",
            ViewKind::Comments => "コメント",
            ViewKind::Duties => "担当",
            ViewKind::Members => "メンバー",
            ViewKind::Schedule => "日程",
        }
    }
}

/// どのプランと同期するか
#[derive(Debug, Clone, PartialEq)]
pub enum PlanChoice {
    /// シートのこのプラン
    Existing(String),
    /// 新しいプランとして足す（ID はこれ）
    New(String),
    /// まだ決まっていない。シートにプランがなければ新しく足し（ID はこれ）、あれば選んでもらう
    Unknown(String),
}

pub struct SyncRequest<'a> {
    /// アプリの今のプラン
    pub local: &'a Plan,
    /// 前回の同期の控え（このプランをこの PC で同期したことがなければ None）
    pub base: Option<&'a Plan>,
    pub plan: PlanChoice,
    /// ぶつかりの選んだ結果（`Conflict::key` → どちら）
    pub choices: &'a HashMap<String, Choice>,
    /// 同期する人・PC の名前（同期中の印に書く）
    pub client: &'a str,
    /// 今の時刻（UNIX 秒）。同期中の印の期限に使う
    pub now: f64,
    /// アプリの今の、部屋の日程（docs/specs/schedule.md）
    pub schedule: &'a Schedule,
    /// 前回の同期の、部屋の日程の控え（この部屋をこの PC で同期したことがなければ None）
    pub schedule_base: Option<&'a Schedule>,
}

#[derive(Debug)]
pub enum SyncOutcome {
    Done(Box<SyncReport>),
    /// 両方で同じところを違う内容に直している。選んでもらってから、もう一度同期する（シートには何も書いていない）
    Conflicts(Vec<Conflict>),
    /// シートにプランがあり、どれと同期するか決まっていない
    ChoosePlan(Vec<PlanSummary>),
    /// ほかの人が同期している（その人の名前）。少し待ってもう一度
    Busy(String),
}

#[derive(Debug)]
pub struct SyncReport {
    pub plan_id: String,
    /// 同期した結果（シートと同じ内容）。次の同期の控えにもする
    pub plan: Plan,
    /// シートでの人の編集を当てた数と、読み取れなかったもの
    pub sheet_edits: SheetEdits,
    /// 知らせること（読めなかったタブを残した、消されたが直していたので残した、など）
    pub notes: Vec<String>,
    /// 同期した部屋の日程（シートと同じ内容）。次の同期の控えにもする
    pub schedule: Schedule,
    /// スプレッドシートの名前（部屋の名前）
    pub sheet_title: String,
}

/// シートの今の状態（読んだもの）
struct Fetched {
    /// スプレッドシートの情報（タブ・印・書式）
    info: Value,
    canon: Canon,
    /// 表示用のタブ（sheetId → グリッド）
    views: HashMap<i64, Grid>,
}

fn sheets_of(info: &Value) -> impl Iterator<Item = &Value> {
    info["sheets"].as_array().into_iter().flatten()
}

fn sheet_title(s: &Value) -> &str {
    s["properties"]["title"].as_str().unwrap_or_default()
}

fn sheet_id_of(s: &Value) -> i64 {
    s["properties"]["sheetId"].as_i64().unwrap_or(0)
}

/// 表示用のタブの印（プランID, 種類, 版）とメタデータの ID
fn view_mark(s: &Value) -> Option<(String, String, u32, i64)> {
    s["developerMetadata"].as_array().into_iter().flatten().find_map(|m| {
        if m["metadataKey"].as_str() != Some(VIEW_META_KEY) {
            return None;
        }
        let v = m["metadataValue"].as_str()?;
        let mut it = v.split('|');
        let (plan, kind, ver) = (it.next()?.to_string(), it.next()?.to_string(), it.next()?.parse().ok()?);
        Some((plan, kind, ver, m["metadataId"].as_i64()?))
    })
}

/// プランの、その種類の表示用のタブ
fn find_view<'a>(info: &'a Value, plan_id: &str, kind: ViewKind) -> Option<&'a Value> {
    sheets_of(info).find(|s| view_mark(s).is_some_and(|(p, k, _, _)| p == plan_id && k == kind.key()))
}

async fn fetch(sheets: &Sheets) -> Result<Fetched, Error> {
    let info = sheets
        .get("properties(title),sheets(properties(sheetId,title,index,hidden),developerMetadata(metadataId,metadataKey,metadataValue),conditionalFormats(ranges),protectedRanges(protectedRangeId))")
        .await?;
    let titles: Vec<&str> = sheets_of(&info).map(sheet_title).collect();
    let canon_names: Vec<&str> = canon::TABS.iter().map(|(n, _)| *n).filter(|n| titles.contains(n)).collect();
    let view_sheets: Vec<(i64, String)> = sheets_of(&info)
        .filter(|s| view_mark(s).is_some_and(|(_, k, _, _)| k != ViewKind::Duties.key()))
        .map(|s| (sheet_id_of(s), sheet_title(s).to_string()))
        .collect();
    let ranges: Vec<String> = canon_names.iter().map(|n| quote_sheet(n)).chain(view_sheets.iter().map(|(_, t)| quote_sheet(t))).collect();
    let grids = sheets.values_batch(&ranges).await?;
    let mut canon = Canon::default();
    for (name, g) in canon_names.iter().zip(grids.iter()) {
        canon.tabs.insert(name.to_string(), RawTab::from_grid(g));
    }
    let views = view_sheets.iter().map(|(id, _)| *id).zip(grids.into_iter().skip(canon_names.len())).collect();
    Ok(Fetched { info, canon, views })
}

/// シートにあるプランの一覧（どれと同期するか選んでもらうとき用）
pub async fn list_plans(sheets: &Sheets) -> Result<Vec<PlanSummary>, Error> {
    Ok(fetch(sheets).await?.canon.plans())
}

/// プランの表示用のタブの人の編集を、正本から読んだプランに当てる。読めなかったタブ（sheetId・種類・理由）を返す
fn apply_views(
    f: &Fetched,
    plan_id: &str,
    skills: &SkillLibrary,
    plan: &mut Plan,
    edits: &mut SheetEdits,
) -> Result<Vec<(i64, ViewKind, String)>, Error> {
    let book = book_for(skills, plan)?;
    let mut broken = Vec::new();
    // メンバーは最後（軽減表の対象とコメントは、書き出したときの名前でメンバーを指しているため）
    for kind in [ViewKind::Mitigation, ViewKind::Comments, ViewKind::Members] {
        let Some(id) = find_view(&f.info, plan_id, kind).map(sheet_id_of) else { continue };
        let Some(grid) = f.views.get(&id) else { continue };
        let result = match kind {
            ViewKind::Mitigation => apply_grid_edits(plan, grid),
            ViewKind::Comments => apply_comment_edits(plan, grid),
            _ => apply_member_edits(plan, book, grid),
        };
        match result {
            Ok(e) => edits.merge(e),
            Err(reason) => broken.push((id, kind, reason)),
        }
    }
    Ok(broken)
}

/// シートのプランを、表示用のタブの人の編集を当てた形で読む（書かない。確かめる用）
pub async fn preview(sheets: &Sheets, skills: &SkillLibrary, plan_id: &str) -> Result<(Plan, SheetEdits), Error> {
    let f = fetch(sheets).await?;
    let mut warnings = Vec::new();
    let mut plan =
        f.canon.read_plan(plan_id, &mut warnings).ok_or_else(|| Error::Format(format!("シートにプラン {plan_id} がありません")))?;
    let mut edits = SheetEdits { warnings, ..Default::default() };
    let broken = apply_views(&f, plan_id, skills, &mut plan, &mut edits)?;
    edits.warnings.extend(broken.iter().map(|(_, kind, r)| format!("{}: {r}", kind.label())));
    Ok((plan, edits))
}

/// 同期する（docs/specs/sheet-sync.md の 5.1）。ぶつかりがあれば何も書かずに返す
/// 同期する。スキル定義はプランのパッチ（`Plan::game_version`）の版を `skills` から選ぶ
pub async fn sync(sheets: &Sheets, skills: &SkillLibrary, req: &SyncRequest<'_>) -> Result<SyncOutcome, Error> {
    for _attempt in 0..3 {
        let f = fetch(sheets).await?;
        if f.canon.schema() > canon::SCHEMA {
            return Err(Error::Format("新しい版のアプリで作られたシートです。アプリを新しい版にしてから同期してください".into()));
        }
        // 同期中の印（ほかの人が同期していれば待ってもらう）
        if let Some(lock) = f.canon.meta("lock").filter(|l| !l.is_empty()) {
            let (holder, until) = lock.rsplit_once('|').unwrap_or((lock.as_str(), "0"));
            if holder != req.client && until.parse::<f64>().unwrap_or(0.0) > req.now {
                return Ok(SyncOutcome::Busy(holder.to_string()));
            }
        }
        let planned = match plan_sync(&f, skills, req)? {
            Planned::Write(w) => w,
            Planned::Outcome(o) => return Ok(o),
        };
        if f.canon.exists() {
            let mut lock = f.canon.clone();
            lock.set_meta("lock", &format!("{}|{}", req.client, req.now + LOCK_SECS));
            sheets.update_values(&format!("{}!A1", quote_sheet(canon::META)), lock.tab(canon::META).to_grid()).await?;
            // 印を書くあいだに、ほかの人が書き込んでいたら、読み直す
            let now_rev = Canon {
                tabs: HashMap::from([(canon::META.to_string(), RawTab::from_grid(&sheets.values(&quote_sheet(canon::META)).await?))]),
            }
            .revision();
            if now_rev != f.canon.revision() {
                continue;
            }
        }
        sheets.batch_update(planned.requests).await?;
        return Ok(SyncOutcome::Done(planned.report));
    }
    Ok(SyncOutcome::Busy("ほかの人".into()))
}

struct Write {
    requests: Vec<Value>,
    report: Box<SyncReport>,
}

enum Planned {
    Write(Write),
    Outcome(SyncOutcome),
}

/// 読んだ状態から、書くもの（または、書かずに返す結果）を決める。通信しない
/// 知らないパッチ（このアプリより新しい）のプランは書かない
fn book_for<'a>(skills: &'a SkillLibrary, plan: &Plan) -> Result<&'a SkillBook, Error> {
    skills.for_plan(plan).ok_or_else(|| {
        Error::Format(format!(
            "このプランは新しいパッチ（{}）のスキル定義で作られています。アプリを新しい版にしてから同期してください",
            plan.game_version
        ))
    })
}

/// 3者のパッチをそろえる（docs/runbooks/skills-update.md）。片方がパッチを変えていたら、ほかの2つも同じように移してから合わせる。
/// 移し方は決まっているので、控えとシートの同じ配置は同じように移り、本当の編集だけが違いとして残る。
/// 両方が別のパッチに変えていたら、アプリの側にそろえて知らせる
fn align_versions(
    skills: &SkillLibrary,
    base: &mut Plan,
    local: &mut Plan,
    remote: &mut Plan,
    notes: &mut Vec<String>,
) -> Result<(), Error> {
    for p in [&*base, &*local, &*remote] {
        book_for(skills, p)?;
    }
    let target = if local.game_version != base.game_version { local.game_version.clone() } else { remote.game_version.clone() };
    if local.game_version != base.game_version && remote.game_version != base.game_version && remote.game_version != local.game_version {
        notes.push(format!("アプリとシートで別のパッチに変えていたので、アプリの側（{}）にそろえました", local.game_version));
    }
    for p in [base, local, remote] {
        if p.game_version != target {
            raid_room_core::change_version(p, skills, &target).map_err(Error::Format)?;
        }
    }
    Ok(())
}

fn plan_sync(f: &Fetched, skills: &SkillLibrary, req: &SyncRequest<'_>) -> Result<Planned, Error> {
    let plans = f.canon.plans();
    let (plan_id, is_new) = match &req.plan {
        PlanChoice::Existing(id) if plans.iter().any(|p| &p.id == id) => (id.clone(), false),
        PlanChoice::Existing(_) => return Ok(Planned::Outcome(SyncOutcome::ChoosePlan(plans))),
        PlanChoice::New(id) => (id.clone(), true),
        PlanChoice::Unknown(id) if plans.is_empty() => (id.clone(), true),
        PlanChoice::Unknown(_) => return Ok(Planned::Outcome(SyncOutcome::ChoosePlan(plans))),
    };
    let mut notes = Vec::new();
    let mut edits = SheetEdits::default();
    // 読めなかった表示用のタブ（sheetId と理由）
    let mut broken: Vec<(i64, String)> = Vec::new();
    // ぶつかり（プランと日程の両方。どちらかにあれば何も書かずに選んでもらう）
    let mut conflicts_all: Vec<Conflict> = Vec::new();
    let merged = if is_new {
        book_for(skills, req.local)?;
        let mut p = req.local.clone();
        p.sort();
        p
    } else {
        let mut warnings = Vec::new();
        let mut remote = f.canon.read_plan(&plan_id, &mut warnings).unwrap_or_default();
        remote.id_salt = req.local.id_salt.clone();
        notes.extend(warnings);
        broken.extend(apply_views(f, &plan_id, skills, &mut remote, &mut edits)?.into_iter().map(|(id, _, reason)| (id, reason)));
        notes.append(&mut edits.notes);
        match req.base {
            None => {
                book_for(skills, &remote)?;
                remote
            }
            Some(base) => {
                let (mut base, mut local) = (base.clone(), req.local.clone());
                align_versions(skills, &mut base, &mut local, &mut remote, &mut notes)?;
                let (p, conflicts, mnotes) = merge3(&base, &local, &remote, book_for(skills, &local)?, req.choices);
                conflicts_all.extend(conflicts);
                notes.extend(mnotes.kept_edited);
                p
            }
        }
    };
    let book = book_for(skills, &merged)?;
    // 部屋の日程（プランとは別に、部屋に1つ）
    let schedule = sync_schedule(f, req, &mut edits, &mut broken, &mut conflicts_all, &mut notes);
    if !conflicts_all.is_empty() {
        return Ok(Planned::Outcome(SyncOutcome::Conflicts(conflicts_all)));
    }
    // 版を持たない古いプランは、読んだ版（最初の版）をはっきり書く
    let mut merged = merged;
    if merged.game_version.is_empty() {
        merged.game_version = book.game_version.clone();
    }

    let mut reqs = Vec::new();
    let mut next_id = sheets_of(&f.info).map(sheet_id_of).max().unwrap_or(0).max(1000);
    let mut taken: Vec<String> = sheets_of(&f.info).map(|s| sheet_title(s).to_string()).collect();
    // 読めなかった表示用のタブは、上書きせずに名前を変えて残す（印も外して、次から読まない）
    for (id, reason) in &broken {
        let Some(s) = sheets_of(&f.info).find(|s| sheet_id_of(s) == *id) else { continue };
        let new_title = unique_title(&format!("{}（読めなかった分）", sheet_title(s)), &taken);
        taken.push(new_title.clone());
        reqs.push(rename(*id, &new_title));
        if let Some((_, _, _, mid)) = view_mark(s) {
            reqs.push(json!({ "deleteDeveloperMetadata": { "dataFilter": { "developerMetadataLookup": { "metadataId": mid } } } }));
        }
        notes.push(format!("「{}」が読めなかったので（{reason}）、「{new_title}」として残し、新しく作り直しました。そこで直したものがあれば、新しいタブに移してください", sheet_title(s)));
    }

    // 正本
    let mut canon = f.canon.clone();
    let short =
        plans.iter().find(|p| p.id == plan_id).map(|p| p.short.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| merged.title.clone());
    canon.write_plan(&plan_id, &merged, &short);
    canon.write_schedule(&schedule);
    canon.set_meta("schema", &canon::SCHEMA.to_string());
    canon.set_meta("revision", &(f.canon.revision() + 1).to_string());
    canon.set_meta("lock", "");
    for (name, _) in canon::TABS {
        let existing = sheets_of(&f.info).find(|s| sheet_title(s) == name);
        if existing.is_none() {
            taken.push(name.to_string());
        }
        canon_tab_requests(existing, name, &canon.tab(name), &mut next_id, &mut reqs);
    }

    // 表示用のタブ（プランが1つならタブ名に短い名前を付けない）
    let single = canon.plans().len() <= 1;
    for (i, kind) in ViewKind::ALL.iter().enumerate() {
        let title = if single { kind.label().to_string() } else { format!("{short} {}", kind.label()) };
        let existing = find_view(&f.info, &plan_id, *kind).filter(|s| !broken.iter().any(|(id, _)| *id == sheet_id_of(s)));
        // 同じ名前のタブがほかにあれば（人が作ったもの）、そちらの名前を変えて残す
        if let Some(other) =
            sheets_of(&f.info).find(|s| sheet_title(s) == title && existing.is_none_or(|e| sheet_id_of(e) != sheet_id_of(s)))
        {
            let new_title = unique_title(&format!("{title}（前のもの）"), &taken);
            taken.push(new_title.clone());
            reqs.push(rename(sheet_id_of(other), &new_title));
        }
        let index = single.then_some(i);
        let id = match kind {
            ViewKind::Mitigation => {
                let table = build_table(&merged, book);
                let kept_rows = edits.kept.iter().filter(|k| matches!(k, Kept::Row { .. })).count();
                let spec = TabSpec {
                    title: &title,
                    index,
                    rows: HEADER_ROWS + table.rows.len() + kept_rows + SPARE_ROWS,
                    cols: FIXED_COLS + table.columns.len(),
                    frozen_rows: VISIBLE_HEADER_ROWS,
                    frozen_cols: COL_NAME + 1,
                    hidden: false,
                };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                main_tab_requests(&merged, id, &table, &edits.kept, &mut reqs);
                id
            }
            ViewKind::Comments => {
                let spec = TabSpec {
                    title: &title,
                    index,
                    rows: merged.comments.len() + 1 + SPARE_ROWS,
                    cols: COMMENT_HEADERS.len() + COMMENT_SNAP_HEADERS.len(),
                    frozen_rows: 1,
                    frozen_cols: 0,
                    hidden: false,
                };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                comment_tab_requests(&merged, book, id, &mut reqs);
                id
            }
            ViewKind::Duties => {
                let n = merged.members.iter().map(|m| merged.placements.iter().filter(|p| p.member_id == m.id).count()).max().unwrap_or(0);
                // 見出しの2行を固定するので、最低でも1行は余分に持つ（全部の行を固定すると API が拒否する）
                let spec = TabSpec {
                    title: &title,
                    index,
                    rows: n + 3,
                    cols: (merged.members.len() * 3).max(1),
                    frozen_rows: 2,
                    frozen_cols: 0,
                    hidden: false,
                };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                duty_tab_requests(&merged, book, id, &mut reqs);
                id
            }
            ViewKind::Members => {
                let spec = TabSpec {
                    title: &title,
                    index,
                    rows: merged.members.len() + 1 + MEMBER_SPARE_ROWS,
                    cols: MEMBER_HEADERS.len(),
                    frozen_rows: 1,
                    frozen_cols: 0,
                    hidden: false,
                };
                let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
                member_tab_requests(&merged, id, &edits.kept, &mut reqs);
                id
            }
            ViewKind::Schedule => continue,
        };
        view_mark_requests(existing, id, &plan_id, *kind, &mut reqs);
    }
    // 部屋の「日程」タブ（部屋に1つ。プランの名前は付けない）
    {
        let kind = ViewKind::Schedule;
        let title = kind.label();
        let existing = find_view(&f.info, ROOM, kind).filter(|s| !broken.iter().any(|(id, _)| *id == sheet_id_of(s)));
        if let Some(other) =
            sheets_of(&f.info).find(|s| sheet_title(s) == title && existing.is_none_or(|e| sheet_id_of(e) != sheet_id_of(s)))
        {
            let new_title = unique_title(&format!("{title}（前のもの）"), &taken);
            taken.push(new_title.clone());
            reqs.push(rename(sheet_id_of(other), &new_title));
        }
        let members = columns(&schedule, &canon.member_names());
        let spec = TabSpec {
            title,
            index: None,
            rows: schedule.sessions.len() + 1 + SPARE_ROWS,
            cols: SCHEDULE_HEADERS.len() + members.len(),
            frozen_rows: 1,
            frozen_cols: S_WEEKDAY + 1,
            hidden: false,
        };
        let id = prepare_tab(existing, &spec, &mut next_id, &mut reqs);
        schedule_tab_requests(&schedule, &members, id, &mut reqs);
        view_mark_requests(existing, id, ROOM, kind, &mut reqs);
    }
    let mut plan = merged;
    plan.id_salt = req.local.id_salt.clone();
    Ok(Planned::Write(Write {
        requests: reqs,
        report: Box::new(SyncReport {
            plan_id,
            plan,
            sheet_edits: edits,
            notes,
            schedule,
            sheet_title: f.info["properties"]["title"].as_str().unwrap_or_default().to_string(),
        }),
    }))
}

/// 表示用のタブの印（なければ作り、版が違えば直す）
fn view_mark_requests(existing: Option<&Value>, id: i64, plan_id: &str, kind: ViewKind, reqs: &mut Vec<Value>) {
    let value = format!("{plan_id}|{}|{VIEW_VERSION}", kind.key());
    match existing.and_then(view_mark) {
        Some((_, _, ver, mid)) if ver != VIEW_VERSION => {
            reqs.push(json!({ "updateDeveloperMetadata": {
                "dataFilters": [{ "developerMetadataLookup": { "metadataId": mid } }],
                "developerMetadata": { "metadataValue": value }, "fields": "metadataValue" } }));
        }
        Some(_) => {}
        None => reqs.push(json!({ "createDeveloperMetadata": { "developerMetadata": {
            "metadataKey": VIEW_META_KEY, "metadataValue": value,
            "location": { "sheetId": id }, "visibility": "DOCUMENT" } } })),
    }
}

/// 部屋の日程を合わせる（docs/specs/schedule.md）。シートの正本に「日程」タブの人の編集を当て、アプリの変更と3者で合わせる。
/// 控えがなければ（この部屋をこの PC で初めて同期する）、シートに日程があればシートの、なければアプリの日程を取る
fn sync_schedule(
    f: &Fetched,
    req: &SyncRequest<'_>,
    edits: &mut SheetEdits,
    broken: &mut Vec<(i64, String)>,
    conflicts: &mut Vec<Conflict>,
    notes: &mut Vec<String>,
) -> Schedule {
    let mut remote = f.canon.read_schedule(notes);
    if let Some(sheet) = find_view(&f.info, ROOM, ViewKind::Schedule) {
        let id = sheet_id_of(sheet);
        if let Some(grid) = f.views.get(&id) {
            match apply_schedule_edits(&mut remote, grid, &req.local.id_salt) {
                Ok(e) => edits.merge(e),
                Err(reason) => broken.push((id, reason)),
            }
        }
    }
    match req.schedule_base {
        Some(base) => {
            let (s, c, n) = merge_schedule(base, req.schedule, &remote, req.choices);
            conflicts.extend(c);
            notes.extend(n.kept_edited);
            s
        }
        None if remote.sessions.is_empty() => req.schedule.clone(),
        None => remote,
    }
}

fn rename(sheet: i64, title: &str) -> Value {
    json!({ "updateSheetProperties": { "properties": { "sheetId": sheet, "title": title }, "fields": "title" } })
}

/// ほかのタブとぶつからない名前
fn unique_title(want: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == want) {
        return want.to_string();
    }
    (2..).map(|n| format!("{want}{n}")).find(|t| !taken.contains(t)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{COL_PHASE, COL_TIME};
    use crate::member_view::{M_JOB, M_NAME};
    use raid_room_core::{DamageType, Member};

    fn local() -> Plan {
        let mut p = Plan { title: "1層".into(), ..Default::default() };
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.add_event("全体攻撃", 20.0, DamageType::Magic);
        p.add_placement("m1", "reprisal", 19.0);
        p
    }

    fn fetched(info: Value, canon: Canon) -> Fetched {
        Fetched { info, canon, views: HashMap::new() }
    }

    fn req<'a>(local: &'a Plan, base: Option<&'a Plan>, plan: PlanChoice, choices: &'a HashMap<String, Choice>) -> SyncRequest<'a> {
        SyncRequest { local, base, plan, choices, client: "me", now: 1000.0, schedule: Box::leak(Box::default()), schedule_base: None }
    }

    #[test]
    fn new_sheet_gets_canonical_and_view_tabs() {
        let p = local();
        let c = HashMap::new();
        let f = fetched(json!({ "sheets": [{ "properties": { "sheetId": 0, "title": "シート1" } }] }), Canon::default());
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &req(&p, None, PlanChoice::Unknown("pa".into()), &c)).unwrap()
        else {
            panic!()
        };
        let titles: Vec<&str> = w.requests.iter().filter_map(|r| r["addSheet"]["properties"]["title"].as_str()).collect();
        for t in [
            "_meta",
            "_plans",
            "_members",
            "_events",
            "_placements",
            "_comments",
            "_schedule",
            "_attendance",
            "軽減表",
            "コメント",
            "担当",
            "メンバー",
            "日程",
        ] {
            assert!(titles.contains(&t), "{t} がない: {titles:?}");
        }
        let marks = w.requests.iter().filter(|r| r["createDeveloperMetadata"].is_object()).count();
        assert_eq!(marks, 5, "プランの4つのタブと、部屋の日程のタブ");
        assert!(w.requests.iter().all(|r| r["deleteSheet"].is_null()), "人のタブ（シート1）は消さない");
        assert_eq!(w.report.plan_id, "pa");
    }

    #[test]
    fn existing_plans_must_be_chosen_and_conflicts_write_nothing() {
        let p = local();
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let f = fetched(json!({ "sheets": [] }), canon);
        let c = HashMap::new();
        let book = SkillLibrary::bundled();
        assert!(
            matches!(plan_sync(&f, &book, &req(&p, None, PlanChoice::Unknown("x".into()), &c)).unwrap(), Planned::Outcome(SyncOutcome::ChoosePlan(v)) if v.len() == 1)
        );
        // シートとアプリで同じ攻撃の名前を違うものに
        let mut sheet = p.clone();
        sheet.events[0].name = "シート".into();
        let mut canon = Canon::default();
        canon.write_plan("pa", &sheet, "1層");
        let f = fetched(json!({ "sheets": [] }), canon);
        let mut mine = p.clone();
        mine.events[0].name = "アプリ".into();
        match plan_sync(&f, &book, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() {
            Planned::Outcome(SyncOutcome::Conflicts(v)) => assert_eq!(v.len(), 1),
            _ => panic!("ぶつかりのはず"),
        }
        // 選べば書く
        let key = format!("events:{}:name", p.events[0].id);
        let c = HashMap::from([(key, Choice::Local)]);
        let Planned::Write(w) = plan_sync(&f, &book, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() else {
            panic!()
        };
        assert_eq!(w.report.plan.events[0].name, "アプリ");
    }

    #[test]
    fn tabs_people_made_with_the_same_name_are_kept() {
        let p = local();
        let c = HashMap::new();
        let info = json!({ "sheets": [
            { "properties": { "sheetId": 1, "title": "軽減表" } },
            { "properties": { "sheetId": 2, "title": "メモ" } },
        ] });
        let Planned::Write(w) =
            plan_sync(&fetched(info, Canon::default()), &SkillLibrary::bundled(), &req(&p, None, PlanChoice::Unknown("pa".into()), &c))
                .unwrap()
        else {
            panic!()
        };
        let renamed: Vec<&str> = w.requests.iter().filter_map(|r| r["updateSheetProperties"]["properties"]["title"].as_str()).collect();
        assert_eq!(renamed, ["軽減表（前のもの）"], "人が作った同じ名前のタブは、消さずに名前を変えて残す");
        assert!(w.requests.iter().all(|r| r["deleteSheet"].is_null()));
    }

    /// 部屋の日程: シートの正本と「日程」タブを書き、シートで足した練習日・出欠を取り込み、アプリの変更と合わせる
    #[test]
    fn schedule_is_synced_with_the_plan() {
        use raid_room_core::Attend;
        let p = local();
        let c = HashMap::new();
        let mut mine = Schedule::default();
        let a = mine.add("2027-01-08", "21:00", "24:00", "x");
        // 新しいシート: アプリの日程を書く。「日程」タブと印ができる
        let f = fetched(json!({ "sheets": [] }), Canon::default());
        let r = SyncRequest { schedule: &mine, ..req(&p, None, PlanChoice::Unknown("pa".into()), &c) };
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &r).unwrap() else { panic!() };
        assert_eq!(w.report.schedule, mine);
        assert!(w.requests.iter().any(|r| r["addSheet"]["properties"]["title"] == "日程"));
        assert!(w.requests.iter().any(|r| r["createDeveloperMetadata"]["developerMetadata"]["metadataValue"] == "_room|schedule|1"));
        // シートの正本では ST が不参加、アプリでは MT が参加: 両方取る
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let mut sheet = mine.clone();
        sheet.set_reply(&a, "ST", Some(Attend::No));
        canon.write_schedule(&sheet);
        let f = fetched(json!({ "sheets": [] }), canon);
        let mut now = mine.clone();
        now.set_reply(&a, "MT", Some(Attend::Yes));
        let r = SyncRequest { schedule: &now, schedule_base: Some(&mine), ..req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c) };
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &r).unwrap() else { panic!() };
        let s = w.report.schedule.get(&a).unwrap();
        assert_eq!((s.replies["MT"].status, s.replies["ST"].status), (Attend::Yes, Attend::No));
        // 同じ人の答えが両方で違えば、プランと同じく選んでもらう
        let mut other = mine.clone();
        other.set_reply(&a, "ST", Some(Attend::Yes));
        let r = SyncRequest { schedule: &other, schedule_base: Some(&mine), ..req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c) };
        assert!(
            matches!(plan_sync(&f, &SkillLibrary::bundled(), &r).unwrap(), Planned::Outcome(SyncOutcome::Conflicts(v)) if v.len() == 1)
        );
    }

    /// 同梱の定義に、ランパートの名前が変わった次のパッチ（テスト用の 99.0）を足したもの
    fn two_patches() -> SkillLibrary {
        let mut src = raid_room_core::skill::BUNDLED_SKILLS[0].replacen("game_version = \"7.5\"", "game_version = \"99.0\"", 1);
        src = src.replacen("id = \"rampart\"", "id = \"rampart2\"\nreplaces = [\"rampart\"]", 1);
        SkillLibrary::from_books(vec![
            SkillBook::from_toml(raid_room_core::skill::BUNDLED_SKILLS[0]).unwrap(),
            SkillBook::from_toml(&src).unwrap(),
        ])
        .unwrap()
    }

    /// シートでほかの人がパッチを変えていたら、アプリの側も同じように移してから合わせる（アプリの編集は残る）
    #[test]
    fn a_patch_change_on_the_sheet_is_followed() {
        let skills = two_patches();
        let mut p = local();
        p.game_version = "7.5".into();
        let rampart = p.add_placement(&p.members[0].id.clone(), "rampart", 10.0);
        let mut sheet = p.clone();
        raid_room_core::change_version(&mut sheet, &skills, "99.0").unwrap();
        let mut canon = Canon::default();
        canon.write_plan("pa", &sheet, "1層");
        canon.set_meta("schema", "1");
        let f = fetched(json!({ "sheets": [] }), canon);
        // アプリでは、パッチを変える前のプランでランパートを動かした
        let mut mine = p.clone();
        mine.placement_mut(&rampart).unwrap().time = 12.0;
        let c = HashMap::new();
        let Planned::Write(w) = plan_sync(&f, &skills, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() else {
            panic!("ぶつからない")
        };
        let merged = &w.report.plan;
        assert_eq!(merged.game_version, "99.0");
        let r = merged.placement(&rampart).unwrap();
        assert_eq!((r.skill_id.as_str(), r.time), ("rampart2", 12.0));
        // このアプリの知らないパッチのプランは書かない
        let mut newer = sheet.clone();
        newer.game_version = "100.0".into();
        let mut canon = Canon::default();
        canon.write_plan("pa", &newer, "1層");
        let f = fetched(json!({ "sheets": [] }), canon);
        assert!(plan_sync(&f, &skills, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).is_err());
    }

    /// 読み取れなかった書き込みは、作り直した表にメモつきで書き戻す
    #[test]
    fn unreadable_cells_are_written_back() {
        let p = local();
        let book = SkillBook::bundled();
        let table = build_table(&p, &book);
        let key = table.columns[0].key.clone();
        let kept = vec![
            Kept::Cell { row_id: p.events[0].id.clone(), key: key.clone(), value: "-2".into(), reason: "理由".into() },
            Kept::Row {
                time_text: "あとで".into(),
                name: String::new(),
                phase: String::new(),
                cells: vec![(key.clone(), "TRUE".into())],
                reason: "時間".into(),
            },
        ];
        let mut reqs = Vec::new();
        main_tab_requests(&p, 1, &table, &kept, &mut reqs);
        let rows = reqs[0]["updateCells"]["rows"].as_array().unwrap();
        let ev_row = &rows[HEADER_ROWS + 1]["values"][FIXED_COLS]; // 先頭は戦闘前の行
        assert_eq!(ev_row["userEnteredValue"]["stringValue"], "-2");
        assert_eq!(ev_row["note"], "理由");
        let last = &rows[rows.len() - 1]["values"];
        assert_eq!(last[COL_TIME]["userEnteredValue"]["stringValue"], "あとで");
        assert_eq!(last[FIXED_COLS]["userEnteredValue"]["boolValue"], true);
        assert_eq!(last[COL_PHASE]["note"], "時間");
    }

    /// 「メンバー」タブで直した名前・ジョブを、同じ同期で軽減表に反映する。軽減表の対象は、書き出したときの名前で読む
    #[test]
    fn member_edits_reach_the_plan() {
        let mut p = local();
        p.members.push(Member::with_job("m2", "ST", "PLD"));
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let mark = |sheet: i64, title: &str, kind: &str| {
            json!({ "properties": { "sheetId": sheet, "title": title },
            "developerMetadata": [{ "metadataId": sheet, "metadataKey": VIEW_META_KEY, "metadataValue": format!("pa|{kind}|1") }] })
        };
        let info = json!({ "sheets": [mark(7, "軽減表", "mitigation"), mark(8, "メンバー", "members")] });
        let mut f = fetched(info, canon);
        // アプリが書く中身を、そのまま読んだ形（数・真偽・文字）にする
        let values = |reqs: &[Value]| -> Grid {
            let rows = reqs.iter().find_map(|r| r["updateCells"]["rows"].as_array()).unwrap();
            // Sheets は、きりのよい数を整数で返す
            let value = |c: &Value| match c["userEnteredValue"].as_object().and_then(|v| v.values().next().cloned()) {
                Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x.fract() == 0.0) => json!(n.as_f64().unwrap() as i64),
                v => v.unwrap_or(Value::Null),
            };
            rows.iter().map(|r| r["values"].as_array().unwrap().iter().map(value).collect()).collect()
        };
        let table = build_table(&p, &SkillBook::bundled());
        let mut reqs = Vec::new();
        main_tab_requests(&p, 7, &table, &[], &mut reqs);
        let mut grid = values(&reqs);
        let cover = table.columns.iter().position(|c| c.member_id == "m1" && c.targeted()).unwrap();
        grid[HEADER_ROWS + 1][FIXED_COLS + cover] = json!("ST");
        f.views.insert(7, grid);
        let mut reqs = Vec::new();
        member_tab_requests(&p, 8, &[], &mut reqs);
        let mut grid = values(&reqs);
        grid[2][M_NAME] = json!("サブ");
        grid[2][M_JOB] = json!("戦士");
        f.views.insert(8, grid);
        let c = HashMap::new();
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap()
        else {
            panic!()
        };
        let e = &w.report.sheet_edits;
        assert_eq!((e.added, e.changed, e.removed, e.warnings.len()), (1, 2, 0, 0), "{e:?}");
        let m = w.report.plan.member("m2").unwrap();
        assert_eq!((m.name.as_str(), m.job.as_str()), ("サブ", "WAR"));
        assert!(w.report.plan.placements.iter().any(|x| x.target.as_deref() == Some("m2")));
    }

    #[test]
    fn unreadable_view_is_kept_under_another_name() {
        let p = local();
        let mut canon = Canon::default();
        canon.write_plan("pa", &p, "1層");
        canon.set_meta("schema", "1");
        let info = json!({ "sheets": [{ "properties": { "sheetId": 7, "title": "軽減表" },
            "developerMetadata": [{ "metadataId": 70, "metadataKey": VIEW_META_KEY, "metadataValue": "pa|mitigation|1" }] }] });
        let mut f = fetched(info, canon);
        f.views.insert(7, vec![vec![json!("こわれた")]]);
        let c = HashMap::new();
        let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &req(&p, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap()
        else {
            panic!()
        };
        assert!(w.requests.iter().any(|r| r["updateSheetProperties"]["properties"]["title"] == "軽減表（読めなかった分）"));
        assert!(w.requests.iter().any(|r| r["deleteDeveloperMetadata"].is_object()));
        assert!(w.requests.iter().any(|r| r["addSheet"]["properties"]["title"] == "軽減表"), "新しく作り直す");
        assert_eq!(w.report.notes.len(), 1);
    }
}
