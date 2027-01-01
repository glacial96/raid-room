//! 何を、どのキーに、どの形で保存するか。
//!
//! キーはデスクトップのファイルの置き場所（設定・データのフォルダからの相対パス）と同じ（docs/architecture.md）。

use std::sync::Arc;

use raid_room_core::{Plan, SkillBook, SkillLibrary, people_from_older};

use crate::store::{Area, MemoryStore, Store};

const SAMPLE_PLAN: &str = include_str!("../data/sample_plan.json");

pub fn sample_plan() -> Plan {
    let mut plan = Plan::from_json(SAMPLE_PLAN).expect("同梱サンプルが壊れています");
    plan.sort();
    plan
}

/// 保存の入口。保存先（[`Store`]）を差し替えられる。複製しても同じ保存先を指す
#[derive(Clone)]
pub struct Storage {
    store: Arc<dyn Store>,
}

impl Storage {
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self { store }
    }

    /// 終わると消える保存先（テスト用）
    pub fn memory() -> Self {
        Self::new(Arc::new(MemoryStore::default()))
    }

    /// 設定フォルダのファイルの中身
    pub fn config_text(&self, key: &str) -> Option<String> {
        self.store.read_text(Area::Config, key)
    }

    /// 同梱のスキル定義（パッチごと）に、設定フォルダの skills.toml があればスキル1つずつ重ねる。
    /// 戻り値の文字列は知らせること（上書きした・読めなかったスキルがある）
    pub fn load_skills(&self) -> (SkillLibrary, Option<String>) {
        let lib = SkillLibrary::bundled();
        let (lib, mut msg) = match self.store.read_text(Area::Config, "skills.toml") {
            Some(src) => match SkillBook::from_toml(&src) {
                Ok(over) => {
                    let (lib, m) = lib.with_override(over);
                    (lib, Some(m))
                }
                Err(e) => (lib, Some(format!("{e}（設定フォルダの skills.toml は使いません）"))),
            },
            None => (lib, None),
        };
        let skipped: Vec<String> =
            lib.books().iter().flat_map(|b| b.skipped.iter().map(move |s| format!("{} {s}", b.game_version))).collect();
        if !skipped.is_empty() {
            let m = format!("読めなかったスキル定義 {}件（{}）", skipped.len(), skipped.join("、"));
            msg = Some(match msg {
                Some(x) => format!("{x}。{m}"),
                None => m,
            });
        }
        (lib, msg)
    }

    /// 保存してあるプランの一覧（新しく更新した順）
    pub fn list_plans(&self) -> Vec<PlanEntry> {
        let mut out: Vec<PlanEntry> = self
            .store
            .list(Area::Data, "plans")
            .into_iter()
            .filter_map(|e| {
                let name = e.key.strip_prefix("plans/")?;
                let id = name.strip_suffix(".json").filter(|s| !s.ends_with(".meta"))?.to_string();
                let text = self.store.read_text(Area::Data, &e.key)?;
                let title = match Plan::from_json(&text) {
                    Ok(p) => p.title,
                    // 新しい版のアプリで保存されたプランは、一覧には出す（開くと理由を知らせる）
                    Err(_) => {
                        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
                        if raid_room_core::format_version_of(&v) <= raid_room_core::FORMAT_VERSION {
                            return None;
                        }
                        format!("{}（新しい版のアプリが必要）", v["title"].as_str().unwrap_or("軽減表"))
                    }
                };
                let meta = self.load_meta(&id);
                let unsynced = meta.unsynced(&text);
                let room = meta.room_id().to_string();
                Some(PlanEntry { id, title, modified_ms: e.modified_ms, room, sheet_plan: meta.sheet_plan, unsynced })
            })
            .collect();
        out.sort_by_key(|p| std::cmp::Reverse(p.modified_ms));
        out
    }

    pub fn load_plan_file(&self, id: &str) -> Option<Plan> {
        self.load_plan(id).ok()
    }

    /// プランを読む（読めなければ理由）
    pub fn load_plan(&self, id: &str) -> Result<Plan, String> {
        let text = self.store.read_text(Area::Data, &plan_key(id)).ok_or("軽減表が見つかりません")?;
        let mut plan = Plan::from_json(&text).map_err(|e| e.to_string())?;
        plan.sort();
        Ok(plan)
    }

    pub fn save_plan_file(&self, id: &str, plan: &Plan) -> Result<(), String> {
        self.store.write(Area::Data, &plan_key(id), plan.to_json().as_bytes())
    }

    /// 保存してあるプランのファイルの中身（ほかのウィンドウが書いたかを見分ける）
    pub fn plan_file_text(&self, id: &str) -> Option<String> {
        self.store.read_text(Area::Data, &plan_key(id))
    }

    /// プランを保存する。ほかのウィンドウが先に書いていたら、上書きせずに `ChangedElsewhere`。
    /// 戻り値は書いた中身（次の保存の `expected` にする）
    pub fn save_plan_checked(&self, id: &str, plan: &Plan, expected: Option<&str>) -> Result<String, SaveError> {
        if changed_elsewhere(expected, self.plan_file_text(id).as_deref()) {
            return Err(SaveError::ChangedElsewhere);
        }
        let text = plan.to_json();
        self.store.write(Area::Data, &plan_key(id), text.as_bytes()).map_err(SaveError::Io)?;
        Ok(text)
    }

    pub fn delete_plan_file(&self, id: &str) {
        self.store.delete(Area::Data, &plan_key(id));
        self.store.delete(Area::Data, &meta_key(id));
        self.store.delete(Area::Data, &practice_key(id));
    }

    /// 新しいプランの ID（作った時刻 `now_secs`（UNIX 秒）から）
    pub fn new_plan_id(&self, now_secs: f64) -> String {
        let ms = (now_secs * 1000.0) as u64;
        // 同じミリ秒に作っても既存のプランを上書きしないよう、空いている番号を探す
        (0..)
            .map(|n| if n == 0 { format!("plan-{ms}") } else { format!("plan-{ms}-{n}") })
            .find(|id| !self.store.exists(Area::Data, &plan_key(id)))
            .unwrap_or_else(|| format!("plan-{ms}"))
    }

    /// 付属情報を読む。同期の記録のプランは、今の保存形式に読み直しておく
    /// （保存形式の版を上げたあと、古い版のまま比べると、何も変えていなくても「変更あり」と出てしまう）
    pub fn load_meta(&self, id: &str) -> PlanMeta {
        let mut meta: PlanMeta =
            self.store.read_text(Area::Data, &meta_key(id)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        if let Some(s) = meta.synced.as_mut()
            && let Ok(p) = Plan::from_json(&s.plan_json)
        {
            s.plan_json = p.to_json();
        }
        meta
    }

    pub fn save_meta(&self, id: &str, meta: &PlanMeta) {
        if let Ok(json) = serde_json::to_string(meta) {
            let _ = self.store.write(Area::Data, &meta_key(id), json.as_bytes());
        }
    }

    /// プランの練習日の控え（docs/specs/practice-review.md の「前の練習日と比べる」）
    pub fn load_practice(&self, id: &str) -> Vec<raid_room_core::PracticeDay> {
        self.store.read_text(Area::Data, &practice_key(id)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save_practice(&self, id: &str, days: &[raid_room_core::PracticeDay]) {
        if let Ok(json) = serde_json::to_string(days) {
            let _ = self.store.write(Area::Data, &practice_key(id), json.as_bytes());
        }
    }

    /// 保存した FF Logs のクライアント ID（自分で作った Public Client のもの。ログインのトークンは別のファイル）
    pub fn fflogs_client_id(&self) -> Option<String> {
        let cfg: FflogsConfig = toml::from_str(&self.store.read_text(Area::Config, FFLOGS_KEY)?).ok()?;
        // Secret のある前の形は、ログインに使えないクライアントのもの
        Some(cfg.client_id).filter(|id| !id.is_empty() && cfg.client_secret.is_none())
    }

    /// FF Logs のクライアント ID を設定フォルダの fflogs.toml に保存する
    pub fn save_fflogs_client_id(&self, client_id: &str) -> Result<(), String> {
        let text = toml::to_string(&FflogsConfig { client_id: client_id.to_string(), client_secret: None }).map_err(|e| e.to_string())?;
        self.store.write(Area::Config, FFLOGS_KEY, text.as_bytes())
    }

    pub fn load_ui_settings(&self) -> UiSettings {
        self.store.read_text(Area::Config, UI_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save_ui_settings(&self, s: &UiSettings) {
        if let Ok(json) = serde_json::to_string_pretty(s) {
            let _ = self.store.write(Area::Config, UI_KEY, json.as_bytes());
        }
    }

    pub fn load_room(&self, id: &str) -> Room {
        self.read_room(id).unwrap_or_default()
    }

    /// 部屋を読む。ファイルがなければ None。
    /// 読めない中身（壊れた・新しい版のアプリが書いた）は、次の保存で消えないよう、別の名前に写しておく
    pub fn read_room(&self, id: &str) -> Option<Room> {
        let text = self.store.read_text(Area::Data, &room_key(id))?;
        match serde_json::from_str::<Room>(&text) {
            Ok(room) => Some(room.migrate()),
            Err(_) => {
                let _ = self.store.write(Area::Data, &format!("{}.unreadable", room_key(id)), text.as_bytes());
                None
            }
        }
    }

    pub fn save_room(&self, id: &str, room: &Room) -> Result<(), String> {
        let json = serde_json::to_string_pretty(room).map_err(|e| e.to_string())?;
        self.store.write(Area::Data, &room_key(id), json.as_bytes())
    }

    /// 閉じたときに書きかけだったコメント（1件ずつの形は画面の側で決める）。
    /// ファイルごと読めないときは、次の保存で消えないよう、別の名前に写しておく
    pub fn comment_drafts(&self) -> Vec<serde_json::Value> {
        let Some(text) = self.store.read_text(Area::Data, DRAFTS_KEY) else { return Vec::new() };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = self.store.write(Area::Data, &format!("{DRAFTS_KEY}.unreadable"), text.as_bytes());
            Vec::new()
        })
    }

    /// 書きかけを保存する。変わっていなければ書かない
    pub fn save_comment_drafts(&self, drafts: &[serde_json::Value]) -> Result<(), String> {
        if self.comment_drafts() == drafts {
            return Ok(());
        }
        let text = serde_json::to_string(drafts).map_err(|e| e.to_string())?;
        self.store.write(Area::Data, DRAFTS_KEY, text.as_bytes())
    }
}

// ─── プランの保存（複数） ───
//
// プランは plans/<ID>.json に1つずつ保存する。スプレッドシートの URL や同期の記録など、
// そのパソコンだけの付属情報は plans/<ID>.meta.json に分ける（プランの JSON はスプレッドシートと共有するため）。

fn plan_key(id: &str) -> String {
    format!("plans/{id}.json")
}

fn meta_key(id: &str) -> String {
    format!("plans/{id}.meta.json")
}

fn practice_key(id: &str) -> String {
    format!("practice/{id}.json")
}

/// プラン一覧の1件
#[derive(Clone, Debug)]
pub struct PlanEntry {
    pub id: String,
    pub title: String,
    /// 最後に保存した時刻（UNIX 時間のミリ秒。わからなければ 0）
    pub modified_ms: u64,
    /// 部屋の ID（つないだスプレッドシートの ID。つないでいなければ `LOCAL_ROOM`）
    pub room: String,
    /// シートの中のプランの ID（部屋に出したことがなければ None）
    pub sheet_plan: Option<String>,
    /// 部屋のプランで、まだ同期していない変更がある
    pub unsynced: bool,
}

impl PlanEntry {
    /// 作った順に並べるための値（ID は作った時刻と、同じ時刻の中の番号）
    fn created(&self) -> (u64, u64) {
        let mut nums = self.id.split('-').skip(1).map(|n| n.parse().unwrap_or(0));
        (nums.next().unwrap_or(0), nums.next().unwrap_or(0))
    }
}

/// 一覧のうち、部屋 `room` のプラン。並べ替えた順（`order`。プランの ID）で、そこにないものは後ろに作った順で
/// （開いた順にすると、押すたびに並びが変わる）
pub fn plans_in<'a>(list: &'a [PlanEntry], room: &str, order: &[String]) -> Vec<&'a PlanEntry> {
    let mut out: Vec<&PlanEntry> = list.iter().filter(|p| p.room == room).collect();
    out.sort_by_key(|p| (order.iter().position(|id| *id == p.id).unwrap_or(usize::MAX), p.created()));
    out
}

