//! スプレッドシートとの同期（docs/specs/sheet-sync.md）。
//!
//! スプレッドシートの正本タブ（`_meta`・`_plans`・`_members`…。非表示）が正しいデータ。
//! 人が直すのは表示用のタブ（軽減表は1つに1枚、日程・メンバーは部屋に1つ）。
//! 同期は1回で: 正本を読む → 表示用のタブの人の編集を当てる → アプリの変更と3者で合わせる → 正本と表示を書く。
//! 表示用のタブは作り直さず、変わった行・列・セルだけを書く。同期の最中にブラウザで書かれたものを消さないため（[`align`]）。

mod align;
#[cfg(test)]
mod changes_tests;
#[cfg(test)]
mod fake;
#[cfg(test)]
mod fold_tests;
#[cfg(test)]
mod gone_tests;
mod guide;
mod leftover;
#[cfg(test)]
mod lost_tests;
#[cfg(test)]
mod notice_tests;
mod paint;
#[cfg(test)]
mod people_tests;
#[cfg(test)]
mod person_tests;
#[cfg(test)]
mod race_tests;
mod request;
mod room;
#[cfg(test)]
mod room_tests;
#[cfg(test)]
mod roster_tests;
mod tabs;
#[cfg(test)]
mod time_tests;
#[cfg(test)]
mod unsort_blocks_tests;
#[cfg(test)]
mod unsort_tests;

use std::collections::HashMap;

use raid_room_core::{Plan, Schedule, SkillBook, SkillLibrary, people_renames};
use serde_json::{Value, json};

use crate::Error;
use crate::api::{Sheets, quote_sheet};
use crate::canon::{self, Canon, Person, PlanSummary, RawTab};
use crate::layout::{
    COL_ID, COL_MITIGATION, COL_NAME, COL_SNAP, COL_TYPE_ICON, FIXED_KEYS, Grid, HEADER_ROWS, HeadEdit, IN_MEMBERS, IN_MITIGATION,
    IN_SCHEDULE, KEY_ROW, Kept, Notice, SheetEdits, VISIBLE_HEADER_ROWS, Written, apply_comment_edits, apply_grid_edits, build_table,
    deleted_rows, head_edits, notice_texts, rescue_cells,
};
use crate::member_view::apply_member_edits;
use crate::merge::{Choice, Conflict, merge_schedule, merge3};
use crate::roster::{R_ID, R_SNAP, ROSTER_HEADERS, Roster};
use crate::schedule_view::{ROOM, S_COUNT, S_ID, S_SNAP, S_WEEKDAY, SCHEDULE_HEADERS, apply_schedule_edits, columns};
use align::{Shape, Tab, open_tab};
use guide::{ARRANGED_SINCE, Groups, arrange_tabs, place_new_tabs, sort_plan_tabs};
use leftover::{Names, tell_moved, typed_over, unread_columns};
use paint::{Paint, Paints};
use request::*;
pub use room::{RoomPlan, RoomReport, RoomRequest, RoomStop, TakenPlan, sync_room};
use tabs::*;

/// 表示用のタブに付ける印（Sheets の開発者用メタデータ）の鍵。値は「プランID|種類|作り方の版|見た目の要約」
const VIEW_META_KEY: &str = "raid-room-view";
/// 表示の作り方の版（表示の形を変えたら上げる。正本の版とは別）。
/// 上げたら、1つ前の版の表からも人の編集を読めるようにしておく（docs/specs/sheet-sync.md の 6）
/// - 1: 最初の版
/// - 2: 初めて開いた人への案内。タブの並びを変え、「担当」の上に案内の行、左に自分の列へのリンクの列を足した
/// - 3: 「コメント」に、返信を書く欄を足した
/// - 4: 軽減表に、書き出したときの時間の隠し列を足した
/// - 5: 「メンバー」を部屋に1つにし、軽減表の見出しで参加者を選ぶようにした。コメントを軽減表のメモの列に移した。
///   「担当」「コメント」をやめ、軽減表のタブの名前を、軽減表の名前だけにした
const VIEW_VERSION: u32 = 5;
/// 同期中の印の有効な長さ（秒）
const LOCK_SECS: f64 = 30.0;
/// 書いたあとの確かめで読めなかったとき、読み直すまでに待つ秒数（API の回数の上限は1分ごと）
const CHECK_WAITS: [f32; 3] = [2.0, 8.0, 20.0];
/// 読んでから書くまでのあいだに、ほかの人の同期が入ったとき、読み直す回数
const RETRIES: usize = 3;
// ─── 同期 ───

/// 表示用のタブの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewKind {
    /// 軽減表ごと
    Mitigation,
    /// 前の版の、軽減表ごとの「コメント」（もう作らない）
    Comments,
    /// 部屋に1つ
    Schedule,
    /// 部屋に1つ。前の版は軽減表ごとにあった
    Members,
}

/// 前の版の「担当」タブの種類（もう作らない）
const DUTIES: &str = "duties";

impl ViewKind {
    fn key(self) -> &'static str {
        match self {
            ViewKind::Mitigation => "mitigation",
            ViewKind::Comments => "comments",
            ViewKind::Schedule => "schedule",
            ViewKind::Members => "members",
        }
    }
    fn label(self) -> &'static str {
        match self {
            ViewKind::Mitigation => "軽減表",
            ViewKind::Comments => "コメント",
            ViewKind::Schedule => "日程",
            ViewKind::Members => "メンバー",
        }
    }
}

/// 前の版が作った、もう使わないタブ（軽減表ごとの「担当」「コメント」「メンバー」）
fn retired<'a>(info: &'a Value, plan_id: &'a str) -> impl Iterator<Item = &'a Value> {
    let old = [DUTIES, ViewKind::Comments.key(), ViewKind::Members.key()];
    sheets_of(info).filter(move |s| view_mark(s).is_some_and(|m| m.0 == plan_id && old.contains(&m.1.as_str())))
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
    /// 使う人の今日の日付（"2027-01-08"）。シートに年なしで書かれた日付を読むのに使う
    pub today: &'a str,
    /// アプリの今の、部屋の日程（docs/specs/schedule.md）
    pub schedule: &'a Schedule,
    /// 前回の同期の、部屋の日程の控え（この部屋をこの PC で同期したことがなければ None）
    pub schedule_base: Option<&'a Schedule>,
    /// 前回の同期の、部屋のメンバー（日程の控えの出欠は、この名前で書かれている）。分からなければ空
    pub people: &'a [Person],
    /// `people` を、アプリで直した名前にしたもの（[`raid_room_core::with_names`]。アプリの日程の出欠は、この名前で書かれている）
    pub shown: &'a [Person],
    /// 部屋の同期を始める前の `people`（部屋の2つ目からの軽減表では、`people` のほうが新しい）
    pub known: &'a [Person],
    /// アプリで枠を消した人の ID。どの軽減表にも参加していなければ、部屋からも外す
    pub leavers: &'a [String],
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
    /// 「メンバー」の直しが、まだ当たっていない軽減表（シートの中の ID）。もう一度同期すると当たる
    pub pending: Vec<String>,
    /// 部屋のメンバー（「メンバー」タブの順に）
    pub people: Vec<Person>,
}

/// シートの今の状態（読んだもの）
struct Fetched {
    /// スプレッドシートの情報（タブ・印・書式）
    info: Value,
    canon: Canon,
    /// 表示用のタブ（sheetId → グリッド）
    views: HashMap<i64, Grid>,
    /// 表示用のタブの、式は式のままの中身（書くときに、今の値と比べる）
    raw: HashMap<i64, Grid>,
    /// 表示用のタブの色とメモ（書く直前にだけ読む）
    paints: HashMap<i64, Paints>,
}

