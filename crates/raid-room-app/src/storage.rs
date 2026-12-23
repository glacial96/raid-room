//! ローカル保存（キャッシュ）とスキル定義の読み込み。
//!
//! 保存は [`Store`]（領域とキー）を通す。デスクトップはファイル（[`FileStore`]）で、
//! Web 版はブラウザの保存領域に差し替える（docs/web.md）。キーはファイルの置き場所（設定フォルダからの相対パス）と同じ。
//!
//! ファイルの場所（`PathBuf`）を返す関数は、デスクトップでしか意味のないもの（アイコンの画像、Google のトークン）だけ。

use std::path::PathBuf;
use std::sync::OnceLock;

use raid_room_core::{Plan, SkillBook, SkillLibrary};

use crate::store::{Area, FileStore, Store};

mod google;
pub use google::{GoogleAuth, pick as google_auth};

/// 設定・データのフォルダの名前。Windows・macOS は製品名どおり、Linux は小文字とハイフン（各 OS の慣習）
#[cfg(any(target_os = "windows", target_os = "macos"))]
const APP_DIR: &str = "RaidRoom";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const APP_DIR: &str = "raid-room";
const SAMPLE_PLAN: &str = include_str!("../data/sample_plan.json");

pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
}

pub fn cache_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
}

/// 保存先
fn store() -> &'static dyn Store {
    static STORE: OnceLock<FileStore> = OnceLock::new();
    STORE.get_or_init(|| FileStore { config: config_dir(), data: cache_dir() })
}

/// 同梱のスキル定義（パッチごと）に、設定フォルダの skills.toml があればスキル1つずつ重ねる。
/// 戻り値の文字列は知らせること（上書きした・読めなかったスキルがある）
pub fn load_skills() -> (SkillLibrary, Option<String>) {
    let lib = SkillLibrary::bundled();
    let (lib, mut msg) = match store().read_text(Area::Config, "skills.toml") {
        Some(src) => match SkillBook::from_toml(&src) {
            Ok(over) => {
                let (lib, m) = lib.with_override(over);
                (lib, Some(m))
            }
            Err(e) => (lib, Some(format!("{e}（設定フォルダの skills.toml は使いません）"))),
        },
        None => (lib, None),
    };
    let skipped: Vec<String> = lib.books().iter().flat_map(|b| b.skipped.iter().map(move |s| format!("{} {s}", b.game_version))).collect();
    if !skipped.is_empty() {
        let m = format!("読めなかったスキル定義 {}件（{}）", skipped.len(), skipped.join("、"));
        msg = Some(match msg {
            Some(x) => format!("{x}。{m}"),
            None => m,
        });
    }
    (lib, msg)
}

pub fn sample_plan() -> Plan {
    let mut plan = Plan::from_json(SAMPLE_PLAN).expect("同梱サンプルが壊れています");
    plan.sort();
    plan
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

/// プラン一覧の1件
#[derive(Clone, Debug)]
pub struct PlanEntry {
    pub id: String,
    pub title: String,
    /// 最後に保存した時刻（UNIX 時間のミリ秒。わからなければ 0）
    pub modified_ms: u64,
    /// 部屋の ID（つないだスプレッドシートの ID。つないでいなければ `LOCAL_ROOM`）
    pub room: String,
    /// 部屋の名前（画面に出すもの）
    pub room_title: String,
}

/// プランの一覧を部屋ごとに分ける。今の部屋を先に、ほかは新しく更新した順（一覧の並びのまま）
pub fn group_by_room<'a>(list: &'a [PlanEntry], current_room: &str) -> Vec<(&'a str, Vec<&'a PlanEntry>)> {
    let mut groups: Vec<(&str, &str, Vec<&PlanEntry>)> = Vec::new();
    for p in list {
        match groups.iter_mut().find(|g| g.0 == p.room) {
            Some(g) => g.2.push(p),
            None => groups.push((&p.room, &p.room_title, vec![p])),
        }
    }
    groups.sort_by_key(|g| g.0 != current_room);
    groups.into_iter().map(|(_, title, plans)| (title, plans)).collect()
}

