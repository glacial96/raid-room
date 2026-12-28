//! 部屋に入る・作る・名前を変える・移る。部屋 ＝ スプレッドシート（docs/specs/rooms.md）。
//!
//! 使う人が部屋を行き来することはほとんどないので、最後にいた部屋に入ったまま起動する。入った部屋は覚えておき、1回で戻れるようにする。

use super::google_login::After;
use super::sheets::SheetBusy;
use super::*;
use raid_room_store::LOCAL_ROOM;

/// 入ったことのある部屋（一覧に出すもの）
pub(super) struct KnownRoom {
    pub(super) id: String,
    pub(super) name: String,
}

/// 起動したときの部屋を決め、入ったことのある部屋の記録がなければ（前の形）、手元の軽減表から作る
pub(super) fn first_room(storage: &Storage, ui: &mut UiSettings, plans: &[raid_room_store::PlanEntry]) {
    if ui.rooms.is_none() {
        let mut rooms: Vec<String> = Vec::new();
        for p in plans.iter().filter(|p| p.room != LOCAL_ROOM) {
            if !rooms.contains(&p.room) {
                rooms.push(p.room.clone());
            }
        }
        ui.rooms = Some(rooms);
        if ui.current_room.is_empty() {
            ui.current_room = storage.load_meta(&ui.current_plan).room_id().to_string();
        }
        // 前の形では、つないでいない軽減表を開くと見えた「この PC」の日程。もう開く場所がないので、いる部屋に足すか聞く
        if ui.current_room != LOCAL_ROOM {
            let mut room = storage.load_room(&ui.current_room);
            room.left_behind = storage.load_room(LOCAL_ROOM).schedule;
            // 書けなければ、次に開いたときにもう1度ここを通る
            storage.save_room(&ui.current_room, &room).ok();
        }
        storage.save_ui_settings(ui);
    }
}

impl PlannerView {
    /// 部屋の名前（部屋に入っていなければ空）
    pub(super) fn room_title(&self) -> &str {
        self.room_sheet().map_or("", |_| self.room.name())
    }

    /// 部屋のスプレッドシートの URL（招待のリンクでもある）
    pub(super) fn room_url(&self) -> Option<String> {
        self.room_sheet().map(|id| format!("https://docs.google.com/spreadsheets/d/{id}/edit"))
    }

    /// 入ったことのある部屋のうち、今いる部屋のほか（新しい順）
    pub(super) fn other_rooms(&self) -> Vec<KnownRoom> {
        let ids = self.ui.rooms.iter().flatten().filter(|id| **id != self.room_id);
        ids.map(|id| KnownRoom { id: id.clone(), name: self.storage.load_room(id).name().to_string() }).collect()
    }

    /// 部屋を開く（ファイルから読む）
    pub(super) fn open_room(&mut self, id: String) {
        self.room = self.storage.load_room(&id);
        self.room_seen = self.room.clone();
        self.room_id = id;
        self.room_name.mark_stale();
        self.members.stale();
        self.members.history = Default::default();
        self.days.inputs_stale();
        self.sheets.forget();
    }

    /// 部屋に入り、軽減表を開く。今の軽減表を保存できなければ、移らずに false
    pub(super) fn enter_room(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        self.commit_inputs(cx);
        let (left, days) = (self.room_id.clone(), self.room.schedule.clone());
        self.open_room(id.to_string());
        self.refresh_plan_list();
        if !self.open_any_plan(cx) {
            self.open_room(left);
            self.refresh_plan_list();
            return false;
        }
        self.mode = Mode::Plan;
        self.ui.entered(id);
        self.storage.save_ui_settings(&self.ui);
        // 部屋に入る前に、この PC だけで出していた練習日
        if left == LOCAL_ROOM {
            self.room.left_behind = days;
            self.save_room();
            let n = self.left_behind().len();
            if n > 0 {
                self.status = format!("部屋に入る前の練習日 {n}件を、日程の画面でこの部屋にも追加できます").into();
            }
        }
        cx.notify();
        true
    }

