//! 部屋（Google スプレッドシート）の同期と、そのパネル。部屋に入る・作るのは [`super::room`]

use super::sync_news::{MEMBERS, News, ROOM, Told};
use super::*;

/// スプレッドシートの処理中の操作
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SheetBusy {
    /// ブラウザでのログイン待ち
    Login,
    Sync,
    /// 新しい部屋（スプレッドシート）を作っている
    Create,
    /// リンクをもらった部屋に入ろうとしている
    Join,
}

/// 書き出し・読み込みで確認が必要な状態
#[derive(Clone)]
pub(super) enum SheetConfirm {
    /// `key` の軽減表（か日程）で、アプリとシートで同じところを違う内容に直している。1つずつ選んでもらう
    Conflicts { key: String, title: String, conflicts: Vec<raid_room_sheets::Conflict> },
    /// ほかの人が作ったシートを、アプリで使えるようにブラウザで選んでもらう（シートの ID）
    Allow(String),
}

/// 同期のパネルの状態。同期の記録は、軽減表は `PlannerView::meta`、日程は `PlannerView::room` にある
pub(super) struct SheetPanel {
    pub(super) google: Option<Result<platform::google::GoogleAuth, String>>,
    pub(super) busy: Option<SheetBusy>,
    /// ブラウザから戻るのを待つあいだ、やめるための印
    pub(super) cancel: Option<platform::LoginCancel>,
    /// 起動してから、ブラウザで選んでもらったシートの ID。それでも開けなければ、共有のしかたの問題
    pub(super) allowed: Option<String>,
    pub(super) msg: Option<String>,
    pub(super) warnings: Vec<String>,
    /// 同期で変わったもの
    pub(super) news: News,
    /// 同期の結果に、まだ見ていない知らせがある（シートのパネルを開くと消える）
    pub(super) unread: bool,
    pub(super) confirm: Option<SheetConfirm>,
    /// ぶつかりの選んだ結果（次の同期に渡す）
    pub(super) choices: HashMap<String, raid_room_sheets::Choice>,
}

impl SheetPanel {
    pub(super) fn new() -> Self {
        Self {
            google: None,
            busy: None,
            cancel: None,
            allowed: None,
            msg: None,
            warnings: Vec::new(),
            news: News::default(),
            unread: false,
            confirm: None,
            choices: HashMap::new(),
        }
    }

    /// 同期を始める。今の知らせは「前の同期の知らせ」にして、読み返せるようにする
    pub(super) fn start_sync(&mut self) {
        self.msg = None;
        // 選んでもらうために止まっていた同期の続きなら、済んだ分の知らせに足す
        if !matches!(self.confirm, Some(SheetConfirm::Conflicts { .. })) {
            self.news.shelve(std::mem::take(&mut self.warnings));
        }
        self.unread = false;
    }

    /// 確認をやめ、途中まで選んだものも忘れる
    pub(super) fn clear_confirm(&mut self) {
        self.confirm = None;
        self.choices.clear();
    }

    /// 別の部屋に移った: 前の部屋の同期についてのものを何も残さない
    pub(super) fn forget(&mut self) {
        self.msg = None;
        self.warnings.clear();
        self.news = News::default();
        self.unread = false;
        self.clear_confirm();
    }
}

/// 同期に出したもの。終わったときに、そのあいだに直したものを見分ける
#[derive(Default)]
pub(super) struct Sent {
    /// スプレッドシートの ID
    pub(super) sheet: String,
    pub(super) schedule: raid_room_core::Schedule,
    /// アプリで直した名前と、枠を消した人（`Room::names`・`Room::left`）
    pub(super) names: std::collections::BTreeMap<String, String>,
    pub(super) left: Vec<String>,
    /// 軽減表の順（`Room::order`）
    pub(super) order: Vec<String>,
    pub(super) plans: Vec<SentPlan>,
}

pub(super) struct SentPlan {
    /// ファイルの ID
    pub(super) id: String,
    pub(super) plan: Plan,
    /// 前回の同期の控えがあったか
    pub(super) had_base: bool,
}

