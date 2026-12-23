//! 1晩の練習（レポートの中の、同じボスの全部の戦闘）をまとめて照合して、よくずれる軽減を並べる（開発・確認用）。
//!
//! 使い方: practice-check <レポートURL> [プラン.json]
//! プランを省くと、いちばん長い戦闘を予定とみなす。名前は出さない（役割名にする）。
//! 認証情報は環境変数 FFLOGS_CLIENT_ID / FFLOGS_CLIENT_SECRET から読む。

use raid_room_core::{DeviationKind, Plan, Pull, SkillBook, compare_pull, format_time, summarize_practice};
use raid_room_fflogs::{Client, Error, Options, pulls_with};

async fn fetch(url: &str) -> Result<Vec<Pull>, Error> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let client = Client::connect(raid_room_net::NativeHttp::shared(), &env("FFLOGS_CLIENT_ID"), &env("FFLOGS_CLIENT_SECRET")).await?;
    let opts = Options { anonymize: true, include_casts: false };
    pulls_with(&client, url, &raid_room_core::SkillLibrary::bundled(), &opts).await
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(url) = args.first() else {
        eprintln!("使い方: practice-check <レポートURL> [プラン.json]");
        std::process::exit(2);
    };
    let pulls = futures_lite::future::block_on(fetch(url)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let last = |p: &Pull| p.plan.events.iter().map(|e| e.time).fold(0.0, f32::max);
    let plan = match args.get(1) {
        Some(path) => Plan::from_json(&std::fs::read_to_string(path).expect("読めません")).expect("プランではありません"),
        None => pulls.iter().max_by(|a, b| last(a).total_cmp(&last(b))).expect("戦闘があります").plan.clone(),
    };
    println!("{}: 予定 {}件", plan.title, plan.placements.len());
    for (i, p) in pulls.iter().enumerate() {
        let r = compare_pull(&plan, p);
        let count = |f: fn(&DeviationKind) -> bool| r.deviations.iter().filter(|d| f(&d.kind)).count();
        println!(
            "{:>3}回目 {:>8} まで  未使用 {:>3} / 早い {:>3} / 遅い {:>3} / 予定外 {:>3} / 倒れていた {:>3}",
            i + 1,
            format_time(r.until.unwrap_or(0.0)),
            count(|k| *k == DeviationKind::Missing),
            count(|k| matches!(k, DeviationKind::Early(_))),
            count(|k| matches!(k, DeviationKind::Late(_))),
            count(|k| *k == DeviationKind::Extra),
            count(|k| *k == DeviationKind::Down),
        );
    }
    let book = SkillBook::bundled();
    println!("よくずれる軽減:");
    for h in summarize_practice(&plan, &pulls).habits.iter().take(20) {
        let name = plan.member(&h.member_id).map(|m| m.name.as_str()).unwrap_or("?");
        let skill = book.get(&h.skill_id).map(|s| s.name.as_str()).unwrap_or("?");
        println!(
            "{:>8} {name:<3} {skill}  {}/{}回（未使用 {}・早い {}・遅い {}・倒れていた {}）",
            format_time(h.time),
            h.off(),
            h.reached,
            h.missing,
            h.early.len(),
            h.late.len(),
            h.down
        );
    }
}