/// 部屋の名前。つないでいなければ「この PC」、まだ名前を知らなければ「スプレッドシート」
pub fn room_display_title(id: &str, title: &str) -> String {
    if id == LOCAL_ROOM {
        "この PC".into()
    } else if title.is_empty() {
        "スプレッドシート".into()
    } else {
        title.into()
    }
}

/// 保存してあるプランの一覧（新しく更新した順）
pub fn list_plans() -> Vec<PlanEntry> {
    let mut room_titles: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut out: Vec<PlanEntry> = store()
        .list(Area::Data, "plans")
        .into_iter()
        .filter_map(|e| {
            let name = e.key.strip_prefix("plans/")?;
            let id = name.strip_suffix(".json").filter(|s| !s.ends_with(".meta"))?.to_string();
            let text = store().read_text(Area::Data, &e.key)?;
            let title = match Plan::from_json(&text) {
                Ok(p) => p.title,
                // 新しい版のアプリで保存されたプランは、一覧には出す（開くと理由を知らせる）
                Err(_) => {
                    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
                    if raid_room_core::format_version_of(&v) <= raid_room_core::FORMAT_VERSION {
                        return None;
                    }
                    format!("{}（新しい版のアプリが必要）", v["title"].as_str().unwrap_or("プラン"))
                }
            };
            let room = plan_room(&id);
            let room_title = room_titles.entry(room.clone()).or_insert_with(|| room_display_title(&room, &load_room(&room).title)).clone();
            Some(PlanEntry { id, title, modified_ms: e.modified_ms, room, room_title })
        })
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.modified_ms));
    out
}

pub fn load_plan_file(id: &str) -> Option<Plan> {
    load_plan(id).ok()
}

/// プランを読む（読めなければ理由）
pub fn load_plan(id: &str) -> Result<Plan, String> {
    let text = store().read_text(Area::Data, &plan_key(id)).ok_or("プランが見つかりません")?;
    let mut plan = Plan::from_json(&text).map_err(|e| e.to_string())?;
    plan.sort();
    Ok(plan)
}

pub fn save_plan_file(id: &str, plan: &Plan) -> Result<(), String> {
    store().write(Area::Data, &plan_key(id), plan.to_json().as_bytes())
}

/// 保存してあるプランのファイルの中身（ほかのウィンドウが書いたかを見分ける）
pub fn plan_file_text(id: &str) -> Option<String> {
    store().read_text(Area::Data, &plan_key(id))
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

/// プランを保存する。ほかのウィンドウが先に書いていたら、上書きせずに `ChangedElsewhere`。
/// 戻り値は書いた中身（次の保存の `expected` にする）
pub fn save_plan_checked(id: &str, plan: &Plan, expected: Option<&str>) -> Result<String, SaveError> {
    if changed_elsewhere(expected, plan_file_text(id).as_deref()) {
        return Err(SaveError::ChangedElsewhere);
    }
    let text = plan.to_json();
    store().write(Area::Data, &plan_key(id), text.as_bytes()).map_err(SaveError::Io)?;
    Ok(text)
}

pub fn delete_plan_file(id: &str) {
    store().delete(Area::Data, &plan_key(id));
    store().delete(Area::Data, &meta_key(id));
}

/// 新しいプランの ID（作った時刻から）
pub fn new_plan_id() -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    // 同じミリ秒に作っても既存のプランを上書きしないよう、空いている番号を探す
    (0..)
        .map(|n| if n == 0 { format!("plan-{ms}") } else { format!("plan-{ms}-{n}") })
        .find(|id| !store().exists(Area::Data, &plan_key(id)))
        .unwrap_or_else(|| format!("plan-{ms}"))
}

/// プランごとの、このパソコンだけの付属情報
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlanMeta {
    /// 同期するスプレッドシートの URL
    pub sheet_url: String,
    /// 最後に同期した状態
    pub synced: Option<SyncedState>,
    /// スプレッドシートの中の、このプランの ID（1つのシートに複数のプランを入れられる）
    pub sheet_plan: Option<String>,
    /// 時間軸に出さないメンバーの ID（自分の担当だけ見たいときなど）
    pub hidden_members: Vec<String>,
}

