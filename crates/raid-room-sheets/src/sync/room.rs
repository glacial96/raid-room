//! 部屋（スプレッドシート）をまとめて同期する: 部屋の軽減表すべて・日程・部屋の名前（docs/specs/sheet-sync.md の 5.11）。
//!
//! 軽減表は1つずつ [`super::sync`] で同期し、どちらも変えていないものは書かない。途中で止まっても、そこまでの分は済んでいる。

use super::*;
use crate::layout::Notice;

/// 部屋の、手元の軽減表1つ
#[derive(Clone)]
pub struct RoomPlan {
    /// 呼ぶ側での見分け（ファイルの ID など）
    pub key: String,
    pub plan: Plan,
    /// 前回の同期の控え
    pub base: Option<Plan>,
    /// シートの中のプランの ID（まだシートになければ、この ID で足す）
    pub id: String,
}

pub struct RoomRequest<'a> {
    /// 部屋の軽減表（この順に同期する）
    pub plans: Vec<RoomPlan>,
    /// 部屋から消した軽減表（シートの中の ID と、最後に同期した中身）
    pub removed: Vec<(String, Plan)>,
    /// 付け直した部屋の名前
    pub title: Option<String>,
    /// 並べ替えた軽減表の順（シートの中の ID）。並べ替えていなければ None
    pub order: Option<Vec<String>>,
    /// ぶつかりを選んだ軽減表（`RoomPlan::key`）と、選んだ結果
    pub choices: Option<(String, HashMap<String, Choice>)>,
    pub schedule: &'a Schedule,
    pub schedule_base: Option<&'a Schedule>,
    /// 前回の同期の、部屋のメンバー（分からなければ空）
    pub people: &'a [Person],
    /// `people` を、アプリで直した名前にしたもの（[`raid_room_core::with_names`]）
    pub shown: &'a [Person],
    /// アプリで枠を消した人の ID
    pub leavers: &'a [String],
    /// 手元で足すものの ID に付ける文字列（`Plan::id_salt`）
    pub id_salt: &'a str,
    pub client: &'a str,
    /// 今の時刻（秒）。1つ書くたびに見る（同期中の印の期限のため）
    pub now: fn() -> f64,
    pub today: &'a str,
}

/// 同期した軽減表1つ
#[derive(Debug)]
pub struct TakenPlan {
    /// `RoomPlan::key`。シートにあって、手元になかったものは None
    pub key: Option<String>,
    pub report: SyncReport,
}

/// 途中で止まったわけ
#[derive(Debug)]
pub enum RoomStop {
    /// `key` の軽減表か日程で、選んでもらうものがある
    Conflicts {
        key: String,
        conflicts: Vec<Conflict>,
    },
    Busy(String),
    Failed(Error),
}

/// 部屋の同期の結果。`stop` があっても、ほかの項目は済んだこと
#[derive(Debug, Default)]
pub struct RoomReport {
    /// 部屋の名前
    pub title: String,
    /// 名前を付け直す前の、スプレッドシートの名前
    pub replaced_title: Option<String>,
    /// 変わった軽減表（どちらも変えていなかったものは入れない）
    pub plans: Vec<TakenPlan>,
    /// ほかの人が部屋から消していた軽減表（`RoomPlan::key`）
    pub gone: Vec<String>,
    /// 消し終わった軽減表（シートの中の ID）
    pub removed: Vec<String>,
    /// 消したあとにほかの人が直していたので、消さずに戻した軽減表（シートの中の ID と名前。中身は `plans` にある）
    pub kept: Vec<(String, String)>,
    /// 軽減表の順（シートの中の ID）。途中で止まったら None
    pub order: Option<Vec<String>>,
    /// 部屋の日程（同期していれば）
    pub schedule: Option<Schedule>,
    /// 部屋のメンバー（同期していれば。「メンバー」タブの順に）
    pub people: Option<Vec<Person>>,
    /// 「日程」と「メンバー」の書き込みについての知らせ（軽減表がいくつあっても、1回だけ）
    pub room_notices: Vec<Notice>,
    pub stop: Option<RoomStop>,
}

