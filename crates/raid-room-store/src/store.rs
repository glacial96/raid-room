//! 保存の約束（キーと中身の読み書き）。
//!
//! 保存するもの（プラン・画面の設定・認証の情報）は、ファイルの場所ではなく「領域」と「キー」で指す。
//! デスクトップはファイル（`FileStore`）、Web はブラウザの保存領域（まだない。docs/specs/web.md）に差し替える。

use std::collections::HashMap;
#[cfg(feature = "desktop")]
use std::path::PathBuf;
use std::sync::Mutex;

/// 保存する領域
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Area {
    /// 設定（画面の設定、認証の情報、スキル定義の上書き）。Windows では %APPDATA%
    Config,
    /// データ（プラン、キャッシュ）。Windows では %LOCALAPPDATA%
    Data,
}

/// 一覧の1件
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// フォルダからの相対のキー（例: "plans/plan-1.json"）
    pub key: String,
    /// 最後に書いた時刻（UNIX 時間のミリ秒。わからなければ 0）
    pub modified_ms: u64,
}

pub trait Store: Send + Sync {
    fn read(&self, area: Area, key: &str) -> Option<Vec<u8>>;
    /// 書き込む。途中で止まっても前の中身が壊れないようにする
    fn write(&self, area: Area, key: &str, data: &[u8]) -> Result<(), String>;
    fn delete(&self, area: Area, key: &str);
    /// `dir` の直下のキー
    fn list(&self, area: Area, dir: &str) -> Vec<Entry>;

    fn read_text(&self, area: Area, key: &str) -> Option<String> {
        self.read(area, key).map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    fn exists(&self, area: Area, key: &str) -> bool {
        self.read(area, key).is_some()
    }
}

// ─── デスクトップ: ファイル ───

#[cfg(feature = "desktop")]
pub struct FileStore {
    pub config: PathBuf,
    pub data: PathBuf,
}

#[cfg(feature = "desktop")]
impl FileStore {
    fn path(&self, area: Area, key: &str) -> PathBuf {
        match area {
            Area::Config => self.config.join(key),
            Area::Data => self.data.join(key),
        }
    }
}

#[cfg(feature = "desktop")]
impl Store for FileStore {
    fn read(&self, area: Area, key: &str) -> Option<Vec<u8>> {
        std::fs::read(self.path(area, key)).ok()
    }

    fn write(&self, area: Area, key: &str, data: &[u8]) -> Result<(), String> {
        let path = self.path(area, key);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れませんでした: {e}", dir.display()))?;
        }
        let mut tmp = path.clone().into_os_string();
        tmp.push(".tmp");
        std::fs::write(&tmp, data)
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("{} に保存できませんでした: {e}", path.display()))
    }

    fn delete(&self, area: Area, key: &str) {
        let _ = std::fs::remove_file(self.path(area, key));
    }

    fn list(&self, area: Area, dir: &str) -> Vec<Entry> {
        let Ok(rd) = std::fs::read_dir(self.path(area, dir)) else { return Vec::new() };
        rd.flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| {
                let modified_ms = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                Entry { key: format!("{dir}/{}", e.file_name().to_string_lossy()), modified_ms }
            })
            .collect()
    }
}

// ─── メモリ（テスト用。Web 版の見本にもなる） ───

type Items = HashMap<(Area, String), (Vec<u8>, u64)>;

#[derive(Default)]
pub struct MemoryStore {
    /// (場所, キー) → (中身, 更新した時刻)
    items: Mutex<Items>,
    clock: Mutex<u64>,
}

impl Store for MemoryStore {
    fn read(&self, area: Area, key: &str) -> Option<Vec<u8>> {
        self.items.lock().expect("store").get(&(area, key.to_string())).map(|(d, _)| d.clone())
    }

    fn write(&self, area: Area, key: &str, data: &[u8]) -> Result<(), String> {
        let mut clock = self.clock.lock().expect("clock");
        *clock += 1;
        self.items.lock().expect("store").insert((area, key.to_string()), (data.to_vec(), *clock));
        Ok(())
    }

    fn delete(&self, area: Area, key: &str) {
        self.items.lock().expect("store").remove(&(area, key.to_string()));
    }

    fn list(&self, area: Area, dir: &str) -> Vec<Entry> {
        let prefix = format!("{dir}/");
        self.items
            .lock()
            .expect("store")
            .iter()
            .filter(|((a, k), _)| *a == area && k.strip_prefix(&prefix).is_some_and(|rest| !rest.contains('/')))
            .map(|((_, k), (_, m))| Entry { key: k.clone(), modified_ms: *m })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exercise(s: &dyn Store) {
        assert!(s.read(Area::Data, "plans/a.json").is_none());
        s.write(Area::Data, "plans/a.json", b"one").unwrap();
        s.write(Area::Data, "plans/b.json", b"two").unwrap();
        s.write(Area::Config, "plans/c.json", b"other area").unwrap();
        assert_eq!(s.read_text(Area::Data, "plans/a.json").as_deref(), Some("one"));
        let mut keys: Vec<String> = s.list(Area::Data, "plans").into_iter().map(|e| e.key).collect();
        keys.sort();
        assert_eq!(keys, vec!["plans/a.json", "plans/b.json"]);
        s.write(Area::Data, "plans/a.json", b"three").unwrap();
        assert_eq!(s.read_text(Area::Data, "plans/a.json").as_deref(), Some("three"));
        s.delete(Area::Data, "plans/a.json");
        assert!(!s.exists(Area::Data, "plans/a.json"));
        assert_eq!(s.list(Area::Data, "plans").len(), 1);
    }

    #[test]
    fn memory_store() {
        exercise(&MemoryStore::default());
    }

    #[test]
    fn file_store() {
        let root = std::env::temp_dir().join(format!("raid-room-store-test-{}", std::process::id()));
        let s = FileStore { config: root.join("config"), data: root.join("data") };
        exercise(&s);
        let _ = std::fs::remove_dir_all(root);
    }
}