    /// 一覧から、入ったことのある部屋へ戻る。手元の内容をすぐに出して、続けて同期する
    pub(super) fn return_to_room(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) || !self.enter_room(id, cx) {
            return;
        }
        let ready = self.google_auth().is_ok_and(|g| g.token_source().is_ok());
        if ready {
            self.room_sync(cx);
        }
    }

    /// 一覧から外す（部屋はなくならない。リンクでまた入れる）
    pub(super) fn forget_room(&mut self, id: &str, cx: &mut Context<Self>) {
        self.ui.rooms.iter_mut().for_each(|r| r.retain(|x| x != id));
        self.storage.save_ui_settings(&self.ui);
        cx.notify();
    }

    /// 「部屋を作る」
    pub(super) fn create_room(&mut self, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) {
            return;
        }
        self.sheets.forget();
        let title = self.start.name.read(cx).value().trim().to_string();
        if title.is_empty() {
            self.sheets.msg = Some("部屋の名前を入れてください".into());
            cx.notify();
            return;
        }
        self.with_google(After::Create(title), cx);
    }

    /// 「部屋に入る」（もらったリンクから）
    pub(super) fn join_room(&mut self, cx: &mut Context<Self>) {
        if self.busy_with_plan(cx) {
            return;
        }
        self.sheets.forget();
        match raid_room_sheets::spreadsheet_id(&self.start.link.read(cx).value()) {
            Some(id) if id == self.room_id => {
                self.mode = if self.plan_id.is_empty() { Mode::Schedule } else { Mode::Plan };
                cx.notify();
            }
            // 手元にもう軽減表がある部屋なら、先に入る（直したものとぶつかっても、部屋の中で選べるように）
            Some(id) if self.plan_list.iter().any(|p| p.room == id) => self.return_to_room(&id, cx),
            Some(id) => self.with_google(After::Join(id), cx),
            None => {
                self.sheets.msg = Some("もらったリンク（スプレッドシートの URL）を貼ってください".into());
                cx.notify();
            }
        }
    }

    /// `title` という名前のスプレッドシートを作って（リンクを知っている全員が編集できる）、その部屋に入る
    pub(super) fn create_sheet(&mut self, title: String, cx: &mut Context<Self>) {
        let Some(auth) = self.sheets_auth() else {
            cx.notify();
            return;
        };
        self.sheets.busy = Some(SheetBusy::Create);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = title.clone();
            let result = cx
                .background_executor()
                .spawn(async move { raid_room_sheets::Sheets::create_shared(auth, platform::http(), &title).await })
                .await;
            this.update(cx, |this, cx| {
                this.sheets.busy = None;
                match result {
                    Ok(sheet) => this.enter_new_room(sheet.id(), name, cx),
                    Err(e) => this.sheets.msg = Some(this.explain_sheet_error(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 作ったばかりの部屋に入り、招いた人が開いて使えるように、最初の軽減表を書き込む
    pub(super) fn enter_new_room(&mut self, id: &str, title: String, cx: &mut Context<Self>) {
        // 書けないときは、同期の結果を保存するところで知らせる
        let mut room = raid_room_store::Room { title, ..Default::default() };
        if self.room_id == LOCAL_ROOM {
            // 部屋を作る前に登録していたメンバーを、そのまま連れていく
            room.set_members(self.room.members().to_vec());
        }
        self.storage.save_room(id, &room).ok();
        if self.enter_room(id, cx) {
            self.room_sync(cx);
        }
    }

    /// 部屋の名前の入力を確定する。スプレッドシートの名前は、次の同期で変わる
    pub(super) fn commit_room_name(&mut self, cx: &mut Context<Self>) {
        let Some((id, name)) = self.room_name.edit(cx) else { return };
        if id != self.room_id || self.room_sheet().is_none() {
            return;
        }
        self.room_name.committed(name.clone());
        self.room.new_title = (name != self.room.title).then_some(name);
        self.save_room();
        cx.notify();
    }

    /// 招待のリンクをコピーする
    pub(super) fn copy_invite(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.room_url() else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        self.invite_copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            this.update(cx, |this, cx| {
                this.invite_copied = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 初めの画面（部屋に入る・作る）を出す
    pub(super) fn show_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_inputs(cx);
        self.sheets.forget();
        self.set_mode(Mode::Start, window, cx);
    }
}