/// 同期の結果を取り込むあいだに集めた、知らせること
#[derive(Default)]
struct Taken {
    /// 変わったもの（場所の名前と一緒に）
    changes: Vec<Told>,
    warnings: Vec<String>,
    /// 同期に出したときの、部屋の人（アプリで直した名前で）
    seen: Vec<raid_room_core::Person>,
    /// 同期のあとの部屋の人
    people: Vec<raid_room_core::Person>,
    late: people::Late,
    /// シートで名前が変わった人（前, 今）。まだ部屋の人が分からない、前の版からの部屋で使う
    renames: Vec<(String, String)>,
}

impl Taken {
    fn tell(&mut self, place: &str, changes: Vec<raid_room_sheets::Change>) {
        self.changes.extend(changes.into_iter().map(|change| Told { place: place.into(), change }));
    }

    /// 途中で直したものを合わせたときに同じ知らせがもう一度出るので、重ねない
    fn warn(&mut self, about: &str, notes: impl IntoIterator<Item = String>) {
        for n in notes {
            let n = if about.is_empty() { n } else { format!("「{about}」: {n}") };
            if !self.warnings.contains(&n) {
                self.warnings.push(n);
            }
        }
    }
}

impl PlannerView {
    // ─── Google スプレッドシート ───

    pub(super) fn google_auth(&mut self) -> Result<&platform::google::GoogleAuth, String> {
        if self.sheets.google.as_ref().is_none_or(|g| g.is_err()) {
            self.sheets.google = Some(platform::google::pick(&self.storage));
        }
        self.sheets.google.as_ref().expect("set").as_ref().map_err(|e| e.clone())
    }

    /// 今いる部屋のスプレッドシートの ID（部屋に入っていなければ None）
    pub(super) fn room_sheet(&self) -> Option<&str> {
        Some(self.room_id.as_str()).filter(|id| *id != raid_room_store::LOCAL_ROOM)
    }

    /// 開いている軽減表に、まだ同期していない変更がある
    pub(super) fn sheet_dirty(&self) -> bool {
        self.meta.unsynced(&self.plan.to_json())
    }

    /// 部屋に、まだ同期していない変更がある
    pub(super) fn room_dirty(&self) -> bool {
        let others = || self.plan_list.iter().any(|p| p.unsynced && p.room == self.room_id && p.id != self.plan_id);
        self.room_sheet().is_some() && (self.sheet_dirty() || self.room.unsynced() || others())
    }

    /// 通信に使う認証（ログインしていなければ、その旨をメッセージに出して None）
    pub(super) fn sheets_auth(&mut self) -> Option<std::sync::Arc<dyn raid_room_sheets::TokenSource>> {
        match self.google_auth().and_then(|g| g.token_source()) {
            Ok(src) => Some(src),
            Err(e) => {
                self.sheets.msg = Some(e);
                None
            }
        }
    }

