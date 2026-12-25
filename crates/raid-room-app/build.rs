//! アイコンとログイン用のクライアントを、ビルドのときにアプリへ入れる。
//!
//! アイコンは `assets/icon.ico`（Windows だけ。絵は `assets/icon.svg`、作り直すのは `tools/make-icon.sh`）。
//!
//! ログイン用のクライアントの置き場所は、リポジトリ直下の `secrets/`（中身は .gitignore に入っているので、コミットされない）:
//! - `client_secret_….json`（Google Cloud からダウンロードしたまま。`google_client.json` でもよい）
//!
//! 前からの置き場所（リポジトリ直下）にあるものも読む。
//! 環境変数 RAID_ROOM_GOOGLE_CLIENT_ID / RAID_ROOM_GOOGLE_CLIENT_SECRET があれば、そちらを優先する。
//!
//! `rerun-if-changed` には、ないファイルとリポジトリ直下のフォルダを書かない
//! （cargo が target/ まで見て、毎回アプリをコンパイルし直してしまう）。

use std::path::{Path, PathBuf};

fn main() {
    embed_icon();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dirs = [root.join("secrets"), root];
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", dirs[0].display());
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

/// 番号 1 のアイコンは、exe の絵になり、GPUI がウィンドウとタスクバーにも使う
fn embed_icon() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/app.rc", embed_resource::NONE).manifest_required().unwrap();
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