/// 保存の失敗
#[derive(Debug, PartialEq)]
pub enum SaveError {
    /// このウィンドウが最後に読んだ・書いたあとに、ほかのウィンドウ（アプリ）がファイルを書いた
    ChangedElsewhere,
    Io(String),
}

/// ほかが書いたか: このウィンドウが最後に読んだ・書いた中身（`expected`）と、今のファイル（`now`）が違う。
/// どちらかがない（新しいプラン、消されたファイル）ときは、書いたとはみなさない
pub fn changed_elsewhere(expected: Option<&str>, now: Option<&str>) -> bool {
    matches!((expected, now), (Some(e), Some(n)) if e != n)
}

/// プランごとの、このパソコンだけの付属情報
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlanMeta {
    /// どの部屋のプランか（[`LOCAL_ROOM`] は「自分だけ」）。ない（前の形）なら、同期の記録から決まる
    pub room: Option<String>,
    /// 最後に同期した状態
    pub synced: Option<SyncedState>,
    /// スプレッドシートの中の、このプランの ID（1つのシートに複数のプランを入れられる）
    pub sheet_plan: Option<String>,
    /// 時間軸に出さないメンバーの ID（自分の担当だけ見たいときなど）
    pub hidden_members: Vec<String>,
    /// 部屋に軽減表がないので、アプリが作ったもの。手つかずなら、ほかの軽減表が部屋に入ったときに消す
    pub auto: bool,
}

