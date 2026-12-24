//! FF Logs のレポートからプランJSONを作るコマンド。
//!
//! 使い方: fflogs-import <レポートURL> [出力先.json] [--anonymize] [--casts]
//! 認証情報は環境変数 FFLOGS_CLIENT_ID / FFLOGS_CLIENT_SECRET から読む。

use raid_room_core::SkillLibrary;
use raid_room_fflogs::{Fetched, Options, import};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flags: Vec<&str> = args.iter().filter(|a| a.starts_with("--")).map(|s| s.as_str()).collect();
    let pos: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(|s| s.as_str()).collect();
    let Some(url) = pos.first() else {
        eprintln!("使い方: fflogs-import <レポートURL> [出力先.json] [--anonymize] [--casts]");
        std::process::exit(2);
    };
    let id = std::env::var("FFLOGS_CLIENT_ID").unwrap_or_default();
    let secret = std::env::var("FFLOGS_CLIENT_SECRET").unwrap_or_default();
    let opts = Options { anonymize: flags.contains(&"--anonymize"), include_casts: flags.contains(&"--casts") };
    let http = raid_room_net::NativeHttp::shared();
    match futures_lite::future::block_on(import(http, url, &id, &secret, &SkillLibrary::bundled(), &opts)).and_then(Fetched::done) {
        Ok((fight, r)) => {
            eprintln!("{}", fight.label());
            let json = r.plan.to_json();
            match pos.get(1) {
                Some(path) => std::fs::write(path, json).expect("書き込みに失敗"),
                None => println!("{json}"),
            }
            eprintln!(
                "メンバー {}人 / ボスの攻撃 {}件 / 軽減の使用 {}件 / フェーズ {}",
                r.plan.members.len(),
                r.plan.events.len(),
                r.matched_casts,
                r.plan.phases.len()
            );
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