impl Fetched {
    /// ほかの人の同期が入ったかを見分ける値: 正本の版と、`_meta` の保護の ID（書くたびに作り直すので、新しい ID になる）
    fn stamp(&self) -> (u64, Vec<i64>) {
        let meta = sheets_of(&self.info).find(|s| sheet_title(s) == canon::META);
        let locks = meta.and_then(|s| s["protectedRanges"].as_array()).into_iter().flatten();
        (self.canon.revision(), locks.filter_map(|p| p["protectedRangeId"].as_i64()).collect())
    }

    fn put_views(&mut self, views: &[(i64, String, String)], tabs: Vec<(Grid, Grid)>) {
        for ((id, ..), (raw, values)) in views.iter().zip(tabs) {
            self.raw.insert(*id, raw);
            self.views.insert(*id, values);
        }
    }

    /// 表示用のタブ（sheetId, 名前, 種類）
    fn view_tabs(info: &Value) -> Vec<(i64, String, String)> {
        let view = |s: &Value| view_mark(s).map(|(_, kind, _, _)| (sheet_id_of(s), quote_sheet(sheet_title(s)), kind));
        sheets_of(info).filter_map(view).collect()
    }
}

/// 表示用のタブに、人が打った式があるか（アプリが式を書くのは、見出しと決まった列だけ）
fn has_typed_formula(kind: &str, grid: &Grid) -> bool {
    let (head, key_row, ours): (_, _, [&str; 2]) = if kind == ViewKind::Mitigation.key() {
        (HEADER_ROWS, KEY_ROW, [FIXED_KEYS[COL_TYPE_ICON], FIXED_KEYS[COL_MITIGATION]])
    } else if kind == ViewKind::Schedule.key() {
        (1, 0, [SCHEDULE_HEADERS[S_WEEKDAY], SCHEDULE_HEADERS[S_COUNT]])
    } else {
        (1, 0, [""; 2])
    };
    let key = |c: usize| grid.get(key_row).and_then(|r| r.get(c)).and_then(Value::as_str).unwrap_or_default();
    let typed = |c: usize, v: &Value| v.as_str().is_some_and(|s| s.starts_with('=')) && !ours.contains(&key(c));
    grid.iter().skip(head).any(|r| r.iter().enumerate().any(|(c, v)| typed(c, v)))
}

/// タブを読む。`plain` は値だけのタブ（正本）、`views` は表示用のタブ。
/// 返すのは、正本の中身と、表示用のタブごとの（式のままの中身, 値にした中身）。
/// 計算した値は、人が式を打ったタブだけで読む（軽減表を書いた直後は、計算が終わるまで10秒ほど待たされるため）
async fn read_tabs(sheets: &Sheets, plain: &[String], views: &[(i64, String, String)]) -> Result<(Vec<Grid>, Vec<(Grid, Grid)>), Error> {
    let titles: Vec<String> = plain.iter().chain(views.iter().map(|v| &v.1)).cloned().collect();
    let mut plain_grids = sheets.raw_batch(&titles).await?;
    let raw = plain_grids.split_off(plain.len().min(plain_grids.len()));
    let typed: Vec<String> = views.iter().zip(&raw).filter(|(v, g)| has_typed_formula(&v.2, g)).map(|(v, _)| v.1.clone()).collect();
    let computed: HashMap<String, Grid> = typed.iter().cloned().zip(sheets.values_batch(&typed).await?).collect();
    let pair = |(v, raw): (&(i64, String, String), Grid)| {
        let done = computed.get(&v.1);
        let value = |r: usize, c: usize, v: &Value| match v.as_str() {
            Some(s) if s.starts_with('=') => done.and_then(|g| g.get(r)).and_then(|x| x.get(c)).cloned().unwrap_or(json!("")),
            _ => v.clone(),
        };
        let row = |(r, x): (usize, &Vec<Value>)| x.iter().enumerate().map(|(c, v)| value(r, c, v)).collect();
        let values = raw.iter().enumerate().map(row).collect();
        (raw, values)
    };
    Ok((plain_grids, views.iter().zip(raw).map(pair).collect()))
}

/// このプラン（あれば）と部屋の表示用のタブの、色とメモを読む
async fn read_paints(sheets: &Sheets, info: &Value, plan_id: Option<&str>) -> Result<HashMap<i64, Paints>, Error> {
    let ours = |plan: &str| plan == ROOM || plan_id == Some(plan);
    let views = sheets_of(info).filter(|s| view_mark(s).is_some_and(|m| ours(&m.0)));
    let titles: Vec<String> = views.map(|s| quote_sheet(sheet_title(s))).collect();
    let read = sheets.cells(&titles, paint::READ_FIELDS).await?;
    Ok(read.iter().map(|s| (sheet_id_of(s), Paint::read_tab(s))).collect())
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

/// 表示用のタブの印の値と、メタデータの ID
fn mark_value(s: &Value) -> Option<(&str, i64)> {
    let m = s["developerMetadata"].as_array()?.iter().find(|m| m["metadataKey"].as_str() == Some(VIEW_META_KEY))?;
    Some((m["metadataValue"].as_str()?, m["metadataId"].as_i64()?))
}

/// 表示用のタブの印の、書いたときの要約
fn mark_look(s: &Value) -> Option<&str> {
    mark_value(s)?.0.split('|').nth(3)
}

/// 表示用のタブの印（プランID, 種類, 版）とメタデータの ID
fn view_mark(s: &Value) -> Option<(String, String, u32, i64)> {
    let (v, id) = mark_value(s)?;
    let mut it = v.split('|');
    Some((it.next()?.to_string(), it.next()?.to_string(), it.next()?.parse().ok()?, id))
}

/// プランの、その種類の表示用のタブ
fn find_view<'a>(info: &'a Value, plan_id: &str, kind: ViewKind) -> Option<&'a Value> {
    sheets_of(info).find(|s| view_mark(s).is_some_and(|(p, k, _, _)| p == plan_id && k == kind.key()))
}