impl PlanMeta {
    /// プランの部屋の ID
    pub fn room_id(&self) -> &str {
        let synced = self.synced.as_ref().map(|s| s.spreadsheet_id.as_str());
        self.room.as_deref().or(synced).filter(|s| !s.is_empty()).unwrap_or(LOCAL_ROOM)
    }

    /// 部屋のプランで、保存した中身（`text`）が、最後に同期したものと違う
    pub fn unsynced(&self, text: &str) -> bool {
        self.room_id() != LOCAL_ROOM && self.synced.as_ref().is_none_or(|s| s.plan_json != text)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FflogsConfig {
    client_id: String,
    /// 前の形（ID と Secret でつないでいたとき）だけにある
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_secret: Option<String>,
}

const DRAFTS_KEY: &str = "drafts.json";
const FFLOGS_KEY: &str = "fflogs.toml";

/// 画面の設定（テーマ・表示モード）。
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub dark: bool,
    /// スキルをアイコンのみで表示
    pub icon_only: bool,
    pub mit_only: bool,
    /// リキャストのない回復魔法を出さない（`mit_only` なら、回復はどれも出さない）
    pub no_heal_spells: bool,
    /// 圧縮表示（列をスキル専用にせず、その時々で使うスキルだけ詰めて並べる）
    pub compact: bool,
    /// 最後に開いていたプランの ID
    pub current_plan: String,
    /// 最後にいた部屋の ID（[`LOCAL_ROOM`] は、部屋に入っていない）。空なら、開いていたプランの部屋
    pub current_room: String,
    /// 入ったことのある部屋の ID（新しい順）。None なら、まだ記録していない（前の形）
    pub rooms: Option<Vec<String>>,
    /// 「自分だけ」の軽減表の順（プランの ID）。部屋の軽減表の順は [`Room::order`]
    pub private_order: Vec<String>,
    /// 左の列を細く畳む
    pub narrow_room: bool,
    /// 左の列の幅（畳んでいないとき）
    pub room_width: f32,
    /// 全員を1画面に（圧縮表示＋アイコンのみ）
    pub fit_all: bool,
    /// 表の中にコメントの本文を出す
    pub show_notes: bool,
    /// 自分の名前（部屋の ID ごと）。日程の自分の列を目立たせる。その PC だけのもの
    pub me: std::collections::BTreeMap<String, String>,
    /// 自分の出す列（軽減表の ID → 列の ID）。選んでいなければ、`me` の人のジョブの列
    pub my_seat: std::collections::BTreeMap<String, String>,
    /// ログの取り込みで、被弾のない詠唱（ギミックの名前）も攻撃の行にする
    pub import_casts: bool,
    /// ログの取り込みで、リキャストのない回復魔法も置く
    pub import_heal_spells: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            dark: true,
            icon_only: true,
            mit_only: false,
            no_heal_spells: false,
            compact: false,
            current_plan: String::new(),
            current_room: String::new(),
            rooms: None,
            private_order: Vec::new(),
            narrow_room: false,
            room_width: 230.0,
            fit_all: false,
            show_notes: true,
            me: Default::default(),
            my_seat: Default::default(),
            import_casts: true,
            import_heal_spells: false,
        }
    }
}

