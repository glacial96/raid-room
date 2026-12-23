//! 予定（プランの JSON）と練習のログ（取り込んだ JSON）を照合して、ずれを一覧にする（開発・確認用）。
//!
//!   cargo run -p raid-room-core --example compare_logs -- plan.json log.json

use raid_room_core::{DeviationKind, Plan, SkillBook, compare_with_log, format_time};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [plan, log] =
        [&args[0], &args[1]].map(|p| Plan::from_json(&std::fs::read_to_string(p).expect("読めません")).expect("プランではありません"));
    let book = SkillBook::bundled();
    let r = compare_with_log(&plan, &log);
    let name = |id: &str| plan.member(id).map(|m| format!("{}({})", m.name, m.job)).unwrap_or_default();
    println!("照合できなかったメンバー: {:?}", r.unmatched_members.iter().map(|m| name(m)).collect::<Vec<_>>());
    println!("ログの終わり: {}", r.until.map(format_time).unwrap_or_default());
    let (mut missing, mut off, mut extra) = (0, 0, 0);
    for d in &r.deviations {
        match d.kind {
            DeviationKind::Missing => missing += 1,
            DeviationKind::Extra => extra += 1,
            _ => off += 1,
        }
    }
    println!("未使用 {missing} / 早い・遅い {off} / 予定外 {extra}");
    for d in r.deviations.iter().take(15) {
        let skill = book.get(&d.skill_id).map(|s| s.name.as_str()).unwrap_or("?");
        let t = d.planned.or(d.actual).map(format_time).unwrap_or_default();
        println!("{t:>8} {:<10} {skill:<16} {:?}", name(&d.member_id), d.kind);
    }
}
