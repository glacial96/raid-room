//! レポートの1回分を、「振り返り」に出す形にして書き出す（開発・確認用。docs/specs/live-review.md）。
//!
//! 使い方: live-check <レポートURL> [プラン.json]
//! URL に ?fight=N があればその戦闘、なければ最新の回。プランを省くと、予定とは比べない。名前は出さない（ジョブで出す）。
//! 認証情報は環境変数 FFLOGS_CLIENT_ID / FFLOGS_CLIENT_SECRET から読む。

use raid_room_core::{Plan, Pull, SkillLibrary, comparable, event_coverage, format_time, pull_view, shortfalls};
use raid_room_fflogs::{Client, Error, Listed, Options, ReportRef, listed_pull};

async fn fetch(url: &str, skills: &SkillLibrary) -> Result<Listed<Pull>, Error> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let client = Client::connect(raid_room_net::NativeHttp::shared(), &env("FFLOGS_CLIENT_ID"), &env("FFLOGS_CLIENT_SECRET")).await?;
    let opts = Options { include_casts: false, heal_spells: true };
    listed_pull(&client, &ReportRef::parse(url)?, &[], skills, &opts).await
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(url) = args.first() else {
        eprintln!("使い方: live-check <レポートURL> [プラン.json]");
        std::process::exit(2);
    };
    let skills = SkillLibrary::bundled();
    let listed = futures_lite::future::block_on(fetch(url, &skills)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let Some(pull) = listed.log else { return println!("終わった戦闘がまだありません") };
    for f in &listed.fights {
        println!("{} {}{}", f.id, f.label(), if Some(f.id) == listed.picked { "　← この回" } else { "" });
    }
    let plan = match args.get(1) {
        Some(path) => Plan::from_json(&std::fs::read_to_string(path).expect("読めません")).expect("プランではありません"),
        None => Plan::default(),
    };
    let (book, log_book) = (skills.for_plan(&plan).unwrap_or(skills.latest()), skills.for_plan(&pull.plan).unwrap_or(skills.latest()));
    let view = pull_view(comparable(&plan, &pull).then_some((&plan, book)), &pull, log_book);
    println!("比較: {}　軽減が足りない攻撃: {}件", view.compared, shortfalls(&view.plan, log_book).len());
    let name = |id: &str| view.plan.member(id).map_or("?", |m| m.name.as_str());
    for e in view.plan.events.iter().filter(|e| e.raidwide || e.tankbuster) {
        let planned = view.planned.get(&e.id).map(|p| format!("（予定 {:.0}%）", p.coverage * 100.0)).unwrap_or_default();
        println!("{:>6} {} {:.0}%{planned}", format_time(e.time), e.name, event_coverage(&view.plan, log_book, e).0 * 100.0);
        for s in view.slips.iter().filter(|s| s.event_id == e.id) {
            let skill = log_book.get(&s.skill_id).or_else(|| book.get(&s.skill_id)).map_or("?", |k| k.name.as_str());
            println!("         ×{} {skill} {:?}", name(&s.member_id), s.kind);
        }
    }
    for d in &view.downs {
        println!("{:>6} {} が倒れた", format_time(d.from), name(&d.member_id));
    }
}