const UI_KEY: &str = "ui.json";

/// 最後に同期した時点のプラン（スプレッドシートごと）。次の同期で、アプリで直したところを見分ける控え（docs/specs/sheet-sync.md の 5.3）
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SyncedState {
    pub spreadsheet_id: String,
    pub plan_json: String,
}

// ─── 部屋（docs/specs/schedule.md） ───

/// 部屋の、この PC の控え。部屋 ＝ スプレッドシート。部屋に入っていないときの日程は [`LOCAL_ROOM`] に置く
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Room {
    /// 部屋の名前（スプレッドシートの名前。同期のときに覚える）
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub schedule: raid_room_core::Schedule,
    /// 前回の同期の日程（次の同期で、アプリで直したところを見分ける控え）
    #[serde(default)]
    pub synced_schedule: Option<raid_room_core::Schedule>,
    /// 前回の同期の、部屋のメンバー（「メンバー」のシートの順）
    #[serde(default)]
    pub people: Vec<raid_room_core::Person>,
    /// アプリで直した部屋のメンバー（直していなければ None）。次の同期で、「メンバー」のシートも変える
    #[serde(default)]
    pub edited_people: Option<Vec<raid_room_core::Person>>,
    /// 前の版がアプリで直した名前（人の ID → 名前）。読んだら `edited_people` に移す
    #[serde(default, skip_serializing)]
    pub names: std::collections::BTreeMap<String, String>,
    /// アプリで付け直した名前。次の同期で、スプレッドシートの名前にする
    #[serde(default)]
    pub new_title: Option<String>,
    /// アプリで部屋から消した軽減表。次の同期で、スプレッドシートからも消す
    #[serde(default)]
    pub removed: Vec<RemovedPlan>,
    /// 部屋の軽減表の順（プランの ID）。同期すると、シートの順にそろう
    #[serde(default)]
    pub order: Vec<String>,
    /// アプリで並べ替えた。次の同期で、シートの順もこれに変える
    #[serde(default)]
    pub order_changed: bool,
    /// 部屋に入る前に、この PC だけで出していた練習日。この部屋にも足すかを、答えるまで聞く
    #[serde(default)]
    pub left_behind: raid_room_core::Schedule,
}

