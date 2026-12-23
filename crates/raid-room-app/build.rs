//! Google でログインするための OAuth クライアント（デスクトップ型）を、ビルドのときにアプリへ入れる。
//!
//! Google Cloud からダウンロードした JSON（`client_secret_….json`）を、名前を変えずにリポジトリの
//! いちばん上のフォルダに置いておけば、ビルドのたびに読み込む（`google_client.json` という名前でもよい）。
//! どちらのファイル名も .gitignore に入っているので、コミットはされない。
//! 環境変数 RAID_ROOM_GOOGLE_CLIENT_ID / RAID_ROOM_GOOGLE_CLIENT_SECRET があれば、そちらを優先する。
//!
//! FF Logs のログイン用のクライアント ID（Public Client）も同じように入れる:
//! リポジトリのいちばん上の `fflogs_client_id.txt` に ID だけを書くか、環境変数 RAID_ROOM_FFLOGS_CLIENT_ID。

use std::path::{Path, PathBuf};

fn main() {
    fflogs_client(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").as_path());
    println!("cargo:rerun-if-env-changed=RAID_ROOM_GOOGLE_CLIENT_ID");
    println!("cargo:rerun-if-env-changed=RAID_ROOM_GOOGLE_CLIENT_SECRET");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // ファイルを置いた・消したときにも読み直す
    println!("cargo:rerun-if-changed={}", root.display());
    let Some(file) = find_client_file(&root) else { return };
    println!("cargo:rerun-if-changed={}", file.display());
    if std::env::var_os("RAID_ROOM_GOOGLE_CLIENT_ID").is_some() {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        println!("cargo:warning={} を JSON として読めませんでした", file.display());
        return;
    };
    // デスクトップ型は "installed"、ほかの型だとログインできないので知らせる
    let Some(c) = json.get("installed") else {
        println!("cargo:warning={} はデスクトップアプリ用の OAuth クライアントではありません（種類「デスクトップ アプリ」で作ってください）", file.display());
        return;
    };
    let get = |k: &str| c.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    println!("cargo:rustc-env=RAID_ROOM_GOOGLE_CLIENT_ID={}", get("client_id"));
    println!("cargo:rustc-env=RAID_ROOM_GOOGLE_CLIENT_SECRET={}", get("client_secret"));
}

/// FF Logs のログイン用のクライアント ID（シークレットのない Public Client なので、ID だけ）
fn fflogs_client(root: &Path) {
    println!("cargo:rerun-if-env-changed=RAID_ROOM_FFLOGS_CLIENT_ID");
    let file = root.join("fflogs_client_id.txt");
    println!("cargo:rerun-if-changed={}", file.display());
    if std::env::var_os("RAID_ROOM_FFLOGS_CLIENT_ID").is_some() {
        return;
    }
    if let Ok(id) = std::fs::read_to_string(&file) {
        let id = id.trim();
        if !id.is_empty() {
            println!("cargo:rustc-env=RAID_ROOM_FFLOGS_CLIENT_ID={id}");
        }
    }
}

fn find_client_file(root: &Path) -> Option<PathBuf> {
    let named = root.join("google_client.json");
    if named.is_file() {
        return Some(named);
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            name.starts_with("client_secret") && name.ends_with(".json")
        })
        .collect();
    found.sort();
    found.pop()
}