async fn fetch(sheets: &Sheets) -> Result<Fetched, Error> {
    let info = sheets
        .get("properties(title),sheets(properties(sheetId,title,index,hidden,gridProperties(rowCount,columnCount)),developerMetadata(metadataId,metadataKey,metadataValue),conditionalFormats,protectedRanges(protectedRangeId),columnGroups)")
        .await?;
    let titles: Vec<&str> = sheets_of(&info).map(sheet_title).collect();
    let canon_names: Vec<&str> = canon::TABS.iter().map(|(n, _)| *n).filter(|n| titles.contains(n)).collect();
    let views = Fetched::view_tabs(&info);
    let (grids, tabs) = read_tabs(sheets, &canon_names.iter().map(|n| quote_sheet(n)).collect::<Vec<_>>(), &views).await?;
    let mut f = Fetched { info, canon: Canon::default(), views: HashMap::new(), raw: HashMap::new(), paints: HashMap::new() };
    for (name, g) in canon_names.iter().zip(grids.iter()) {
        f.canon.tabs.insert(name.to_string(), RawTab::from_grid(g));
    }
    f.put_views(&views, tabs);
    Ok(f)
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
    // メンバーは最後（軽減表の対象とコメントは、書き出したときの名前でメンバーを指しているため）。
    // 軽減表ごとのコメントとメンバーは、前の版のもの
    for kind in [ViewKind::Mitigation, ViewKind::Comments, ViewKind::Members] {
        let Some(id) = find_view(&f.info, plan_id, kind).map(sheet_id_of) else { continue };
        let Some(grid) = f.views.get(&id) else { continue };
        if kind == ViewKind::Mitigation {
            edits.deleted_rows.extend(deleted_rows(plan, book, grid));
        }
        let result = match kind {
            ViewKind::Mitigation => apply_grid_edits(plan, book, grid),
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
        f.canon.read_plan(plan_id, &mut warnings).ok_or_else(|| Error::Format(format!("シートに軽減表 {plan_id} がありません")))?;
    let mut edits = SheetEdits { warnings: warnings.into_iter().map(Into::into).collect(), ..Default::default() };
    let heads = read_heads(&f, plan_id, skills, &plan)?;
    let broken = apply_views(&f, plan_id, skills, &mut plan, &mut edits)?;
    let (mut roster, _) = read_roster(&f, "");
    let book = book_for(skills, &plan)?;
    edits.merge(roster.apply(plan_id, &mut plan, book, &heads));
    edits.merge(roster.edits);
    edits.warnings.extend(broken.iter().map(|(_, kind, r)| format!("{}: {r}", kind.label()).into()));
    Ok((plan, edits))
}

/// 同期する（docs/specs/sheet-sync.md の 5.1）。ぶつかりがあれば何も書かずに返す。
/// スキル定義はプランのパッチ（`Plan::game_version`）の版を `skills` から選ぶ
pub async fn sync(sheets: &Sheets, skills: &SkillLibrary, req: &SyncRequest<'_>) -> Result<SyncOutcome, Error> {
    let (mut report, tabs) = match write_once(sheets, skills, req).await? {
        Step::Written(r, t) => (r, t),
        Step::Outcome(o) => return Ok(o),
    };
    let damaged = match misplaced(sheets, &tabs).await {
        Ok(d) => d,
        Err(e) => {
            // 書き込みは済んでいる。ずれていれば次の同期が人の編集として読んでしまうので、見てもらう
            let names: Vec<String> = tabs.iter().map(|v| format!("「{}」", v.title)).collect();
            report.notes.push(format!(
                "同期はできましたが、書いたとおりになったかを確かめられませんでした（{e}）。次に同期する前に、シートの{}を見てください。攻撃の名前と時間などが合っていなければ、同期の最中に行や列が動いています。そのタブを削除してから同期すると、正しい内容で作り直します",
                names.concat()
            ));
            return Ok(SyncOutcome::Done(report));
        }
    };
    if damaged.is_empty() {
        return Ok(SyncOutcome::Done(report));
    }
    // 書いている最中に行や列が挿入・削除され、別の行に書いたおそれがある。だれかがそれを人の編集として読む前に、表示用のタブから外す
    // （人が書いたものが入っているかもしれないので残す）
    let mut reqs = Vec::new();
    for v in damaged {
        reqs.push(rename(v.tab.id, &v.aside));
        reqs.extend(v.mark.map(delete_mark));
        report.notes.push(format!(
            "同期の最中に「{}」の行か列が挿入・削除されたので、「{}」として残し、新しく作り直しました。直したものと、自分で足した列・色・メモは、新しいタブに移してください",
            v.title, v.aside
        ));
    }
    sheets.batch_update(reqs).await?;
    // 正本は正しいので、もう一度同期すれば新しいタブができる。できなくても、次の同期で（だれのでも）できる
    let next = SyncRequest {
        local: &report.plan,
        base: Some(&report.plan),
        plan: PlanChoice::Existing(report.plan_id.clone()),
        schedule: &report.schedule,
        schedule_base: Some(&report.schedule),
        people: &report.people,
        shown: &report.people,
        ..*req
    };
    if let Ok(Step::Written(mut again, _)) = write_once(sheets, skills, &next).await {
        let mut edits = std::mem::take(&mut report.sheet_edits);
        edits.merge(std::mem::take(&mut again.sheet_edits));
        again.sheet_edits = edits;
        again.notes.splice(0..0, std::mem::take(&mut report.notes));
        report = again;
    }
    Ok(SyncOutcome::Done(report))
}

/// 1回の読み書きの結果。`R` は書いたことの報告
enum Step<R> {
    Written(R, Vec<View>),
    Outcome(SyncOutcome),
}

/// 書いた表示用のタブ
struct View {
    title: String,
    tab: Tab,
    /// 印の ID
    mark: Option<i64>,
    /// 別の行に書いてしまったとき、残しておく名前
    aside: String,
}

/// 書いたとおりになっていない表示用のタブ
async fn misplaced<'a>(sheets: &Sheets, views: &'a [View]) -> Result<Vec<&'a View>, Error> {
    let titles: Vec<String> = views.iter().map(|v| quote_sheet(&v.title)).collect();
    let mut after = sheets.raw_batch(&titles).await;
    for secs in CHECK_WAITS {
        if after.is_ok() {
            break;
        }
        sheets.wait(secs).await;
        after = sheets.raw_batch(&titles).await;
    }
    Ok(views.iter().zip(&after?).filter(|(v, g)| !v.tab.landed(g)).map(|(v, _)| v).collect())
}

/// 読んで、合わせて、書く
async fn write_once(sheets: &Sheets, skills: &SkillLibrary, req: &SyncRequest<'_>) -> Result<Step<Box<SyncReport>>, Error> {
    let paints = match &req.plan {
        PlanChoice::Existing(id) => Some(id.as_str()),
        _ => None,
    };
    write_locked(sheets, (req.client, req.now), paints, |f| plan_sync(f, skills, req)).await
}