/// プランの部屋の ID（付属情報の同期の記録から。プランは読み直さない）
fn plan_room(id: &str) -> String {
    store()
        .read_text(Area::Data, &meta_key(id))
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v["synced"]["spreadsheet_id"].as_str().map(str::to_string))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| LOCAL_ROOM.to_string())
}

/// 付属情報を読む。同期の記録のプランは、今の保存形式に読み直しておく
/// （保存形式の版を上げたあと、古い版のまま比べると、何も変えていなくても「変更あり」と出てしまう）
pub fn load_meta(id: &str) -> PlanMeta {
    let mut meta: PlanMeta =
        store().read_text(Area::Data, &meta_key(id)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if let Some(s) = meta.synced.as_mut()
        && let Ok(p) = Plan::from_json(&s.plan_json)
    {
        s.plan_json = p.to_json();
    }
    meta
}

pub fn save_meta(id: &str, meta: &PlanMeta) {
    if let Ok(json) = serde_json::to_string(meta) {
        let _ = store().write(Area::Data, &meta_key(id), json.as_bytes());
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FflogsConfig {
    client_id: String,
    client_secret: String,
}

const FFLOGS_KEY: &str = "fflogs.toml";

/// FF Logs の認証情報。環境変数 → 設定フォルダの fflogs.toml の順に探す。
pub fn fflogs_credentials() -> Option<(String, String)> {
    if let (Ok(id), Ok(secret)) = (std::env::var("FFLOGS_CLIENT_ID"), std::env::var("FFLOGS_CLIENT_SECRET")) {
        return Some((id, secret));
    }
    let src = store().read_text(Area::Config, FFLOGS_KEY)?;
    let cfg: FflogsConfig = toml::from_str(&src).ok()?;
    Some((cfg.client_id, cfg.client_secret))
}

/// FF Logs へのログイン（アプリに FF Logs のクライアント ID が入っているときだけ）。
/// ログインの状態はアプリ全体で1つ
pub fn fflogs_login() -> Option<std::sync::Arc<raid_room_fflogs::login::UserLogin>> {
    static LOGIN: OnceLock<Option<std::sync::Arc<raid_room_fflogs::login::UserLogin>>> = OnceLock::new();
    LOGIN
        .get_or_init(|| {
            let id = option_env!("RAID_ROOM_FFLOGS_CLIENT_ID").filter(|s| !s.trim().is_empty())?;
            Some(std::sync::Arc::new(raid_room_fflogs::login::UserLogin::new(id.trim(), config_dir().join("fflogs_token.json"), http())))
        })
        .clone()
}

/// FF Logs の認証情報を設定フォルダの fflogs.toml に保存する（アプリの画面から入力したもの）。
pub fn save_fflogs_credentials(client_id: &str, client_secret: &str) -> Result<(), String> {
    let cfg = FflogsConfig { client_id: client_id.to_string(), client_secret: client_secret.to_string() };
    let text = toml::to_string(&cfg).map_err(|e| e.to_string())?;
    store().write(Area::Config, FFLOGS_KEY, text.as_bytes())
}

/// 保存した FF Logs の認証情報を消す。
pub fn delete_fflogs_credentials() {
    store().delete(Area::Config, FFLOGS_KEY);
}

/// スキルアイコンのキャッシュ先（GPUI がファイルから画像を読むので、デスクトップではファイルの場所を使う）。
pub fn icon_path(file: &str) -> PathBuf {
    cache_dir().join("icons").join(file)
}

/// 画面の設定（テーマ・表示モード）。
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub dark: bool,
    /// スキルをアイコンのみで表示
    pub icon_only: bool,
    pub mit_only: bool,
    /// 圧縮表示（列をスキル専用にせず、その時々で使うスキルだけ詰めて並べる）
    pub compact: bool,
    /// 最後に開いていたプランの ID
    pub current_plan: String,
    /// 全員を1画面に（圧縮表示＋アイコンのみ）
    pub fit_all: bool,
    /// 表の中にコメントの本文を出す
    pub show_notes: bool,
    /// HP の判定（倒れる見込み）を出す。見たい場面・人が限られるので、初めは出さない
    pub show_hp: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self { dark: true, icon_only: true, mit_only: false, compact: false, current_plan: String::new(), fit_all: false, show_notes: true, show_hp: false }
    }
}

const UI_KEY: &str = "ui.json";

pub fn load_ui_settings() -> UiSettings {
    store().read_text(Area::Config, UI_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_ui_settings(s: &UiSettings) {
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = store().write(Area::Config, UI_KEY, json.as_bytes());
    }
}

/// 通信の送り方（デスクトップ版。アプリ全体で1つを使い回す）。Web 版では fetch のものに差し替える（docs/web.md）
pub fn http() -> raid_room_net::SharedHttp {
    static HTTP: std::sync::OnceLock<raid_room_net::SharedHttp> = std::sync::OnceLock::new();
    HTTP.get_or_init(raid_room_net::NativeHttp::shared).clone()
}

/// スキルアイコンの画像を保存する
pub fn save_icon(file: &str, bytes: &[u8]) -> std::io::Result<()> {
    let dest = icon_path(file);
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = dest.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dest)
}

/// 最後に同期した時点のプラン（スプレッドシートごと）。次の同期で、アプリで直したところを見分ける控え（docs/sheet-sync.md の 5.3）
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SyncedState {
    pub spreadsheet_id: String,
    pub plan_json: String,
}

/// でたらめな短い文字列（英小文字と数字）。ID がほかの PC とぶつからないようにするのに使う
pub fn random_token(len: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut out = String::new();
    while out.len() < len {
        // 起動ごとに種が変わるハッシュ（RandomState）に、時刻と通し番号を混ぜる
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_u64(COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let mut v = h.finish();
        while v > 0 && out.len() < len {
            out.push(char::from_digit((v % 36) as u32, 36).unwrap_or('0'));
            v /= 36;
        }
    }
    out
}

/// 今の時刻（UNIX 秒）。同期中の印の期限に使う
pub fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// 今日の日付（この PC の地域の日付。"2027-01-08"）。日程の「次の練習日」に使う（core は時計を読まないので、ここで決めて渡す）
pub fn today() -> String {
    let d = jiff::ZonedDateTime::now().date();
    raid_room_core::schedule::format_date(i32::from(d.year()), d.month() as u32, d.day() as u32)
}

// ─── 部屋（docs/schedule.md） ───

/// 部屋の、この PC の控え。部屋 ＝ スプレッドシート。シートとつないでいないプランは「この PC」の部屋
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
}

/// シートとつないでいないプランの部屋の ID
pub const LOCAL_ROOM: &str = "local";

fn room_key(id: &str) -> String {
    let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    format!("rooms/{}.json", if safe.is_empty() { LOCAL_ROOM.to_string() } else { safe })
}

pub fn load_room(id: &str) -> Room {
    store().read_text(Area::Data, &room_key(id)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_room(id: &str, room: &Room) {
    if let Ok(json) = serde_json::to_string_pretty(room) {
        let _ = store().write(Area::Data, &room_key(id), json.as_bytes());
    }
}



#[cfg(test)]
mod tests {
    use super::{changed_elsewhere, group_by_room, PlanEntry};

    #[test]
    fn plans_are_grouped_by_room_with_the_current_room_first() {
        let e = |id: &str, room: &str| PlanEntry { id: id.into(), title: id.into(), modified_ms: 0, room: room.into(), room_title: format!("R{room}") };
        let list = [e("a", "x"), e("b", "local"), e("c", "x"), e("d", "y")];
        let g = group_by_room(&list, "local");
        let ids: Vec<(&str, Vec<&str>)> = g.iter().map(|(t, ps)| (*t, ps.iter().map(|p| p.id.as_str()).collect())).collect();
        assert_eq!(ids, [("Rlocal", vec!["b"]), ("Rx", vec!["a", "c"]), ("Ry", vec!["d"])]);
    }

    #[test]
    fn writes_from_another_window_are_detected() {
        assert!(!changed_elsewhere(Some("a"), Some("a")), "自分が書いたままなら保存してよい");
        assert!(changed_elsewhere(Some("a"), Some("b")), "ほかが書いた");
        assert!(!changed_elsewhere(None, Some("b")), "まだ読んでいない（新しいプラン）");
        assert!(!changed_elsewhere(Some("a"), None), "ファイルが消えた（書き直してよい）");
    }
}