    /// 今いる部屋を同期する
    pub(super) fn room_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.room_sheet().map(str::to_string) {
            self.sync_sheet(id, SheetBusy::Sync, cx);
        }
    }

    /// 部屋 `id` の軽減表すべてと日程を同期する（docs/specs/sheet-sync.md の 5.11）。まだ入っていない部屋なら、終わったら入る
    pub(super) fn sync_sheet(&mut self, id: String, busy: SheetBusy, cx: &mut Context<Self>) {
        // 書きかけの名前やメモも、この同期で書く
        self.commit_inputs(cx);
        // ほかのウィンドウで直される前の古い中身を、シートに書かない
        if self.check_disk() {
            self.status = "上の「両方を合わせて保存」を押してから、同期してください".into();
            cx.notify();
            return;
        }
        let Some(auth) = self.sheets_auth() else {
            cx.notify();
            return;
        };
        let here = id == self.room_id;
        if here {
            // ほかのウィンドウで直された日程も、一緒に同期する
            self.save_room();
        }
        let room = if here { self.room.clone() } else { self.storage.load_room(&id) };
        let plans = self.plans_to_sync(&id, &room.order);
        let sent = Sent {
            sheet: id.clone(),
            schedule: room.schedule.clone(),
            order: room.order.clone(),
            names: room.names.clone(),
            left: room.left.clone(),
            plans: plans.iter().map(|p| SentPlan { id: p.key.clone(), plan: p.plan.clone(), had_base: p.base.is_some() }).collect(),
        };
        // 選んでもらった結果は、そのぶつかりにだけ使う
        let choices = match &self.sheets.confirm {
            Some(SheetConfirm::Conflicts { key, .. }) => Some((key.clone(), self.sheets.choices.clone())),
            _ => None,
        };
        // 並べ替えていれば、左の列に出ている順で
        let order = room.order_changed.then(|| {
            let shown = raid_room_store::plans_in(&self.plan_list, &id, &room.order);
            shown.iter().filter_map(|p| plans.iter().find(|x| x.key == p.id)).map(|p| p.id.clone()).collect()
        });
        let removed = room.removed.iter().filter_map(|r| Some((r.id.clone(), Plan::from_json(&r.plan_json).ok()?))).collect();
        let sheets = raid_room_sheets::Sheets::new(id.clone(), auth, platform::http());
        let (book, client) = (self.skills.clone(), self.id_salt.clone());
        self.sheets.busy = Some(busy);
        self.sheets.start_sync();
        cx.notify();
        let shown = raid_room_core::with_names(&room.people, &room.names);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let req = raid_room_sheets::RoomRequest {
                        plans,
                        removed,
                        title: room.new_title.clone(),
                        order,
                        choices,
                        schedule: &room.schedule,
                        schedule_base: room.synced_schedule.as_ref(),
                        people: &room.people,
                        shown: &shown,
                        leavers: &room.left,
                        id_salt: &client,
                        client: &client,
                        now: platform::now_secs,
                        today: &platform::today(),
                    };
                    raid_room_sheets::sync_room(&sheets, &book, &req).await
                })
                .await;
            this.update(cx, |this, cx| {
                this.sheets.busy = None;
                let done = match result {
                    Ok(report) => this.room_synced(report, sent, cx),
                    Err(e) => {
                        this.sheet_failed(&id, &e);
                        false
                    }
                };
                this.tell_sheet_result(done);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 部屋 `room` の手元の軽減表。開いているものを先に（見ているものから済むように）。
    /// ただし、追加したばかりのものは、左の列（`order`）の順のまま。シートには送った順に並ぶため
    pub(super) fn plans_to_sync(&mut self, room: &str, order: &[String]) -> Vec<raid_room_sheets::RoomPlan> {
        self.refresh_plan_list();
        let mut ids: Vec<String> = raid_room_store::plans_in(&self.plan_list, room, order).iter().map(|p| p.id.clone()).collect();
        ids.sort_by_key(|id| *id != self.plan_id || self.meta.synced.is_none());
        let mut plans = Vec::new();
        for id in ids {
            let open = id == self.plan_id;
            let file = if open { Some(self.plan.clone()) } else { self.storage.load_plan_file(&id) };
            let Some(plan) = file else { continue };
            let mut meta = if open { self.meta.clone() } else { self.storage.load_meta(&id) };
            let base = meta.synced.as_ref().filter(|s| s.spreadsheet_id == room).and_then(|s| Plan::from_json(&s.plan_json).ok());
            if meta.sheet_plan.is_none() {
                // 先に覚えておく。同期の途中で終わっても、次の同期で二重に足さないように
                meta.sheet_plan = Some(platform::random_token(8));
                self.storage.save_meta(&id, &meta);
                if open {
                    self.meta = meta.clone();
                }
            }
            let sheet_plan = meta.sheet_plan.unwrap_or_default();
            plans.push(raid_room_sheets::RoomPlan { key: id, plan: plan.with_id_salt(self.id_salt.clone()), base, id: sheet_plan });
        }
        plans
    }

    /// 同期の結果に気づけるようにする。シートのパネルを閉じていたら、下の帯とツールバーの印で知らせる（うまくいっただけなら何も出さない）
    pub(super) fn tell_sheet_result(&mut self, done: bool) {
        // 初めの画面では、その場に出る
        if self.mode == Mode::Start
            || self.selection == Selection::Sheets
            || (done && self.sheets.warnings.is_empty() && self.sheets.news.changes.is_empty())
        {
            return;
        }
        // 選んでもらうまで進まないので、ほかを見ていなければ開く
        if self.sheets.confirm.is_some() && self.selection == Selection::None {
            self.selection = Selection::Sheets;
            return;
        }
        let Some(notice) = self.sheet_notice() else { return };
        self.sheets.unread = true;
        // 「保存に失敗」などが出ていたら、そちらを残す（同期の知らせはパネルで見られる）
        if !done || self.status.is_empty() {
            self.status = notice;
        }
    }

    /// 下の帯に出す、同期の知らせ。中身はパネルで読むので、長さの変わらない文にする
    fn sheet_notice(&self) -> Option<SharedString> {
        match self.sheets.warnings.len() {
            _ if self.sheets.confirm.is_some() => Some("同期の前に、選ぶものがあります".into()),
            0 if !self.sheets.news.changes.is_empty() => Some(format!("同期で {}件変わりました", self.sheets.news.changes.len()).into()),
            0 => self.sheets.msg.clone().map(Into::into),
            n => Some(format!("同期の知らせが {n}件あります").into()),
        }
    }

    /// パネルを開いたら、赤い点と下の帯の知らせを消す（描画の最初に呼ぶ）
    pub(super) fn mark_sheet_read(&mut self) {
        if self.selection == Selection::Sheets
            && std::mem::take(&mut self.sheets.unread)
            && self.sheet_notice().as_ref() == Some(&self.status)
        {
            self.status = SharedString::default();
        }
    }

    /// 同期が終わった（途中で止まったときも、済んだところまで）: 結果を取り込み、保存する。全部済んだら true
    pub(super) fn room_synced(&mut self, r: raid_room_sheets::RoomReport, sent: Sent, cx: &mut Context<Self>) -> bool {
        self.sheets.clear_confirm();
        // 打ちかけの名前や時刻などを、取り込みで入れ直して消さないように
        self.commit_inputs(cx);
        let here = sent.sheet == self.room_id;
        let then = if here { self.room.people.clone() } else { self.storage.load_room(&sent.sheet).people };
        let seen = raid_room_core::with_names(&then, &sent.names);
        let mut taken = Taken { people: r.people.clone().unwrap_or_default(), seen, ..Default::default() };
        let several = sent.plans.len().max(r.plans.len()) > 1;
        let (mut ok, joined) = (true, sent.plans.is_empty());
        let got_plans = !r.plans.is_empty();
        for t in r.plans {
            let before = t.key.as_ref().and_then(|k| sent.plans.iter().find(|p| &p.id == k));
            ok &= match before {
                Some(p) if p.id == self.plan_id => self.take_open_plan(t.report, p, &mut taken, several, cx),
                before => self.take_plan_file(&sent.sheet, t.report, before, &mut taken, several),
            };
        }
        taken.warn("", raid_room_sheets::notice_texts(&r.room_notices));
        for id in &r.gone {
            self.keep_gone_plan(id, &mut taken);
        }
        for (_, title) in &r.kept {
            taken.warn("", [format!("「{title}」は、ほかの人が直していたので、部屋から外さずに残しました")]);
        }

        let old_people = if here { self.shown_people() } else { Vec::new() };
        let mut room = if here { std::mem::take(&mut self.room) } else { self.storage.load_room(&sent.sheet) };
        room.removed.retain(|x| !r.removed.contains(&x.id) && !r.kept.iter().any(|k| k.0 == x.id));
        let my_title = room.new_title.take_if(|t| *t == r.title).is_some();
        if let Some(theirs) = r.replaced_title.filter(|t| *t != room.title && *t != r.title) {
            taken.warn("", [format!("部屋の名前は、ほかの人が「{theirs}」に変えていました。「{}」にそろえました", r.title)]);
        }
        if !my_title && room.new_title.is_none() && !room.title.is_empty() && room.title != r.title {
            taken.tell(ROOM, vec![sync_news::renamed(&room.title, &r.title)]);
        }
        room.title = r.title;
        taken.renames.sort();
        taken.renames.dedup();
        // 枠の人が交代したのは、名前が変わったのとは違う。前回のメンバーが分かれば、同じ人の名前だけを比べる
        let knew = !room.people.is_empty();
        let late = std::mem::take(&mut taken.late);
        let mut renames = r.people.map(|now| people::take_people(&mut room, &sent.names, late, now)).unwrap_or_default();
        if !knew {
            for list in [&mut renames.sent, &mut renames.here, &mut renames.all] {
                list.extend(taken.renames.iter().cloned());
            }
        }
        if r.stop.is_none() {
            room.left.retain(|id| !sent.left.contains(id));
        }
        let shown = raid_room_core::with_names(&room.people, &room.names);
        if knew && here {
            taken.tell(MEMBERS, sync_news::people_by_others(&old_people, &shown, &sent));
        }
        // 待つあいだに並べ替えていたら、その順のまま（次の同期で書く）
        if let Some(order) = r.order.filter(|_| room.order == sent.order) {
            let list = self.storage.list_plans();
            let file = |id: &String| list.iter().find(|p| p.room == sent.sheet && p.sheet_plan.as_ref() == Some(id)).map(|p| p.id.clone());
            let order: Vec<String> = order.iter().filter_map(file).collect();
            if !room.order_changed && sync_news::reordered(&room.order, &order) {
                taken.tell(ROOM, vec![sync_news::new_order()]);
            }
            (room.order, room.order_changed) = (order, false);
        }
        if let Some(there) = r.schedule {
            // シートで名前が変わった人は、同期を待つあいだに答えた出欠と「自分」も、新しい名前にする
            let mut base = sent.schedule;
            base.rename_members(&renames.sent);
            room.schedule.rename_members(&renames.here);
            self.days.history.rename_members(&sent.sheet, &renames.all);
            let mut was = room.schedule.clone();
            let (schedule, notes) = raid_room_sheets::rebase_schedule(&base, &room.schedule, &there);
            taken.warn("", notes);
            (room.schedule, room.synced_schedule) = (schedule, Some(there));
            room.schedule.rename_members(&renames.waiting);
            was.rename_members(&renames.waiting);
            self.days.history.synced(&sent.sheet, &was, &room.schedule);
            taken.tell("日程", raid_room_sheets::schedule_changes(&was, &room.schedule));
        }
        if here {
            self.room = room;
            // 右のパネルの欄に前の内容を残さない（書き足したときに、ほかの人の直しを古い文で上書きしないように）
            self.days.inputs_stale();
            self.save_room();
            let me = self.my_name().and_then(|me| renames.all.iter().find(|r| r.0 == me)).cloned();
            if let Some((old, new)) = me {
                self.rename_me(&old, &new);
            }
        } else {
            // 書けなければ、次の同期でもう1度取り込む
            if let Err(e) = self.storage.save_room(&sent.sheet, &room) {
                taken.warn("", [format!("日程とメンバーを保存できませんでした: {e}")]);
            }
        }
        self.follow_in_files(&sent.sheet, &shown);
        if self.follow_room() {
            self.persist(cx);
        }
        let moved = self.rehome_drafts(cx);
        if moved > 0 {
            taken.warn("", [format!("付ける先が消えた書きかけ {moved}件を、プラン全体のコメントの欄に移しました")]);
        }
        self.refresh_plan_list();
        // 初めて入る部屋は、軽減表が手元にそろってから入る
        let empty = r.stop.is_some() && !got_plans;
        if !here && !empty && !self.enter_room(&sent.sheet, cx) {
            return false;
        }

        // 初めて入った部屋は、全部が新しいので並べない
        let told = std::mem::take(&mut self.sheets.news.changes);
        self.sheets.news.changes = if joined { Vec::new() } else { sync_news::gather([told, taken.changes].concat()) };
        for w in taken.warnings {
            if !self.sheets.warnings.contains(&w) {
                self.sheets.warnings.push(w);
            }
        }
        if ok && r.stop.is_none() {
            self.sheets.msg = Some("同期しました。".into());
        }
        let Some(stop) = r.stop else { return ok };
        match stop {
            raid_room_sheets::RoomStop::Conflicts { key, conflicts } => {
                let title = self.plan_list.iter().find(|p| p.id == key).map(|p| p.title.clone()).unwrap_or_default();
                self.sheets.confirm = Some(SheetConfirm::Conflicts { key, title, conflicts });
            }
            raid_room_sheets::RoomStop::Busy(who) => {
                self.sheets.msg = Some(format!("ほかの人（{who}）が同期しています。少し待ってから、もう一度同期してください。"));
            }
            raid_room_sheets::RoomStop::Failed(e) => self.sheet_failed(&sent.sheet, &e),
        }
        false
    }

    /// 開いている軽減表の結果を取り込む。取り込めなければ false（理由は `SheetPanel::msg`）
    fn take_open_plan(
        &mut self,
        r: raid_room_sheets::SyncReport,
        sent: &SentPlan,
        taken: &mut Taken,
        several: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (mine, was) = (self.plan.to_json(), self.plan.clone());
        let mut from = sent.plan.clone();
        taken.late.give_ids(&mut from, &mut self.plan, &r.plan, &taken.people);
        // 同期の最中にこのウィンドウで直したものは、同期の結果に足す（次の同期で書く）
        let (plan, notes) = match raid_room_sheets::rebase_plan(&self.skills, &from, &self.plan, &r.plan) {
            Ok(x) => x,
            Err(e) => {
                // 控えを変えていないので、もう一度同期すればそろう
                self.sheets.msg = Some(self.explain_sheet_error(&e));
                return false;
            }
        };
        // 同期の最中に直していなければ、知らせは同期のほうで済んでいる
        let notes = if mine == sent.plan.to_json() { Vec::new() } else { notes };
        let changed = plan.to_json() != mine;
        taken.tell(&plan.title, sync_news::between(&self.skills, &was, &plan));
        // 初めての同期で中身まで替わったら、元に戻せるように積む。ほかは自分の操作ではないので積まない
        let replaced = !sent.had_base && plan.to_json() != self.plan.to_json();
        if changed {
            if replaced {
                self.history.give_ids(&taken.people, &plan);
            } else {
                self.history.synced(&self.skills, &taken.people, &plan);
            }
            self.plan = plan;
            self.names_stale();
            self.board.lanes.clear();
        }
        let saved = if replaced { self.changed(cx) } else { self.persist(cx) };
        // 控えは、プランを保存できたときだけ進める。控えだけが新しいと、ファイルの古いプランを読み直したときに、
        // シートで足されたものを「アプリで消した」と取り違えて、次の同期で消してしまう
        if saved {
            let synced = raid_room_store::SyncedState { spreadsheet_id: self.room_id.clone(), plan_json: r.plan.to_json() };
            (self.meta.sheet_plan, self.meta.synced) = (Some(r.plan_id.clone()), Some(synced));
            self.storage.save_meta(&self.plan_id, &self.meta);
        }
        note_plan(taken, &r, Some(sent), notes, several);
        true
    }

    /// 開いていない軽減表の結果をファイルに取り込む。`sent` がなければ、シートで見つけた新しいもの
    fn take_plan_file(
        &mut self,
        sheet: &str,
        r: raid_room_sheets::SyncReport,
        sent: Option<&SentPlan>,
        taken: &mut Taken,
        several: bool,
    ) -> bool {
        let id = sent.map_or_else(|| self.storage.new_plan_id(platform::now_secs()), |s| s.id.clone());
        // 待つあいだにほかのウィンドウで直されていたら、その分も残す
        let disk = self.storage.plan_file_text(&id);
        let mut was = None;
        let merged = match (sent, self.storage.load_plan_file(&id)) {
            (Some(s), Some(mut now)) => {
                // 開いていない軽減表の名前は、アプリで直しても、同期するまで前のまま
                let mut before = now.clone();
                before.follow_people(&taken.seen);
                was = Some(before);
                let mut from = s.plan.clone();
                taken.late.give_ids(&mut from, &mut now, &r.plan, &taken.people);
                raid_room_sheets::rebase_plan(&self.skills, &from, &now, &r.plan)
            }
            // 待つあいだに、ほかのウィンドウで削除された
            (Some(_), None) => return true,
            (None, _) => Ok((r.plan.clone(), Vec::new())),
        };
        let mut changes = (String::new(), Vec::new());
        let saved = merged.map_err(|e| self.explain_sheet_error(&e)).and_then(|(plan, notes)| {
            changes = match &was {
                Some(was) => (plan.title.clone(), sync_news::between(&self.skills, was, &plan)),
                None => (ROOM.to_string(), vec![sync_news::new_plan(&plan.title)]),
            };
            let saved = self.storage.save_plan_checked(&id, &plan, disk.as_deref());
            saved.map(|_| notes).map_err(|_| format!("「{}」を保存できませんでした。もう一度同期してください", plan.title))
        });
        let notes = match saved {
            Ok(notes) => notes,
            Err(e) => {
                self.sheets.msg = Some(e);
                return false;
            }
        };
        taken.tell(&changes.0, changes.1);
        let mut meta = self.storage.load_meta(&id);
        meta.room = Some(sheet.to_string());
        meta.sheet_plan = Some(r.plan_id.clone());
        meta.synced = Some(raid_room_store::SyncedState { spreadsheet_id: sheet.to_string(), plan_json: r.plan.to_json() });
        self.storage.save_meta(&id, &meta);
        note_plan(taken, &r, sent, notes, several);
        true
    }

    /// ほかの人が部屋から消した軽減表は、手元に「自分だけ」として残す（自分の直したものが、黙って消えないように）
    fn keep_gone_plan(&mut self, id: &str, taken: &mut Taken) {
        let open = id == self.plan_id;
        let mut meta = if open { self.meta.clone() } else { self.storage.load_meta(id) };
        (meta.room, meta.sheet_plan, meta.synced) = (Some(raid_room_store::LOCAL_ROOM.into()), None, None);
        self.storage.save_meta(id, &meta);
        if open {
            self.meta = meta;
        }
        let title = self.plan_list.iter().find(|p| p.id == id).map(|p| p.title.clone()).unwrap_or_default();
        taken.warn("", [format!("「{title}」は、ほかの人が部屋から消したので、「自分だけ」に移しました")]);
    }

    pub(super) fn render_sheets(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        // 認証の状態: ログイン不要（サービスアカウント）なら何も出さない
        enum AuthUi {
            LoggedIn(bool),
            NoLogin,
            Missing(String),
        }
        let auth_ui = match self.google_auth().map(|g| g.user().map(|app| app.is_logged_in())) {
            Ok(Some(logged_in)) => AuthUi::LoggedIn(logged_in),
            Ok(None) => AuthUi::NoLogin,
            Err(e) => AuthUi::Missing(e),
        };
        let busy = self.sheets.busy;
        let mut panel = div().flex().flex_col().gap_3().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Icon::new(Ic::RefreshCw).size(px(16.0)).text_color(accent()))
                .child(div().flex_1().text_base().font_weight(FontWeight::BOLD).child("部屋の同期"))
                .when(matches!(auth_ui, AuthUi::LoggedIn(true)), |d| {
                    d.child(
                        Button::new("g-logout")
                            .xsmall()
                            .ghost()
                            .icon(Ic::LogOut)
                            .tooltip("Google からログアウト（別のアカウントでログインし直すとき）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Ok(Some(app)) = this.google_auth().map(|g| g.user()) {
                                    app.logout();
                                }
                                this.sheets.msg = Some("ログアウトしました".into());
                                cx.notify();
                            })),
                    )
                }),
        );
        // 1. ログイン（必要なときだけ）
        match auth_ui {
            AuthUi::Missing(label) => {
                return panel.child(div().text_xs().text_color(text_dim()).child(label)).child(self.render_news(cx));
            }
            AuthUi::LoggedIn(false) => return panel.child(self.render_google_login(cx)).child(self.render_news(cx)),
            AuthUi::LoggedIn(true) | AuthUi::NoLogin => {}
        }
        let syncing = busy == Some(SheetBusy::Sync);
        // 先にシートを選んでもらうあいだは、そちらを目立たせる
        let pick_first = matches!(&self.sheets.confirm, Some(SheetConfirm::Allow(_)));
        panel = panel.child(
            div().flex().gap_2().child(
                Button::new("sheet-sync")
                    .small()
                    .when(!pick_first, |b| b.primary())
                    .icon(Ic::RefreshCw)
                    .label("同期")
                    .loading(syncing)
                    .tooltip("部屋の軽減表と日程を、スプレッドシートとそろえます")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.sheets.busy.is_none() {
                            this.room_sync(cx);
                        }
                    })),
            ),
        );
        match self.sheets.confirm.clone() {
            Some(SheetConfirm::Conflicts { title, conflicts, .. }) => panel = panel.child(self.render_conflicts(&title, conflicts, cx)),
            Some(SheetConfirm::Allow(_)) => panel = panel.child(self.render_allow(cx)),
            None => {}
        }
        if let Some(m) = self.sheets.msg.clone() {
            panel = panel.child(div().text_xs().child(m));
        }
        if self.room_dirty() && !syncing && self.sheets.confirm.is_none() {
            panel = panel.child(div().text_xs().text_color(warn()).child("まだ同期していない変更があります"));
        }
        panel.child(self.render_news(cx))
    }
}