/// 部屋から消した軽減表
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RemovedPlan {
    /// スプレッドシートの中の、プランの ID
    pub id: String,
    /// 最後に同期した中身。シートがこれから変わっていたら（ほかの人が直していたら）、消さない
    pub plan_json: String,
}

impl Room {
    /// 画面に出す名前
    pub fn name(&self) -> &str {
        match self.new_title.as_deref().unwrap_or(&self.title) {
            "" => "名前のない部屋",
            t => t,
        }
    }

    /// アプリの今の、部屋のメンバー
    pub fn members(&self) -> &[raid_room_core::Person] {
        self.edited_people.as_deref().unwrap_or(&self.people)
    }

    pub fn set_members(&mut self, now: Vec<raid_room_core::Person>) {
        self.edited_people = (now != self.people).then_some(now);
    }

    /// 前の版の形で書かれていたら、今の形に直す
    fn migrate(mut self) -> Self {
        let mut now = self.members().to_vec();
        for (id, name) in std::mem::take(&mut self.names) {
            if let Some(p) = now.iter_mut().find(|p| p.id == id) {
                p.name = name;
            }
        }
        // 控えも直す。シートの側だけが今の形になると、アプリの直しが「シートでも直された」ことになる
        self.people = people_from_older(self.people);
        self.set_members(people_from_older(now));
        self
    }

    /// プランのほかに、まだ同期していないものがある
    pub fn unsynced(&self) -> bool {
        let base = self.synced_schedule.as_ref();
        let days = base.map_or(!self.schedule.sessions.is_empty(), |b| *b != self.schedule);
        self.new_title.is_some() || self.order_changed || days || self.edited_people.is_some() || !self.removed.is_empty()
    }
}

impl UiSettings {
    /// 部屋に入ったことを覚える（一覧の先頭に出す）
    pub fn entered(&mut self, room: &str) {
        self.current_room = room.to_string();
        if room != LOCAL_ROOM {
            let rooms = self.rooms.get_or_insert_default();
            rooms.retain(|r| r != room);
            rooms.insert(0, room.to_string());
        }
    }
}