/// 部屋をまとめて同期する。何もできなかったときだけ Err
pub async fn sync_room(sheets: &Sheets, skills: &SkillLibrary, req: &RoomRequest<'_>) -> Result<RoomReport, Error> {
    let f = fetch(sheets).await?;
    check_schema(&f)?;
    let mut out = RoomReport { title: book_title(&f.info).to_string(), ..Default::default() };
    if let Err(stop) = run(sheets, skills, req, f, &mut out).await {
        out.stop = Some(stop);
        // まだ手元に戻せていない軽減表は、次の同期で戻してから知らせる
        let back: Vec<String> = out.plans.iter().map(|p| p.report.plan_id.clone()).collect();
        out.kept.retain(|k| back.contains(&k.0));
    }
    Ok(out)
}

fn book_title(info: &Value) -> &str {
    info["properties"]["title"].as_str().unwrap_or_default()
}

async fn run(sheets: &Sheets, skills: &SkillLibrary, req: &RoomRequest<'_>, mut f: Fetched, out: &mut RoomReport) -> Result<(), RoomStop> {
    if let Some(title) = req.title.as_ref().filter(|t| **t != out.title) {
        let change = json!({ "updateSpreadsheetProperties": { "properties": { "title": title }, "fields": "title" } });
        sheets.batch_update(vec![change]).await.map_err(RoomStop::Failed)?;
        out.replaced_title = Some(std::mem::replace(&mut out.title, title.clone()));
    }
    for (id, base) in &req.removed {
        if !f.canon.plans().iter().any(|p| &p.id == id) {
            out.removed.push(id.clone());
        } else if remove(sheets, skills, req, id, base).await? {
            out.removed.push(id.clone());
            f = fetch(sheets).await.map_err(RoomStop::Failed)?;
        } else {
            // 部屋に残っているので、手元にないものとして下で取り込む
            out.kept.extend(f.canon.plans().into_iter().find(|p| &p.id == id).map(|p| (p.id, p.title)));
        }
    }

    // 手元の軽減表のあとに、シートにだけあるもの
    let there = f.canon.plans();
    let new_here = there.iter().filter(|p| !req.plans.iter().any(|x| x.id == p.id));
    let empty = Plan::default().with_id_salt(req.id_salt);
    // 枠の名前は、アプリで見えていた部屋の人のもの。同期で部屋の人の名前が変わる前に、だれのことかを決めておく
    let mut plans = req.plans.clone();
    for p in &mut plans {
        p.plan.follow_people(req.shown);
    }
    let mut work: Vec<(Option<&str>, &Plan, Option<&Plan>, &str)> = Vec::new();
    for p in &plans {
        if p.base.is_some() && !there.iter().any(|x| x.id == p.id) {
            out.gone.push(p.key.clone());
        } else {
            // 控えがないのにシートにもあるのは、前の同期が、書いたあとの結果を受け取れずに終わったとき。
            // そのあと手元で直したものを捨てないように、空の控えで合わせる
            let base = p.base.as_ref().or(there.iter().any(|x| x.id == p.id).then_some(&empty));
            work.push((Some(&p.key), &p.plan, base, &p.id));
        }
    }
    work.extend(new_here.map(|p| (None, &empty, None, p.id.as_str())));
    // 部屋にはいつも軽減表が1つある（日程も一緒に同期するため）。全部なくなっていたら、空のものを足す
    let mut blank = raid_room_core::blank_plan(8, &skills.latest().game_version).with_id_salt(req.id_salt);
    raid_room_core::seat_people(&mut blank, &read_roster(&f, req.id_salt).0.people());
    let blank_id = format!("b{}{}", f.canon.revision() + 1, req.id_salt);
    if work.is_empty() {
        work.push((None, &blank, None, &blank_id));
    }

    let mut round = Round {
        sheets,
        skills,
        req,
        f,
        stale: false,
        schedule: req.schedule.clone(),
        base: req.schedule_base.cloned(),
        people: req.people.to_vec(),
        shown: req.shown.to_vec(),
        // ほかの軽減表に入れ直した人は、部屋に残す
        leavers: req.leavers.iter().filter(|id| !plans.iter().any(|p| p.plan.members.iter().any(|m| m.person == **id))).cloned().collect(),
    };
    let mut pending: Vec<String> = Vec::new();
    let mut order: Vec<String> = there.iter().map(|p| p.id.clone()).collect();
    for (key, local, base, id) in &work {
        let plan = if there.iter().any(|p| p.id == *id) { PlanChoice::Existing(id.to_string()) } else { PlanChoice::New(id.to_string()) };
        let (report, wrote) = round.sync(*key, local, *base, plan, out).await?;
        pending = report.pending.clone();
        if !order.contains(&report.plan_id) {
            order.push(report.plan_id.clone());
        }
        if wrote || base.is_none() {
            out.plans.push(TakenPlan { key: key.map(str::to_string), report });
        }
    }
    // 「メンバー」の直しは、軽減表1つずつに当てる。先に済ませた軽減表に、あとの軽減表で変えた名前・ジョブが残っていれば、もう1度
    for id in pending {
        let done = out.plans.iter().position(|p| p.report.plan_id == id);
        let Some((key, local, _, _)) = work.iter().find(|w| w.3 == id) else { continue };
        let now = done.map_or_else(|| (*local).clone(), |i| out.plans[i].report.plan.clone());
        let base = work.iter().find(|w| w.3 == id).and_then(|w| w.2).filter(|_| done.is_none()).unwrap_or(&now).clone();
        let (mut report, _) = round.sync(*key, &now, Some(&base), PlanChoice::Existing(id), out).await?;
        match done {
            Some(i) => {
                let first = &mut out.plans[i].report;
                let mut edits = std::mem::take(&mut first.sheet_edits);
                edits.merge(std::mem::take(&mut report.sheet_edits));
                report.sheet_edits = edits;
                report.notes.splice(0..0, std::mem::take(&mut first.notes));
                *first = report;
            }
            None => out.plans.push(TakenPlan { key: key.map(str::to_string), report }),
        }
    }
    out.order = Some(match &req.order {
        Some(ids) => sort_plans(sheets, req, ids).await?,
        None => order,
    });
    Ok(())
}