impl PlannerView {
    /// ぶつかりを1つずつ選んでもらう（アプリの値 / シートの値）。全部選んだら、選んだ内容で同期する
    fn render_conflicts(&self, title: &str, cs: Vec<raid_room_sheets::Conflict>, cx: &mut Context<Self>) -> impl IntoElement {
        let all_chosen = cs.iter().all(|c| self.sheets.choices.contains_key(&c.key));
        // どこのことか（日程は部屋のもので、軽減表のものではない）
        let place = match (cs.iter().any(|c| c.in_schedule()), cs.iter().all(|c| c.in_schedule())) {
            (_, true) => "日程".to_string(),
            (true, _) => format!("「{title}」と日程"),
            _ => format!("「{title}」"),
        };
        let mut list = div().flex().flex_col().gap_2();
        for (i, c) in cs.iter().enumerate() {
            let chosen = self.sheets.choices.get(&c.key).copied();
            let pick = |name: &'static str, label: String, choice: raid_room_sheets::Choice, cx: &mut Context<Self>| {
                let key = c.key.clone();
                Button::new(ElementId::Name(format!("{name}-{i}").into()))
                    .xsmall()
                    .label(label)
                    .when(chosen == Some(choice), |b| b.primary())
                    .when(chosen != Some(choice), |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sheets.choices.insert(key.clone(), choice);
                        cx.notify();
                    }))
            };
            list = list.child(
                div().flex().flex_col().gap_1().child(div().text_xs().text_color(text_main()).child(c.label.clone())).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(pick("pick-local", format!("アプリ: {}", c.local), raid_room_sheets::Choice::Local, cx))
                        .child(pick("pick-remote", format!("シート: {}", c.remote), raid_room_sheets::Choice::Remote, cx)),
                ),
            );
        }
        div()
            .id("sheet-conflicts")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(warn().opacity(0.14))
            .child(div().text_xs().text_color(text_main()).child(format!(
                "{place}で、同じところがアプリとスプレッドシートで違う内容に直されています（{}件）。残すほうを選んでください。まだ書き込んでいません。",
                cs.len()
            )))
            .child(list)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("conflicts-sync")
                            .xsmall()
                            .primary()
                            .label("選んだ内容で同期する")
                            .disabled(!all_chosen)
                            .on_click(cx.listener(|this, _, _, cx| this.room_sync(cx))),
                    )
                    .child(Button::new("conflicts-cancel").xsmall().ghost().label("やめる").on_click(cx.listener(|this, _, _, cx| {
                        this.sheets.clear_confirm();
                        cx.notify();
                    }))),
            )
    }
}

/// 軽減表1つの結果から、知らせることを集める。部屋に軽減表がいくつもあれば、どれのことか書く
fn note_plan(taken: &mut Taken, r: &raid_room_sheets::SyncReport, sent: Option<&SentPlan>, notes: Vec<String>, several: bool) {
    let e = &r.sheet_edits;
    let about = if several { r.plan.title.as_str() } else { "" };
    taken.warn(about, raid_room_sheets::notice_texts(&e.warnings).into_iter().chain(r.notes.iter().cloned()).chain(notes));
    if let Some(s) = sent.filter(|s| s.had_base) {
        taken.renames.extend(s.plan.renames_to(&r.plan));
    }
}
