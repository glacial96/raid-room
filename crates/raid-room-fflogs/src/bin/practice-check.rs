//! 1晩の練習（レポートの中の、同じボスの全部の戦闘）をまとめて照合して、よくずれる軽減を並べる（開発・確認用）。
//!
//! 使い方: practice-check <レポートURL> [プラン.json [前の練習日のレポートURL]]
//! プランを省くと、いちばん長い戦闘を予定とみなす。名前は出さない（ジョブで出す）。
//! 認証情報は環境変数 FFLOGS_CLIENT_ID / FFLOGS_CLIENT_SECRET から読む。

use raid_room_core::{
    DeviationKind, Plan, PracticeDay, Pull, SkillBook, compare_pull, fixed_since, format_time, suggest_times, summarize_practice,
};
use raid_room_fflogs::{Client, Error, Night, Options, pulls_with};

async fn fetch(url: &str) -> Result<Night, Error> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let client = Client::connect(raid_room_net::NativeHttp::shared(), &env("FFLOGS_CLIENT_ID"), &env("FFLOGS_CLIENT_SECRET")).await?;
    let opts = Options { include_casts: true, heal_spells: true };
    pulls_with(&client, url, &raid_room_core::SkillLibrary::bundled(), &opts).await?.done()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(url) = args.first() else {
        eprintln!("使い方: practice-check <レポートURL> [プラン.json [前の練習日のレポートURL]]");
        std::process::exit(2);
    };
    let night = futures_lite::future::block_on(fetch(url)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let pulls = night.pulls;
    let last = |p: &Pull| p.plan.events.iter().map(|e| e.time).fold(0.0, f32::max);
    let plan = match args.get(1) {
        Some(path) => Plan::from_json(&std::fs::read_to_string(path).expect("読めません")).expect("プランではありません"),
        None => pulls.iter().max_by(|a, b| last(a).total_cmp(&last(b))).expect("戦闘があります").plan.clone(),
    };
    println!("{}: 予定 {}件", plan.title, plan.placements.len());
    let book = SkillBook::bundled();
    for (i, p) in pulls.iter().enumerate() {
        let r = compare_pull(&plan, p).without_extra_heals(&plan, &book);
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
    println!("よくずれる軽減:");
    let summary = summarize_practice(&plan, &pulls);
    for h in summary.habits.iter().take(20) {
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
    let retimes = suggest_times(&plan, &book, &summary.habits);
    println!("よくずれる {}件のうち、予定のほうを動かせるもの {}件", summary.habits.len(), retimes.len());
    for r in &retimes {
        let Some((p, h)) = plan.placement(&r.placement_id).zip(summary.habits.iter().find(|h| h.placement_id == r.placement_id)) else {
            continue;
        };
        let skill = book.get(&p.skill_id).map(|s| s.name.as_str()).unwrap_or("?");
        println!("{:>8} → {:>8} {skill}  {}/{}回が予定どおりになる", format_time(p.time), format_time(r.time), r.on_time, h.reached);
    }
    // 前の練習日と比べる（同じプランで両方を数える）
    let Some(before) = args.get(2) else { return };
    let before = futures_lite::future::block_on(fetch(before)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let counts = summarize_practice(&plan, &before.pulls).counts;
    let before = PracticeDay { report: before.report, start_ms: before.start_ms, pulls: before.pulls.len(), counts };
    let habits = before.counts.iter().filter(|c| c.off >= 2).count();
    let still = summary.habits.iter().filter(|h| before.count(&h.placement_id).is_some_and(|c| c.off >= 2)).count();
    println!("前の練習日によくずれた {habits}件のうち、直った {}件・まだずれる {still}件", fixed_since(&plan, &before, &summary).len());
}