/// 部屋の軽減表を1つずつ同期しているあいだの、読んだシートと、部屋の日程
struct Round<'a> {
    sheets: &'a Sheets,
    skills: &'a SkillLibrary,
    req: &'a RoomRequest<'a>,
    f: Fetched,
    /// 書いたので、`f` が古い
    stale: bool,
    schedule: Schedule,
    base: Option<Schedule>,
    people: Vec<Person>,
    /// `schedule` に書かれている名前の、部屋の人
    shown: Vec<Person>,
    leavers: Vec<String>,
}

impl Round<'_> {
    /// 軽減表を1つ同期する。結果と、シートに書いたか
    async fn sync(
        &mut self,
        key: Option<&str>,
        local: &Plan,
        base: Option<&Plan>,
        plan: PlanChoice,
        out: &mut RoomReport,
    ) -> Result<(SyncReport, bool), RoomStop> {
        if std::mem::take(&mut self.stale) {
            self.f = fetch(self.sheets).await.map_err(RoomStop::Failed)?;
        }
        let no_choices = HashMap::new();
        let one = SyncRequest {
            local,
            base,
            plan,
            choices: self.req.choices.as_ref().filter(|(k, _)| Some(k.as_str()) == key).map_or(&no_choices, |(_, c)| c),
            client: self.req.client,
            now: (self.req.now)(),
            today: self.req.today,
            schedule: &self.schedule,
            schedule_base: self.base.as_ref(),
            people: &self.people,
            shown: &self.shown,
            known: self.req.people,
            leavers: &self.leavers,
        };
        let take = |e: &mut SheetEdits| [IN_SCHEDULE, IN_MEMBERS].map(|t| e.take_notices(t)).concat();
        // 書くものがなければ、シートには触らない（待つ時間と、API の回数の上限のため）
        let quiet = match plan_sync(&self.f, self.skills, &one).map_err(RoomStop::Failed)? {
            Planned::Write(mut w) => {
                // 部屋のタブの読めない書き込みは、直されるまで毎回残る。この同期でもう知らせたなら、それだけのためには書かない
                let told = take(&mut w.report.sheet_edits).iter().all(|n| out.room_notices.contains(n));
                (told && nothing_to_write(&self.f, &w, &one)).then_some(w.report)
            }
            _ => None,
        };
        let wrote = quiet.is_none();
        let mut report = match quiet {
            Some(r) => r,
            None => match sync(self.sheets, self.skills, &one).await.map_err(RoomStop::Failed)? {
                SyncOutcome::Done(r) => r,
                SyncOutcome::Conflicts(conflicts) => {
                    return Err(RoomStop::Conflicts { key: key.unwrap_or_default().to_string(), conflicts });
                }
                SyncOutcome::Busy(who) => return Err(RoomStop::Busy(who)),
                // 読んだあとに、ほかの人がこの軽減表を消した。次の同期で、消えたものとして扱う
                SyncOutcome::ChoosePlan(_) => return Err(RoomStop::Busy("ほかの人".into())),
            },
        };
        self.stale = wrote;
        for n in take(&mut report.sheet_edits) {
            if !out.room_notices.contains(&n) {
                out.room_notices.push(n);
            }
        }
        self.schedule = report.schedule.clone();
        self.base = Some(self.schedule.clone());
        out.schedule = Some(self.schedule.clone());
        self.people = report.people.clone();
        self.shown = report.people.clone();
        out.people = Some(self.people.clone());
        Ok((*report, wrote))
    }
}

