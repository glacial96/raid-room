//! ログイン用のクライアントを、ビルドのときにアプリへ入れる。
//!
//! 置き場所は、リポジトリ直下の `secrets/`（中身は .gitignore に入っているので、コミットされない）:
//! - `client_secret_….json`（Google Cloud からダウンロードしたまま。`google_client.json` でもよい）
//! - `fflogs_client_id.txt`（FF Logs の Public Client の ID だけ）
//!
//! 前からの置き場所（リポジトリ直下）にあるものも読む。
//! 環境変数 RAID_ROOM_GOOGLE_CLIENT_ID / RAID_ROOM_GOOGLE_CLIENT_SECRET / RAID_ROOM_FFLOGS_CLIENT_ID があれば、そちらを優先する。
//!
//! `rerun-if-changed` には、ないファイルとリポジトリ直下のフォルダを書かない
//! （cargo が target/ まで見て、毎回アプリをコンパイルし直してしまう）。

use std::path::{Path, PathBuf};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dirs = [root.join("secrets"), root];
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", dirs[0].display());
    fflogs_client(&dirs);
    println!("cargo:rerun-if-env-changed=RAID_ROOM_GOOGLE_CLIENT_ID");
    println!("cargo:rerun-if-env-changed=RAID_ROOM_GOOGLE_CLIENT_SECRET");
    let Some(file) = dirs.iter().find_map(|d| find_client_file(d)) else { return };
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
        println!(
            "cargo:warning={} はデスクトップアプリ用の OAuth クライアントではありません（種類「デスクトップ アプリ」で作ってください）",
            file.display()
        );
        return;
    };
    let get = |k: &str| c.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    println!("cargo:rustc-env=RAID_ROOM_GOOGLE_CLIENT_ID={}", get("client_id"));
    println!("cargo:rustc-env=RAID_ROOM_GOOGLE_CLIENT_SECRET={}", get("client_secret"));
}

/// FF Logs のログイン用のクライアント ID（シークレットのない Public Client なので、ID だけ）
fn fflogs_client(dirs: &[PathBuf]) {
    println!("cargo:rerun-if-env-changed=RAID_ROOM_FFLOGS_CLIENT_ID");
    let Some(file) = dirs.iter().map(|d| d.join("fflogs_client_id.txt")).find(|f| f.is_file()) else { return };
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
