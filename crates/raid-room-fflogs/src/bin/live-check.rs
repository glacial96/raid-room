//! レポートの直前の回を、攻撃ごとの表にして出す（開発・確認用。docs/specs/live-review.md）。
//!
//! 使い方: live-check <レポートURL> [プラン.json]
//! プランを省くと、予定とは比べない。名前は出さない（役割名にする）。
//! 認証情報は環境変数 FFLOGS_CLIENT_ID / FFLOGS_CLIENT_SECRET から読む。

use raid_room_core::{MarkState, Plan, SkillLibrary, comparable, format_time, pull_table};
use raid_room_fflogs::{Client, Error, Latest, LatestPull, Options, ReportRef, latest_pull};

async fn fetch(url: &str, skills: &SkillLibrary) -> Result<Latest<LatestPull>, Error> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let client = Client::connect(raid_room_net::NativeHttp::shared(), &env("FFLOGS_CLIENT_ID"), &env("FFLOGS_CLIENT_SECRET")).await?;
    let opts = Options { anonymize: true, include_casts: false };
    latest_pull(&client, &ReportRef::parse(url)?, None, skills, &opts).await
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(url) = args.first() else {
        eprintln!("使い方: live-check <レポートURL> [プラン.json]");
        std::process::exit(2);
    };
    let skills = SkillLibrary::bundled();
    let latest = match futures_lite::future::block_on(fetch(url, &skills)) {
        Ok(Latest::New(p)) => p,
        Ok(_) => return println!("終わった戦闘がまだありません"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let plan = match args.get(1) {
        Some(path) => Plan::from_json(&std::fs::read_to_string(path).expect("読めません")).expect("プランではありません"),
        None => Plan::default(),
    };
    let log = &latest.pull.plan;
    let (book, log_book) = (skills.for_plan(&plan).unwrap_or(skills.latest()), skills.for_plan(log).unwrap_or(skills.latest()));
    let table = pull_table(comparable(&plan, &latest.pull).then_some((&plan, book)), &latest.pull, log_book);
    println!("{} 比較: {}", latest.fight.label(), table.compared);
    for row in &table.rows {
        match &row.attack {
            Some(a) => println!("{:>6} {} {:.0}%", format_time(row.time), a.event.name, a.coverage * 100.0),
            None => println!("{:>6} （攻撃なし）", format_time(row.time)),
        }
        for (cell, col) in row.cells.iter().zip(&table.columns) {
            let name = log.member(&col.log_member).map_or("?", |m| m.name.as_str());
            let marks: Vec<String> = cell
                .marks
                .iter()
                .filter_map(|m| {
                    let skill = &log_book.get(&m.skill_id).or_else(|| book.get(&m.skill_id))?.name;
                    Some(match &m.state {
                        MarkState::Used => skill.clone(),
                        MarkState::Active => format!("（{skill}）"),
                        MarkState::Missed(kind) => format!("×{skill} {kind:?}"),
                    })
                })
                .chain(cell.died.map(|t| format!("倒れた {}", format_time(t))))
                .chain(cell.down.then(|| "倒れている".to_string()))
                .collect();
            if !marks.is_empty() {
                println!("         {name}: {}", marks.join("・"));
            }
        }
    }
}