/// 部屋の軽減表を `ids` の順に並べ替える（正本と、軽減表のタブ）。並べ替えた後の順を返す
async fn sort_plans(sheets: &Sheets, req: &RoomRequest<'_>, ids: &[String]) -> Result<Vec<String>, RoomStop> {
    let plan = |f: &Fetched| {
        let mut canon = f.canon.clone();
        canon.sort_plans(ids);
        let order: Vec<String> = canon.plans().into_iter().map(|p| p.id).collect();
        let mut requests = Vec::new();
        if order != f.canon.plans().into_iter().map(|p| p.id).collect::<Vec<_>>() {
            requests = canon_requests(f, canon);
            let rank = |s: &Value| view_mark(s).and_then(|m| order.iter().position(|id| *id == m.0));
            requests.extend(sort_plan_tabs(&sheets_of(&f.info).map(|s| (sheet_id_of(s), rank(s))).collect::<Vec<_>>()));
        }
        Ok(Planned::Write(Write { requests, report: order, tabs: Vec::new() }))
    };
    match write_locked(sheets, (req.client, (req.now)()), None, plan).await.map_err(RoomStop::Failed)? {
        Step::Written(order, _) => Ok(order),
        Step::Outcome(SyncOutcome::Busy(who)) => Err(RoomStop::Busy(who)),
        Step::Outcome(_) => Ok(ids.to_vec()),
    }
}

/// 正本だけを `canon` に書き換える要求（変わったタブだけ）
fn canon_requests(f: &Fetched, mut canon: Canon) -> Vec<Value> {
    canon.set_meta("revision", &(f.canon.revision() + 1).to_string());
    canon.clear_locks();
    let (mut requests, mut next_id) = (Vec::new(), sheets_of(&f.info).map(sheet_id_of).max().unwrap_or(0).max(1000));
    for (name, _) in canon::TABS {
        let there = sheets_of(&f.info).find(|s| sheet_title(s) == name);
        if there.is_some() && !canon.tab(name).same_as(&f.canon.tab(name)) {
            canon_tab_requests(there, name, &canon.tab(name), &mut next_id, &mut requests);
        }
    }
    requests
}

