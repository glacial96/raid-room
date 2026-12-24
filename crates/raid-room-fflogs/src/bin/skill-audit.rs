//! スキル定義（skills.toml）を、実際のログと見比べるコマンド（パッチのあとの点検用。docs/runbooks/skills-update.md）。
//!
//! 使い方: skill-audit <レポートURL>...（?fight=N 付き。いくつでも）
//! 認証情報は環境変数 FFLOGS_CLIENT_ID / FFLOGS_CLIENT_SECRET から読む。
//! 設定フォルダの skills.toml ではなく、同梱の最新のパッチの定義（crates/raid-room-core/data/skills/<パッチ>.toml）と比べる。

use raid_room_core::SkillBook;
use raid_room_fflogs::{Audit, Client, ReportRef};

fn main() {
    let urls: Vec<String> = std::env::args().skip(1).collect();
    if urls.is_empty() {
        eprintln!("使い方: skill-audit <レポートURL>...");
        std::process::exit(2);
    }
    let id = std::env::var("FFLOGS_CLIENT_ID").unwrap_or_default();
    let secret = std::env::var("FFLOGS_CLIENT_SECRET").unwrap_or_default();
    let book = SkillBook::bundled();
    let http = raid_room_net::NativeHttp::shared();
    let result = futures_lite::future::block_on(async {
        let client = Client::connect(http, &id, &secret).await?;
        let mut audit = Audit::default();
        for url in &urls {
            let (_, raw) = client.fetch_fight(&ReportRef::parse(url)?).await?.done()?;
            eprintln!("読みました: {}", raw.fight_name);
            audit.add(&raw, &book);
        }
        Ok::<_, raid_room_fflogs::Error>(audit)
    });
    match result {
        Ok(a) => println!("{}", a.report(&book)),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