/// 読んで、`plan` で書くものを決めて、書く。あいだにほかの人の同期が入ったら、読むところからやり直す。
/// `client` は同期する人の名前と今の時刻、`paints` は色とメモも読むプラン（部屋の日程の分は、いつも読む）
async fn write_locked<R>(
    sheets: &Sheets,
    client: (&str, f64),
    paints: Option<&str>,
    plan: impl Fn(&Fetched) -> Result<Planned<R>, Error>,
) -> Result<Step<R>, Error> {
    let lock = format!("{}|{}", client.0, client.1 + LOCK_SECS);
    for _attempt in 0..RETRIES {
        let mut f = fetch(sheets).await?;
        check_schema(&f)?;
        if let Some(who) = locked_by(&f.canon, client) {
            return Ok(Step::Outcome(SyncOutcome::Busy(who)));
        }
        let mut planned = plan(&f)?;
        if f.canon.exists() && matches!(&planned, Planned::Write(w) if !w.requests.is_empty()) {
            // 同期中の印を足してから、読み直す。印は足した順に並ぶので、いちばん上の人だけが書く
            sheets.append_row(&quote_sheet(canon::META), &["lock", &lock]).await?;
            let views = Fetched::view_tabs(&f.info);
            let (meta, tabs) = read_tabs(sheets, &[quote_sheet(canon::META)], &views).await?;
            let meta = meta.first().map(RawTab::from_grid).unwrap_or_default();
            let now = Canon { tabs: HashMap::from([(canon::META.to_string(), meta)]) };
            if let Some(who) = locked_by(&now, client) {
                return Ok(Step::Outcome(SyncOutcome::Busy(who)));
            }
            // 読んだあとに、ほかの人が書き終えていた（その人が `_meta` を書き直すと、こちらの印も消える）
            if now.revision() != f.canon.revision() || !now.locks().contains(&lock) {
                continue;
            }
            // 読んだあとに人が書いたものも入れて、もう一度合わせる。ここから書き終わるまでは1秒ほど
            f.put_views(&views, tabs);
            // 色とメモは値のあとに読む（あいだに行が挿入されてずれても、書いたあとの確かめで分かる）
            f.paints = read_paints(sheets, &f.info, paints).await?;
            planned = plan(&f)?;
        }
        let w = match planned {
            Planned::Write(w) => w,
            Planned::Outcome(o) => return Ok(Step::Outcome(o)),
        };
        // ほかの人の同期が入ると、読んだときの保護の ID がもうないので、全体が失敗する
        // （batchUpdate は全部当たるか、全部当たらないか）。そのときも読み直す
        match sheets.batch_update(w.requests).await {
            Ok(_) => return Ok(Step::Written(w.report, w.tabs)),
            Err(Error::Api(e)) => {
                if fetch(sheets).await?.stamp() == f.stamp() {
                    return Err(Error::Api(e));
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(Step::Outcome(SyncOutcome::Busy("ほかの人".into())))
}

fn check_schema(f: &Fetched) -> Result<(), Error> {
    if f.canon.schema() > canon::SCHEMA {
        return Err(Error::Format("新しい版のアプリで作られたシートです。アプリを新しい版にしてから同期してください".into()));
    }
    Ok(())
}

/// 自分より先に同期を始めた人がいれば、その名前（期限の切れた印は数えない）
fn locked_by(canon: &Canon, (client, now): (&str, f64)) -> Option<String> {
    let locks = canon.locks();
    let valid = locks.iter().filter_map(|l| {
        let (holder, until) = l.rsplit_once('|')?;
        (until.parse::<f64>().ok()? > now).then_some(holder)
    });
    valid.take_while(|h| *h != client).next().map(str::to_string)
}

struct Write<R> {
    /// 空なら、書かなくてよい
    requests: Vec<Value>,
    report: R,
    /// 書いた表示用のタブ
    tabs: Vec<View>,
}

enum Planned<R> {
    Write(Write<R>),
    Outcome(SyncOutcome),
}

/// 知らないパッチ（このアプリより新しい）のプランは書かない
pub(crate) fn book_for<'a>(skills: &'a SkillLibrary, plan: &Plan) -> Result<&'a SkillBook, Error> {
    skills.for_plan(plan).ok_or_else(|| {
        Error::Format(format!(
            "この軽減表は新しいパッチ（{}）のスキル定義で作られています。アプリを新しい版にしてから同期してください",
            plan.game_version
        ))
    })
}

/// 3者のパッチをそろえる（docs/runbooks/skills-update.md）。片方がパッチを変えていたら、ほかの2つも同じように移してから合わせる。
/// 移し方は決まっているので、控えとシートの同じ配置は同じように移り、本当の編集だけが違いとして残る。
/// 両方が別のパッチに変えていたら、アプリの側にそろえて知らせる
pub(crate) fn align_versions(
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

/// シートの今（正本に、表示用のタブの人の編集を当てたもの）
struct Remote {
    /// 正本にないプランなら None
    plan: Option<Plan>,
    schedule: Schedule,
    /// 軽減表のタブの編集
    edits: SheetEdits,
    /// 「日程」タブの編集
    days: SheetEdits,
    /// 読めなかった軽減表のタブ（sheetId と理由）
    broken: Vec<(i64, String)>,
    /// 読めなかった「日程」タブ
    days_broken: Option<(i64, String)>,
    /// 部屋のメンバー（「メンバー」タブの今）
    roster: Roster,
    /// 正本の、読めなかった行
    unread: Vec<String>,
}

/// シートの今を読む。人が足したものの ID の末尾は `salt` ＋「s」にする
/// （アプリで足した、まだ同期していないものと同じ ID になって、混ざらないように）
fn read_remote(f: &Fetched, skills: &SkillLibrary, plan_id: &str, known: &[Person], salt: &str, today: &str) -> Result<Remote, Error> {
    let salt = format!("{salt}s");
    let (mut edits, mut broken, mut unread) = (SheetEdits::default(), Vec::new(), Vec::new());
    let mut plan = f.canon.read_plan(plan_id, &mut unread);
    let mut heads = Vec::new();
    if let Some(p) = &mut plan {
        p.id_salt = salt.clone();
        heads = read_heads(f, plan_id, skills, p)?;
        broken.extend(apply_views(f, plan_id, skills, p, &mut edits)?.into_iter().map(|(id, _, reason)| (id, reason)));
    }
    // メンバーと参加者は、軽減表のあとに当てる（軽減表の対象は、書き出したときの名前なので）
    let (mut roster, members_broken) = read_roster(f, &salt);
    roster.known = known.to_vec();
    broken.extend(members_broken);
    if let Some(p) = &mut plan {
        let book = book_for(skills, p)?;
        edits.merge(roster.apply(plan_id, p, book, &heads));
    }
    let mut schedule = f.canon.read_schedule(&mut unread);
    let (mut days, mut days_broken) = (SheetEdits::default(), None);
    if let Some(sheet) = find_view(&f.info, ROOM, ViewKind::Schedule)
        && let Some(grid) = f.views.get(&sheet_id_of(sheet))
    {
        let id = sheet_id_of(sheet);
        match apply_schedule_edits(&mut schedule, grid, &salt, today) {
            Ok(e) => days = e,
            Err(reason) => days_broken = Some((id, reason)),
        }
    }
    Ok(Remote { plan, schedule, edits, days, broken, days_broken, roster, unread })
}

/// 軽減表の見出しで選び直された参加者。`plan` は人の編集を当てる前の正本
fn read_heads(f: &Fetched, plan_id: &str, skills: &SkillLibrary, plan: &Plan) -> Result<Vec<HeadEdit>, Error> {
    let grid = find_view(&f.info, plan_id, ViewKind::Mitigation).and_then(|s| f.views.get(&sheet_id_of(s)));
    Ok(grid.map(|g| Ok::<_, Error>(head_edits(plan, book_for(skills, plan)?, g))).transpose()?.unwrap_or_default())
}

/// 部屋のメンバーの今。タブが読めなければ、正本から（そのタブの sheetId と理由も返す）
fn read_roster(f: &Fetched, salt: &str) -> (Roster, Option<(i64, String)>) {
    let id = find_view(&f.info, ROOM, ViewKind::Members).map(sheet_id_of);
    match Roster::read(&f.canon, id.and_then(|id| f.views.get(&id)), salt) {
        Ok(r) => (r, None),
        // タブがなければ、いつも読める
        Err(reason) => (Roster::read(&f.canon, None, salt).unwrap_or_default(), id.map(|id| (id, reason))),
    }
}

/// 読んだ状態から、書くもの（または、書かずに返す結果）を決める。通信しない
fn plan_sync(f: &Fetched, skills: &SkillLibrary, req: &SyncRequest<'_>) -> Result<Planned<Box<SyncReport>>, Error> {
    let plans = f.canon.plans();
    let (plan_id, is_new) = match &req.plan {
        PlanChoice::Existing(id) if plans.iter().any(|p| &p.id == id) => (id.clone(), false),
        PlanChoice::Existing(_) => return Ok(Planned::Outcome(SyncOutcome::ChoosePlan(plans))),
        PlanChoice::New(id) => (id.clone(), true),
        PlanChoice::Unknown(id) if plans.is_empty() => (id.clone(), true),
        PlanChoice::Unknown(_) => return Ok(Planned::Outcome(SyncOutcome::ChoosePlan(plans))),
    };
    let Remote { plan: remote, schedule: remote_schedule, mut edits, days, mut broken, days_broken, mut roster, unread: mut notes } =
        read_remote(f, skills, &plan_id, req.known, &req.local.id_salt, req.today)?;
    edits.merge(days);
    broken.extend(days_broken);
    let edited = remote.clone();
    // ぶつかり（プランと日程の両方。どちらかにあれば何も書かずに選んでもらう）
    let mut conflicts_all: Vec<Conflict> = Vec::new();
    let (mut base, mut local) = (req.base.cloned(), req.local.clone());
    notes.extend(roster.align(req.people, req.shown, base.as_mut(), &mut local, edited.as_ref()));
    let mut merged = if is_new {
        book_for(skills, &local)?;
        let mut p = local;
        p.sort();
        p
    } else {
        let mut remote = remote.unwrap_or_default();
        match base {
            None => {
                book_for(skills, &remote)?;
                notes.append(&mut edits.dropped);
                remote
            }
            Some(mut base) => {
                align_versions(skills, &mut base, &mut local, &mut remote, &mut notes)?;
                let (p, conflicts, mnotes) = merge3(&base, &local, &remote, book_for(skills, &local)?, req.choices);
                conflicts_all.extend(conflicts);
                notes.extend(mnotes.texts("アプリ", "シート"));
                p
            }
        }
    };
    let book = book_for(skills, &merged)?;
    one_seat_each(&mut merged, edited.as_ref(), book, &mut notes);
    // 部屋の日程（プランとは別に、部屋に1つ）
    let before = f.canon.read_plan(&plan_id, &mut Vec::new());
    let short = short_name(&plans, &plan_id, &merged.title);
    notes.extend(roster.settle(&plan_id, &mut merged, req.leavers));
    edits.merge(std::mem::take(&mut roster.edits));
    edits.kept.extend(roster.unread());
    // 出欠は名前で結んでいる。名前の変わった人は、部屋で1度だけ直す（軽減表ごとに直すと、入れ替えた名前が元に戻る）
    let renames = roster.renames().unwrap_or_else(|| before.as_ref().map(|p| p.renames_to(&merged)).unwrap_or_default());
    let schedule = sync_schedule(remote_schedule, &renames, (&merged, &roster), req, &mut conflicts_all, &mut edits.notes);
    if !conflicts_all.is_empty() {
        return Ok(Planned::Outcome(SyncOutcome::Conflicts(conflicts_all)));
    }
    // 版を持たない古いプランは、読んだ版（最初の版）をはっきり書く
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
            reqs.push(delete_mark(mid));
        }
        notes.push(format!("「{}」が読めなかったので（{reason}）、「{new_title}」として残し、新しく作り直しました。そこで直したものがあれば、新しいタブに移してください", sheet_title(s)));
    }

    let is_broken = |s: &Value| broken.iter().any(|(id, _)| *id == sheet_id_of(s));

    // 正本
    let mut canon = f.canon.clone();
    canon.write_plan(&plan_id, &merged, &short);
    roster.write(&mut canon);
    canon.write_schedule(&schedule);
    canon.set_meta("schema", &canon::SCHEMA.to_string());
    canon.set_meta("revision", &(f.canon.revision() + 1).to_string());
    canon.clear_locks();
    for (name, _) in canon::TABS {
        let existing = sheets_of(&f.info).find(|s| sheet_title(s) == name);
        if existing.is_none() {
            taken.push(name.to_string());
        } else if name != canon::META && canon.tab(name).same_as(&f.canon.tab(name)) {
            continue;
        }
        canon_tab_requests(existing, name, &canon.tab(name), &mut next_id, &mut reqs);
    }

    // 表示用のタブ
    let table = build_table(&merged, book);
    let no_grid = Grid::new();
    let view = |s: Option<&Value>| s.map(sheet_id_of).and_then(|id| f.raw.get(&id).or(f.views.get(&id))).unwrap_or(&no_grid);
    let labels = Names::new(before.as_ref(), &f.canon, view(find_view(&f.info, &plan_id, ViewKind::Mitigation)), &renames);
    let (row_label, col_label) = (|id: &str| labels.row(id), |key: &str| labels.col(key));
    let to = |tab, rows, cols| Written { tab, rows, cols, row_label: &row_label, col_label: &col_label };
    let keys = table.keys();
    let mut lost =
        vec![(IN_MITIGATION, rescue_cells(&mut edits, &to(IN_MITIGATION, table.rows.iter().map(|r| r.id.as_str()).collect(), &keys)))];
    // 読めない出欠のある人の列は、その人が部屋から外れても、直されるまで残す
    labels.rename_columns(&mut edits.kept);
    let mut day_cols = columns(&schedule, &roster.names());
    // 前に書いたメンバーの列（名前を変えた・枠を消したなど、もういらなければ消す）
    let names: Vec<String> = f.canon.read_people().into_iter().map(|p| p.name).chain(f.canon.member_names()).collect();
    let old_cols = columns(&f.canon.read_schedule(&mut Vec::new()), &names);
    let apps = |key: &str| old_cols.iter().chain(&day_cols).any(|c| c == key) || renames.iter().any(|r| r.1 == key);
    for c in unread_columns(&mut edits.kept, apps) {
        if !day_cols.contains(&c) {
            day_cols.push(c);
        }
    }
    let day_heads: Vec<String> = SCHEDULE_HEADERS.iter().map(|h| h.to_string()).chain(day_cols.iter().cloned()).collect();
    lost.push((
        IN_SCHEDULE,
        rescue_cells(&mut edits, &to(IN_SCHEDULE, schedule.sessions.iter().map(|s| s.id.as_str()).collect(), &day_heads)),
    ));
    let member_heads = ROSTER_HEADERS.map(String::from);
    lost.push((IN_MEMBERS, rescue_cells(&mut edits, &to(IN_MEMBERS, roster.shown().map(|r| r.id.as_str()).collect(), &member_heads))));
    let days_grid = view(find_view(&f.info, ROOM, ViewKind::Schedule));
    let day_ids = leftover::row_ids(days_grid, 0, SCHEDULE_HEADERS[S_ID], &edits.adopted, IN_SCHEDULE);
    let days_sheet = (!edits.unsorted.contains_key(IN_SCHEDULE)).then_some((days_grid, day_ids.as_slice()));
    edits.notes.extend(leftover::gone_days(req.schedule, &schedule, days_sheet));
    let kept = |edits: &SheetEdits, tab: &str| -> Vec<usize> {
        let row = |k: &Kept| match k {
            Kept::Row { row, .. } if tab == IN_MITIGATION => Some(*row),
            Kept::Line { row, tab: t, .. } if *t == tab => Some(*row),
            _ => None,
        };
        edits.kept.iter().filter_map(row).collect()
    };
    let adopted = |edits: &SheetEdits, tab: &str| -> Vec<(usize, String)> {
        edits.adopted.iter().filter(|a| a.0 == tab).map(|a| (a.1, a.2.clone())).collect()
    };
    let no_paints = Paints::new();
    let now = |existing: Option<&Value>| {
        let id = existing.map(sheet_id_of)?;
        Some((f.raw.get(&id).or(f.views.get(&id))?, f.paints.get(&id).unwrap_or(&no_paints)))
    };
    let mut tabs: Vec<View> = Vec::new();
    // 書いた表示用のタブの ID と、新しく作ったか
    let mut placed: Vec<(ViewKind, i64, bool)> = Vec::new();
    let version = |s: Option<&Value>| s.and_then(view_mark).map(|m| m.2);
    // 同じ名前のタブがほかにあれば（人が作ったもの）、そちらの名前を変えて残す
    let make_room = |title: &str, existing: Option<&Value>, reqs: &mut Vec<Value>, taken: &mut Vec<String>| {
        let other = |s: &&Value| sheet_title(s) == title && existing.is_none_or(|e| sheet_id_of(e) != sheet_id_of(s)) && !is_broken(s);
        if let Some(s) = sheets_of(&f.info).find(other) {
            let aside = unique_title(&format!("{title}（前のもの）"), taken);
            reqs.push(rename(sheet_id_of(s), &aside));
            taken.push(aside);
        }
    };
    let title = if short.is_empty() { ViewKind::Mitigation.label().to_string() } else { short.clone() };
    let existing = find_view(&f.info, &plan_id, ViewKind::Mitigation).filter(|s| !is_broken(s));
    make_room(&title, existing, &mut reqs, &mut taken);
    let start = reqs.len();
    let grid = view(existing);
    let ids = leftover::row_ids(grid, KEY_ROW, FIXED_KEYS[COL_ID], &edits.adopted, IN_MITIGATION);
    let typed = typed_over(ViewKind::Mitigation, grid, &ids, before.as_ref(), edits.unsorted.contains_key(IN_MITIGATION));
    let shape = Shape {
        head: HEADER_ROWS,
        frozen: (VISIBLE_HEADER_ROWS, COL_NAME + 1),
        key_row: KEY_ROW,
        cols: table.keys(),
        rows: table.rows.iter().map(|r| r.id.clone()).collect(),
        ours: &|_| true,
        adopted: adopted(&edits, IN_MITIGATION),
        unsorted: edits.unsorted.get(IN_MITIGATION).cloned(),
        kept: kept(&edits, IN_MITIGATION),
        spare: SPARE_ROWS,
        marks: vec![COL_ID, COL_SNAP],
        renamed: Vec::new(),
        typed,
        label: &|r| labels.row(&ids[r]),
    };
    let groups = Groups::of_notes(existing, now(existing).map(|n| n.0));
    groups.close(&mut reqs);
    let mut tab = open_tab(existing, now(existing), &title, &shape, &mut next_id, &mut reqs);
    lost.push((IN_MITIGATION, tell_moved(IN_MITIGATION, &shape, &tab, grid, &labels, &mut edits.notes)));
    edits.follow(IN_MITIGATION, |r| tab.row_now(r), |c| tab.col_now(c));
    main_tab_requests(&merged, &roster.choices(), &mut tab, &table, &edits, &mut reqs);
    notes.extend(deleted_row_notes(&merged, &roster, &table, &edits));
    let (id, end) = (tab.id, tab.end);
    let look = finish_view(existing, tab, title, start, &mut reqs, &mut taken, &mut tabs);
    if reqs.len() > start {
        groups.open(id, &table.keys(), &mut reqs);
        reqs.push(fit_rows(id, HEADER_ROWS, end));
    }
    view_mark_requests(existing, id, &plan_id, ViewKind::Mitigation, &look, &mut reqs);
    placed.push((ViewKind::Mitigation, id, existing.is_none()));
    let mut from_old = version(existing).is_some_and(|v| v < ARRANGED_SINCE);
    // 前の版の、もう使わないタブは、人が書いたものが残っているかもしれないので、消さずに隠す
    let old: Vec<&Value> = retired(&f.info, &plan_id).filter(|s| !is_broken(s)).collect();
    for s in &old {
        let aside = unique_title(&format!("{}（前の版）", sheet_title(s)), &taken);
        reqs.push(set_aside(sheet_id_of(s), &aside));
        reqs.extend(view_mark(s).map(|m| delete_mark(m.3)));
        taken.push(aside);
        from_old = true;
    }
    if !old.is_empty() {
        let names: String = old.iter().map(|s| format!("「{}」", sheet_title(s))).collect();
        notes.push(format!("{names}のタブは使わなくなったので、隠しました（消してはいません）。コメントは軽減表の「メモ」に、メンバーは部屋に1つの「メンバー」にまとめました"));
    }
    // 部屋のタブ（部屋に1つ。プランの名前は付けない）
    for kind in [ViewKind::Schedule, ViewKind::Members] {
        let title = kind.label();
        let existing = find_view(&f.info, ROOM, kind).filter(|s| !is_broken(s));
        make_room(title, existing, &mut reqs, &mut taken);
        let start = reqs.len();
        let grid = view(existing);
        let tab = if kind == ViewKind::Members {
            let ids = leftover::row_ids(grid, 0, ROSTER_HEADERS[R_ID], &edits.adopted, IN_MEMBERS);
            let shape = Shape {
                head: 1,
                frozen: (1, 0),
                key_row: 0,
                cols: ROSTER_HEADERS.iter().map(|h| h.to_string()).collect(),
                rows: roster.shown().map(|r| r.id.clone()).collect(),
                ours: &|_| false,
                adopted: adopted(&edits, IN_MEMBERS),
                unsorted: None,
                kept: kept(&edits, IN_MEMBERS),
                spare: MEMBER_SPARE_ROWS,
                marks: vec![R_ID, R_SNAP],
                renamed: Vec::new(),
                typed: Vec::new(),
                label: &|r| labels.row(&ids[r]),
            };
            let mut tab = open_tab(existing, now(existing), title, &shape, &mut next_id, &mut reqs);
            lost.push((IN_MEMBERS, tell_moved(IN_MEMBERS, &shape, &tab, grid, &labels, &mut edits.notes)));
            edits.follow(IN_MEMBERS, |r| tab.row_now(r), |c| tab.col_now(c));
            roster_tab_requests(&roster, &mut tab, &edits, &mut reqs);
            tab
        } else {
            let ids = leftover::row_ids(grid, 0, SCHEDULE_HEADERS[S_ID], &edits.adopted, IN_SCHEDULE);
            let shape = Shape {
                head: 1,
                frozen: (1, S_WEEKDAY + 1),
                key_row: 0,
                cols: day_heads.clone(),
                rows: schedule.sessions.iter().map(|s| s.id.clone()).collect(),
                ours: &|name| old_cols.iter().any(|b| b == name),
                adopted: adopted(&edits, IN_SCHEDULE),
                unsorted: edits.unsorted.get(IN_SCHEDULE).cloned(),
                kept: kept(&edits, IN_SCHEDULE),
                spare: SPARE_ROWS,
                marks: vec![S_ID, S_SNAP],
                renamed: renames.clone(),
                typed: typed_over(kind, grid, &ids, None, false),
                label: &|r| labels.row(&ids[r]),
            };
            let mut tab = open_tab(existing, now(existing), title, &shape, &mut next_id, &mut reqs);
            lost.push((IN_SCHEDULE, tell_moved(IN_SCHEDULE, &shape, &tab, grid, &labels, &mut edits.notes)));
            edits.follow(IN_SCHEDULE, |r| tab.row_now(r), |c| tab.col_now(c));
            schedule_tab_requests(&schedule, &day_cols, &mut tab, &edits.kept, req.today, &mut reqs);
            tab
        };
        let id = tab.id;
        let look = finish_view(existing, tab, title.to_string(), start, &mut reqs, &mut taken, &mut tabs);
        view_mark_requests(existing, id, ROOM, kind, &look, &mut reqs);
        placed.push((kind, id, existing.is_none()));
        from_old |= version(existing).is_some_and(|v| v < ARRANGED_SINCE);
    }
    // 軽減表を左から順に、そのあとに日程とメンバー。人が並べ替えた順を戻さないよう、動かすのは作ったタブだけ（前の版から上がったときは1度だけ全部）
    let ours = |kind: ViewKind| placed.iter().find(|p| p.0 == kind).map(|p| (p.1, p.2));
    let mut order: Vec<(i64, bool)> = Vec::new();
    for p in canon.plans() {
        let there = find_view(&f.info, &p.id, ViewKind::Mitigation).map(|s| (sheet_id_of(s), false));
        order.extend(if p.id == plan_id { ours(ViewKind::Mitigation) } else { there });
    }
    order.extend([ViewKind::Schedule, ViewKind::Members].into_iter().filter_map(ours));
    if from_old {
        reqs.extend(arrange_tabs(&order.iter().map(|p| p.0).collect::<Vec<_>>()));
    } else {
        reqs.extend(place_new_tabs(&order, sheets_of(&f.info).map(sheet_id_of).collect()));
    }
    edits.notes.extend(leftover::lost_notes(&lost));
    notes.splice(0..0, notice_texts(&edits.plan_notes()));
    let mut plan = merged;
    plan.id_salt = req.local.id_salt.clone();
    Ok(Planned::Write(Write {
        requests: reqs,
        tabs,
        report: Box::new(SyncReport {
            plan_id,
            plan,
            sheet_edits: edits,
            notes,
            schedule,
            pending: roster.pending(),
            people: roster.people(),
            sheet_title: f.info["properties"]["title"].as_str().unwrap_or_default().to_string(),
        }),
    }))
}

/// タブの名前に付ける、プランの短い名前。プランの名前に付いていく。
/// ほかのプランと同じ名前なら、数字を付ける（タブの名前は重ねられない）
fn short_name(plans: &[PlanSummary], plan_id: &str, title: &str) -> String {
    let numbered = |p: &&PlanSummary| p.short.strip_prefix(&p.title).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
    let own = plans.iter().find(|p| p.id == plan_id).filter(|p| !p.short.is_empty());
    if let Some(p) = own.filter(|p| p.title == title && numbered(p)) {
        return p.short.clone();
    }
    // 部屋のタブの名前も使えない
    let room = [ViewKind::Schedule, ViewKind::Members].map(|k| k.label().to_string());
    let taken: Vec<String> = plans.iter().filter(|p| p.id != plan_id).map(|p| p.short.clone()).chain(room).collect();
    unique_title(title, &taken)
}

/// 表示用のタブの要求（`reqs` の `start` から後ろ）を仕上げる。前に書いたときから値も見た目も変わっていなければ、何も書かない
/// （書かなければ、同時に書かれたものとぶつかることもない）。見た目の要約を返す
fn finish_view(
    existing: Option<&Value>,
    tab: Tab,
    title: String,
    start: usize,
    reqs: &mut Vec<Value>,
    taken: &mut Vec<String>,
    tabs: &mut Vec<View>,
) -> String {
    let look = tab.look(reqs);
    let before = existing.and_then(mark_look);
    if tab.unchanged() && before == Some(look.as_str()) && existing.is_some_and(|s| sheet_title(s) == title) {
        reqs.truncate(start);
    } else {
        let aside = unique_title(&format!("{title}（読めなかった分）"), taken);
        taken.push(aside.clone());
        tabs.push(View { title, tab, mark: existing.and_then(mark_value).map(|m| m.1), aside });
    }
    look
}

/// 表示用のタブの印（なければ作り、版か見た目が違えば直す）
fn view_mark_requests(existing: Option<&Value>, id: i64, plan_id: &str, kind: ViewKind, look: &str, reqs: &mut Vec<Value>) {
    let value = format!("{plan_id}|{}|{VIEW_VERSION}|{look}", kind.key());
    match existing.and_then(mark_value) {
        Some((v, mid)) if v != value => {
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

/// 同じ人が2つの枠に入っていたら（2人が別々に同じ人を足した、ログで置き換えた軽減表に、ほかの人の直した枠が残った）、
/// シートにある枠にまとめる
fn one_seat_each(merged: &mut Plan, remote: Option<&Plan>, book: &SkillBook, notes: &mut Vec<String>) {
    let twice = |p: &Plan| {
        let pairs = p.members.iter().enumerate().flat_map(|(i, a)| p.members[i + 1..].iter().map(move |b| (a, b)));
        pairs.into_iter().find(|(a, b)| !a.person.is_empty() && a.person == b.person).map(|(a, b)| (a.id.clone(), b.id.clone()))
    };
    while let Some((a, b)) = twice(merged) {
        let there = |id: &String| remote.is_some_and(|r| r.member(id).is_some());
        let (from, to) = if there(&b) && !there(&a) { (a, b) } else { (b, a) };
        let name = merged.member(&to).map(|m| m.name.clone()).unwrap_or_default();
        let lost = merged.fold_member(book, &from, &to);
        let gone = if lost > 0 { format!("。使えないスキル {lost}件は外れました") } else { String::new() };
        notes.push(format!("「{name}」の枠が2つになっていたので、1つにまとめました{gone}"));
    }
}

/// 部屋の日程を合わせる（docs/specs/schedule.md）。シートの今（「日程」タブの人の編集を当てたもの）と、アプリの変更を3者で合わせる。
/// 控えがなければ（この部屋をこの PC で初めて同期する）、シートの日程に、手元で足した練習日を足す。
/// 出欠はメンバーの名前で結んでいるので、名前が変わった人（`renames` は、シートの前の名前から。`merged` は合わせたあと）は、
/// 3者とも新しい名前にそろえてから合わせる。枠の人が交代しただけなら、名前は変わっていない
fn sync_schedule(
    mut remote: Schedule,
    renames: &[(String, String)],
    (merged, roster): (&Plan, &Roster),
    req: &SyncRequest<'_>,
    conflicts: &mut Vec<Conflict>,
    notes: &mut Vec<Notice>,
) -> Schedule {
    // 控えと手元の名前が、今のだれの名前になったか。`from` は、その時点の軽減表
    let renamed = |s: &mut Schedule, from: Option<&Plan>| {
        if req.people.is_empty() {
            let mut names = from.map(|p| p.renames_to(merged)).unwrap_or_default();
            let answered = |s: &Schedule, name: &String| s.sessions.iter().any(|x| x.replies.contains_key(name));
            names.retain(|(old, new)| !roster.names().contains(old) && !answered(s, new));
            s.rename_members(&names);
            return;
        }
        // アプリの日程は、アプリで直した名前になっている
        let names = if from.is_some_and(|p| std::ptr::eq(p, req.local)) { req.shown } else { req.people };
        s.rename_members(&people_renames(names, &roster.people()));
    };
    remote.rename_members(renames);
    // 控えがなくても手元に練習日があるのは、前の同期が、書いたあとの結果を受け取れずに終わったとき。どちらの分も残す
    let empty = Schedule::default();
    match req.schedule_base.or((!req.schedule.sessions.is_empty()).then_some(&empty)) {
        Some(base) => {
            let (mut base, mut local) = (base.clone(), req.schedule.clone());
            renamed(&mut base, req.base);
            renamed(&mut local, req.base.is_some().then_some(req.local));
            let (s, c, n) = merge_schedule(&base, &local, &remote, req.choices);
            conflicts.extend(c);
            notes.extend(n.texts("アプリ", "シート").map(|t| Notice::tab(IN_SCHEDULE, t)));
            s
        }
        None => remote,
    }
}

fn rename(sheet: i64, title: &str) -> Value {
    json!({ "updateSheetProperties": { "properties": { "sheetId": sheet, "title": title }, "fields": "title" } })
}

/// 使わなくなったタブを、名前を変えて隠す
fn set_aside(sheet: i64, title: &str) -> Value {
    json!({ "updateSheetProperties": { "properties": { "sheetId": sheet, "title": title, "hidden": true }, "fields": "title,hidden" } })
}

/// 表示用のタブの印を消す（表示用のタブとして読まれなくなる）
fn delete_mark(id: i64) -> Value {
    json!({ "deleteDeveloperMetadata": { "dataFilter": { "developerMetadataLookup": { "metadataId": id } } } })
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
        Fetched { info, canon, views: HashMap::new(), raw: HashMap::new(), paints: HashMap::new() }
    }

    fn req<'a>(local: &'a Plan, base: Option<&'a Plan>, plan: PlanChoice, choices: &'a HashMap<String, Choice>) -> SyncRequest<'a> {
        SyncRequest {
            local,
            base,
            plan,
            choices,
            client: "me",
            now: 1000.0,
            today: "2026-12-24",
            schedule: Box::leak(Box::default()),
            schedule_base: None,
            people: &[],
            shown: &[],
            known: &[],
            leavers: &[],
        }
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
            "_people",
            "_members",
            "_events",
            "_placements",
            "_comments",
            "_schedule",
            "_attendance",
            "1層",
            "メンバー",
            "日程",
        ] {
            assert!(titles.contains(&t), "{t} がない: {titles:?}");
        }
        let marks = w.requests.iter().filter(|r| r["createDeveloperMetadata"].is_object()).count();
        assert_eq!(marks, 3, "軽減表と、部屋の「日程」「メンバー」");
        assert!(w.requests.iter().all(|r| r["deleteSheet"].is_null()), "人のタブ（シート1）は消さない");
        assert_eq!(w.report.plan_id, "pa");
    }

    /// T強の軽減の式は、アプリの判定（`event_coverage`）と同じタンクを見る
    #[test]
    fn buster_formula_looks_at_the_tanks_who_take_it() {
        let mut p = local();
        p.members.push(Member::with_job("m2", "ST", "WAR"));
        p.events[0].tankbuster = true;
        let row = |p: &Plan| -> (String, String) {
            let c = HashMap::new();
            let f = fetched(json!({ "sheets": [] }), Canon::default());
            let Planned::Write(w) = plan_sync(&f, &SkillLibrary::bundled(), &req(p, None, PlanChoice::Unknown("pa".into()), &c)).unwrap()
            else {
                panic!()
            };
            let all = json!(w.requests).to_string();
            let at = all.find("=IF($").expect("軽減の式");
            let end = at + all[at..].find("\",\"userEntered").or(all[at..].find("\"}")).unwrap();
            let note = all.find("受ける人: ").map(|i| all[i..].chars().take_while(|c| *c != '"').collect()).unwrap_or_default();
            (all[at..end].to_string(), note)
        };
        let (f, note) = row(&p);
        assert!(f.contains(",MAX(") && f.contains("m1") && f.contains("m2"), "分からなければ、よいほう: {f}");
        assert_eq!(note, "");
        p.events[0].takers = vec!["m2".into()];
        let (f, note) = row(&p);
        assert!(f.contains(",MIN(") && !f.contains("m1") && f.contains("m2"), "{f}");
        assert!(note.starts_with("受ける人: ST"), "{note}");
        p.events[0].takers.clear();
        p.events[0].hits = Some(2);
        let (f, note) = row(&p);
        assert!(f.contains(",MIN(") && f.contains("m1") && f.contains("m2"), "2人が受けたログ: {f}");
        assert!(note.starts_with("受ける人: MT・ST"), "{note}");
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
        let key = match plan_sync(&f, &book, &req(&mine, Some(&p), PlanChoice::Existing("pa".into()), &c)).unwrap() {
            Planned::Outcome(SyncOutcome::Conflicts(v)) => {
                assert!(v.len() == 1 && v[0].key.starts_with(&format!("events:{}:name:", p.events[0].id)));
                v[0].key.clone()
            }
            _ => panic!("ぶつかりのはず"),
        };
        // 選べば書く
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
            { "properties": { "sheetId": 1, "title": "1層" } },
            { "properties": { "sheetId": 2, "title": "メモ" } },
        ] });
        let Planned::Write(w) =
            plan_sync(&fetched(info, Canon::default()), &SkillLibrary::bundled(), &req(&p, None, PlanChoice::Unknown("pa".into()), &c))
                .unwrap()
        else {
            panic!()
        };
        let renamed: Vec<&str> = w.requests.iter().filter_map(|r| r["updateSheetProperties"]["properties"]["title"].as_str()).collect();
        assert_eq!(renamed, ["1層（前のもの）"], "人が作った同じ名前のタブは、消さずに名前を変えて残す");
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
        assert!(w.requests.iter().any(|r| {
            r["createDeveloperMetadata"]["developerMetadata"]["metadataValue"]
                .as_str()
                .is_some_and(|v| v.starts_with(&format!("_room|schedule|{VIEW_VERSION}|")))
        }));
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

    /// 新しいタブ（軽減表の見出しと、`rows` 行。`kept` は読み取れなかった行）
    fn blank_tab(id: i64, rows: usize, kept: &[usize]) -> Tab {
        let shape = Shape {
            head: HEADER_ROWS,
            frozen: (1, 0),
            key_row: KEY_ROW,
            cols: Vec::new(),
            rows: vec![String::new(); rows],
            ours: &|_| true,
            adopted: Vec::new(),
            unsorted: None,
            kept: kept.to_vec(),
            spare: SPARE_ROWS,
            marks: Vec::new(),
            renamed: Vec::new(),
            typed: Vec::new(),
            label: &|_| String::new(),
        };
        shape.fresh(id)
    }

    /// 読み取れなかった書き込みは、作り直した表にメモつきで書き戻す
    #[test]
    fn unreadable_cells_are_written_back() {
        let p = local();
        let book = SkillBook::bundled();
        let table = build_table(&p, &book);
        let key = table.columns[0].key.clone();
        let kept = vec![
            Kept::Cell {
                tab: IN_MITIGATION,
                row: None,
                row_id: p.events[0].id.clone(),
                key: key.clone(),
                value: "-2".into(),
                reason: "理由".into(),
            },
            Kept::Row {
                row: 0,
                time_text: "あとで".into(),
                name: String::new(),
                phase: String::new(),
                cells: vec![(key.clone(), "TRUE".into())],
                reason: "時間".into(),
            },
        ];
        let mut reqs = Vec::new();
        main_tab_requests(
            &p,
            &[],
            &mut blank_tab(1, table.rows.len(), &[0]),
            &table,
            &SheetEdits { kept, ..Default::default() },
            &mut reqs,
        );
        let rows = reqs[0]["updateCells"]["rows"].as_array().unwrap();
        let ev_row = &rows[HEADER_ROWS + 1]["values"][table.skill_col(0)]; // 先頭は戦闘前の行
        assert_eq!(ev_row["userEnteredValue"]["stringValue"], "-2");
        assert!(ev_row["note"].as_str().unwrap().contains("理由"));
        let last = &rows[rows.len() - 1]["values"];
        assert_eq!(last[COL_TIME]["userEnteredValue"]["stringValue"], "あとで");
        assert_eq!(last[table.skill_col(0)]["userEnteredValue"]["boolValue"], true);
        assert!(last[COL_PHASE]["note"].as_str().unwrap().contains("時間"));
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
        // 前の版の、軽減表ごとの「メンバー」
        let info = json!({ "sheets": [mark(7, "軽減表", "mitigation"), mark(8, "1層 メンバー", "members")] });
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
        main_tab_requests(&p, &[], &mut blank_tab(7, table.rows.len(), &[]), &table, &SheetEdits::default(), &mut reqs);
        let mut grid = values(&reqs);
        let cover = table.columns.iter().position(|c| c.member_id == "m1" && c.targeted()).unwrap();
        grid[HEADER_ROWS + 1][table.skill_col(cover)] = json!("ST");
        f.views.insert(7, grid);
        let mut grid = crate::member_view::tests::to_grid(&p);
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
        assert!(w.requests.iter().any(|r| r["addSheet"]["properties"]["title"] == "1層"), "新しく作り直す");
        assert_eq!(w.report.notes.len(), 1);
        let renamed = w.requests.iter().filter(|r| r["updateSheetProperties"]["properties"]["sheetId"] == 7).count();
        assert_eq!(renamed, 1, "「前のもの」に付け直さない");
    }
}