/// 同期しても、シートも手元も変わらないか（初めて取り込むだけのときも、書くものはない）
fn nothing_to_write(f: &Fetched, w: &Write<Box<SyncReport>>, req: &SyncRequest<'_>) -> bool {
    let PlanChoice::Existing(id) = &req.plan else { return false };
    let r = &w.report;
    let e = &r.sheet_edits;
    let current = |plan: &str, kind| find_view(&f.info, plan, kind).and_then(view_mark).is_some_and(|m| m.2 == VIEW_VERSION);
    let room = [ViewKind::Schedule, ViewKind::Members].iter().all(|k| current(ROOM, *k));
    let views = current(id, ViewKind::Mitigation) && room && retired(&f.info, id).next().is_none();
    let quiet = w.tabs.is_empty() && r.notes.is_empty() && e.warnings.is_empty() && e.added + e.changed + e.removed == 0;
    let plan = req.base.is_none_or(|b| [req.local, &r.plan].iter().all(|p| p.to_json() == b.to_json()));
    // 日程は、手元に何もないか、控え・手元・シートのどれも同じ
    let there = f.canon.read_schedule(&mut Vec::new());
    let days = r.schedule == there
        && match req.schedule_base {
            Some(b) => *b == there && *req.schedule == there,
            None => req.schedule.sessions.is_empty(),
        };
    // どの軽減表にも入っていない人の名前を直したときも、書くものがある
    let people = r.people == f.canon.read_people();
    views && quiet && plan && days && people
}

/// 軽減表を部屋から消す。`base` のあとにシートで直されていたら、消さずに false。
/// 表示用のタブは、人が書いたものが残っているかもしれないので消さず、名前を変えて隠す
async fn remove(sheets: &Sheets, skills: &SkillLibrary, req: &RoomRequest<'_>, id: &str, base: &Plan) -> Result<bool, RoomStop> {
    let plan = |f: &Fetched| -> Result<Planned<bool>, Error> {
        // 「日程」は軽減表を消しても残るので、そこの編集は見ない（次の同期で取り込む）
        let now = read_remote(f, skills, id, req.people, req.id_salt, req.today)?;
        let edits = now.edits.added + now.edits.changed + now.edits.removed;
        let same = now.plan.as_ref().is_none_or(|p| p.to_json() == base.to_json());
        if !same || edits > 0 || !now.edits.kept.is_empty() || !now.broken.is_empty() {
            return Ok(Planned::Write(Write { requests: Vec::new(), report: false, tabs: Vec::new() }));
        }
        let mut canon = f.canon.clone();
        canon.remove_plan(id);
        let mut requests = canon_requests(f, canon);
        let mut taken: Vec<String> = sheets_of(&f.info).map(|s| sheet_title(s).to_string()).collect();
        for s in sheets_of(&f.info).filter(|s| view_mark(s).is_some_and(|m| m.0 == id)) {
            let aside = unique_title(&format!("{}（消した軽減表）", sheet_title(s)), &taken);
            requests.push(set_aside(sheet_id_of(s), &aside));
            requests.extend(view_mark(s).map(|m| delete_mark(m.3)));
            taken.push(aside);
        }
        Ok(Planned::Write(Write { requests, report: true, tabs: Vec::new() }))
    };
    match write_locked(sheets, (req.client, (req.now)()), None, plan).await.map_err(RoomStop::Failed)? {
        Step::Written(done, _) => Ok(done),
        Step::Outcome(SyncOutcome::Busy(who)) => Err(RoomStop::Busy(who)),
        Step::Outcome(_) => Ok(false),
    }
}