/// 部屋に入っていないとき（と、「自分だけ」のプラン）の部屋の ID
pub const LOCAL_ROOM: &str = "local";

fn room_key(id: &str) -> String {
    let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    format!("rooms/{}.json", if safe.is_empty() { LOCAL_ROOM.to_string() } else { safe })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 前の形の ID は、ログインに使えないので読まない。ログインし直すと Secret も消える
    #[test]
    fn fflogs_id_ignores_the_secret_form() {
        let store = Arc::new(MemoryStore::default());
        store.write(Area::Config, FFLOGS_KEY, b"client_id = \"old\"\nclient_secret = \"s\"").unwrap();
        let storage = Storage::new(store.clone());
        assert_eq!(storage.fflogs_client_id(), None);
        storage.save_fflogs_client_id("new").unwrap();
        assert_eq!(storage.fflogs_client_id().as_deref(), Some("new"));
        assert!(!store.read_text(Area::Config, FFLOGS_KEY).unwrap().contains("client_secret"));
    }

    #[test]
    fn plans_survive_a_round_trip_and_know_their_room() {
        let s = Storage::memory();
        let plan = Plan { title: "1層".into(), ..Default::default() };
        let id = s.new_plan_id(1.0);
        s.save_plan_file(&id, &plan).unwrap();
        assert_ne!(s.new_plan_id(1.0), id, "同じ時刻に作っても、前のプランを上書きしない");
        assert_eq!(s.list_plans()[0].room, LOCAL_ROOM);

        let synced = SyncedState { spreadsheet_id: "sheet".into(), plan_json: plan.to_json() };
        s.save_meta(&id, &PlanMeta { synced: Some(synced), ..Default::default() });
        let list = s.list_plans();
        assert_eq!(list.len(), 1, "付属情報のファイルはプランとして出さない");
        assert_eq!((list[0].title.as_str(), list[0].room.as_str(), list[0].unsynced), ("1層", "sheet", false), "前の形は、同期の記録から");
        s.save_plan_file(&id, &Plan { title: "2層".into(), ..plan.clone() }).unwrap();
        assert!(s.list_plans()[0].unsynced);
        s.save_meta(&id, &PlanMeta { room: Some(LOCAL_ROOM.into()), ..s.load_meta(&id) });
        assert!(s.list_plans()[0].room == LOCAL_ROOM && !s.list_plans()[0].unsynced, "自分だけのプランは同期しない");

        s.save_practice(&id, &[raid_room_core::PracticeDay { report: "a".into(), ..Default::default() }]);
        assert_eq!(s.load_practice(&id).len(), 1);
        s.delete_plan_file(&id);
        assert!(s.list_plans().is_empty());
        assert!(s.load_meta(&id).synced.is_none(), "付属情報も消える");
        assert!(s.load_practice(&id).is_empty(), "練習日の控えも消える");
    }

    #[test]
    fn saving_does_not_overwrite_another_window() {
        let s = Storage::memory();
        let mut plan = Plan::default();
        let mine = s.save_plan_checked("p", &plan, None).unwrap();
        plan.title = "ほかのウィンドウ".into();
        s.save_plan_file("p", &plan).unwrap();
        assert_eq!(s.save_plan_checked("p", &Plan::default(), Some(&mine)), Err(SaveError::ChangedElsewhere));
        assert_eq!(s.load_plan("p").unwrap().title, "ほかのウィンドウ");
    }

    #[test]
    fn an_unreadable_room_is_set_aside() {
        let s = Storage::memory();
        assert!(s.read_room("r").is_none());
        s.store.write(Area::Data, &room_key("r"), b"{ broken").unwrap();
        s.save_room("r", &s.load_room("r")).unwrap();
        assert_eq!(s.store.read_text(Area::Data, "rooms/r.json.unreadable").as_deref(), Some("{ broken"));
    }

    #[test]
    fn plans_of_a_room_are_in_the_chosen_order_then_as_made() {
        let e = |id: &str, room: &str| PlanEntry {
            id: id.into(),
            title: id.into(),
            modified_ms: 0,
            room: room.into(),
            sheet_plan: None,
            unsynced: false,
        };
        let list = [e("plan-20-10", "x"), e("plan-9", "x"), e("plan-1", "local"), e("plan-20-2", "x")];
        let ids = |order: &[String]| plans_in(&list, "x", order).iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&[]), ["plan-9", "plan-20-2", "plan-20-10"]);
        assert_eq!(ids(&["plan-20-10".into(), "plan-gone".into()]), ["plan-20-10", "plan-9", "plan-20-2"]);
    }

    /// 同じ部屋に入り直したら、いちばん上に1つだけ。部屋を出ても忘れない
    #[test]
    fn rooms_are_remembered_newest_first() {
        let mut ui = UiSettings::default();
        for r in ["a", "b", "a", LOCAL_ROOM] {
            ui.entered(r);
        }
        assert_eq!((ui.rooms, ui.current_room.as_str()), (Some(vec!["a".to_string(), "b".into()]), LOCAL_ROOM));
    }

    /// なくした設定（HP の判定の切り替え）が残った控えも、ほかの設定を失わずに読める
    #[test]
    fn a_removed_setting_does_not_reset_the_others() {
        let ui: UiSettings = serde_json::from_str(r#"{"dark":false,"show_hp":false,"fit_all":true}"#).unwrap();
        assert!(!ui.dark && ui.fit_all);
    }

    #[test]
    fn a_room_knows_what_is_not_synced_yet() {
        let mut room = Room { title: "固定A".into(), ..Default::default() };
        assert!(!room.unsynced() && room.name() == "固定A");
        room.new_title = Some("火曜固定".into());
        assert!(room.unsynced() && room.name() == "火曜固定");
        room = Room::default();
        room.schedule.add("2030-01-08", "21:00", "", "t");
        assert!(room.unsynced() && !room.name().is_empty());
        room.synced_schedule = Some(room.schedule.clone());
        assert!(!room.unsynced());
    }

    /// 前の版で名前を直したまま同期していない部屋も、直した名前で開く
    #[test]
    fn names_edited_in_the_former_version_are_kept() {
        let s = Storage::memory();
        let old = r#"{"title":"固定A","people":[{"id":"u1","name":"MT","job":"ナイト"},{"id":"u2","name":"ST"}],"names":{"u1":"タンク","gone":"x"},"left":["u2"]}"#;
        s.store.write(Area::Data, &room_key("r"), old.as_bytes()).unwrap();
        let room = s.load_room("r");
        let names = |l: &[raid_room_core::Person]| l.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!((names(room.members()), names(&room.people)), (vec!["タンク".into(), "ST".into()], vec!["MT".into(), "ST".into()]));
        assert!(room.unsynced());
        s.save_room("r", &room).unwrap();
        assert!(s.read_room("r").unwrap() == room);
        let mut back = room;
        back.set_members(back.people.clone());
        assert!(!back.unsynced(), "元の名前に直したら、同期するものはない");
    }

    /// 前の版の「決めていない」の書き方は、開いたときに今の形になる。直していなければ、同期するものは増えない
    #[test]
    fn undecided_jobs_of_the_former_version_become_empty() {
        let s = Storage::memory();
        let old = r#"{"people":[{"id":"u1","name":"あ","job":"タンク（未定）"},{"id":"u2","name":"MT","job":"空き"},{"id":"u3","name":"ST","job":"ナイト"}]}"#;
        s.store.write(Area::Data, &room_key("r"), old.as_bytes()).unwrap();
        let mut room = s.load_room("r");
        let show = |l: &[raid_room_core::Person]| l.iter().map(|p| format!("{} {}", p.name, p.job)).collect::<Vec<_>>();
        assert_eq!(show(room.members()), ["あ ", "ST ナイト"]);
        assert!(!room.unsynced());
        // 同期の前に選んだジョブは、アプリの直しとして残る（控えも今の形なので、シートと食い違わない）
        let mut now = room.members().to_vec();
        now[0].toggle_job("戦士");
        room.set_members(now);
        assert_eq!(
            (show(&room.people), show(room.members())),
            (vec!["あ ".into(), "ST ナイト".into()], vec!["あ 戦士".into(), "ST ナイト".into()])
        );
    }

    #[test]
    fn writes_from_another_window_are_detected() {
        assert!(!changed_elsewhere(Some("a"), Some("a")), "自分が書いたままなら保存してよい");
        assert!(changed_elsewhere(Some("a"), Some("b")), "ほかが書いた");
        assert!(!changed_elsewhere(None, Some("b")), "まだ読んでいない（新しいプラン）");
        assert!(!changed_elsewhere(Some("a"), None), "ファイルが消えた（書き直してよい）");
    }
}
