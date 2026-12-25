//! OS と外の世界に触れるところ。ファイルの場所・通信・時計・乱数・ログインは、すべてここを通す。
//!
//! 画面（`view`）はここの関数だけを使う（`cargo xtask lint` が確かめる）。Web 版では、このモジュールを差し替える（docs/specs/web.md）。
//! 何をどの形で保存するかは `raid-room-store` が決める。

use std::path::PathBuf;
use std::sync::Arc;

use raid_room_store::{FileStore, Storage};

pub mod google;
pub mod update;

/// 設定・データのフォルダの名前。Windows・macOS は製品名どおり、Linux は小文字とハイフン（各 OS の慣習）
#[cfg(any(target_os = "windows", target_os = "macos"))]
const APP_DIR: &str = "RaidRoom";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const APP_DIR: &str = "raid-room";

fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
}

fn cache_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
}

/// この PC の保存先
pub fn storage() -> Storage {
    Storage::new(Arc::new(FileStore { config: config_dir(), data: cache_dir() }))
}

/// 環境変数で渡された FF Logs の認証情報（開発用）
pub fn fflogs_env_credentials() -> Option<(String, String)> {
    Some((std::env::var("FFLOGS_CLIENT_ID").ok()?, std::env::var("FFLOGS_CLIENT_SECRET").ok()?))
}

/// スキルアイコンのキャッシュ先（GPUI がファイルから画像を読むので、デスクトップではファイルの場所を使う）。
pub fn icon_path(file: &str) -> PathBuf {
    cache_dir().join("icons").join(file)
}

/// ログインを待つのをやめる印
pub use raid_room_net::loopback::Cancel as LoginCancel;

/// 自分で作った Public Client の ID での、FF Logs へのログイン。前にログインしていれば、その続き
pub fn fflogs_login(client_id: &str) -> Arc<raid_room_fflogs::login::UserLogin> {
    Arc::new(raid_room_fflogs::login::UserLogin::new(client_id, config_dir().join("fflogs_token.json"), http()))
}

/// 通信の送り方（デスクトップ版。アプリ全体で1つを使い回す）。Web 版では fetch のものに差し替える（docs/specs/web.md）
pub fn http() -> raid_room_net::SharedHttp {
    static HTTP: std::sync::OnceLock<raid_room_net::SharedHttp> = std::sync::OnceLock::new();
    HTTP.get_or_init(raid_room_net::NativeHttp::shared).clone()
}

/// スキルアイコンを取ってきて保存する。取れたファイル名を返す（ブロッキング。裏のスレッドで呼ぶ）
pub fn fetch_icons(files: &[String]) -> Vec<String> {
    // 8並列で取得（送り方はブロッキングなので、スレッドを分けて待つ）
    let chunk = files.len().div_ceil(8).max(1);
    let http = http();
    let fetch =
        |f: &String| futures_lite::future::block_on(raid_room_fflogs::fetch_icon(&http, f)).is_ok_and(|bytes| save_icon(f, &bytes).is_ok());
    std::thread::scope(|sc| {
        let handles: Vec<_> =
            files.chunks(chunk).map(|part| sc.spawn(move || part.iter().filter(|f| fetch(f)).cloned().collect::<Vec<_>>())).collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// exe に入れてある、使っている部品のライセンスをファイルに書き出し、その場所を返す（文字のファイルを開くアプリで見せる）
pub fn write_licenses() -> std::io::Result<PathBuf> {
    let path = cache_dir().join("third-party-licenses.txt");
    std::fs::create_dir_all(cache_dir())?;
    std::fs::write(&path, include_str!("../../assets/third-party-licenses.txt"))?;
    Ok(path)
}

/// コメントの書き手の名前
pub fn author() -> String {
    std::env::var("RAID_ROOM_AUTHOR").unwrap_or_else(|_| "自分".into())
}

/// スキルアイコンの画像を保存する
fn save_icon(file: &str, bytes: &[u8]) -> std::io::Result<()> {
    let dest = icon_path(file);
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = dest.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dest)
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

/// 今の時刻（UNIX 秒）。プランの ID と、同期中の印の期限に使う
pub fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// UNIX ミリ秒の、この PC の地域での月日（"1/8"）。年は、いつの練習か分かるところでしか使わないので出さない
pub fn month_day(ms: f64) -> String {
    jiff::Timestamp::from_millisecond(ms as i64).map_or(String::new(), |t| {
        let d = t.to_zoned_datetime(jiff::tz::TimeZone::system()).date();
        format!("{}/{}", d.month(), d.day())
    })
}

/// 今日の日付（この PC の地域の日付。"2027-01-08"）。日程の「次の練習日」に使う（core は時計を読まないので、ここで決めて渡す）
pub fn today() -> String {
    let d = jiff::ZonedDateTime::now().date();
    raid_room_core::schedule::format_date(i32::from(d.year()), d.month() as u32, d.day() as u32)
}
