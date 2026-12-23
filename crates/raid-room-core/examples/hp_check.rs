//! プランの HP の判定を一覧表示する（判定が実際のログと合うかの確認用）。
//! 使い方: cargo run -p raid-room-core --example hp_check -- plan.json
use raid_room_core::{Plan, SkillBook, format_time, worst_survival};

fn main() {
    let path = std::env::args().nth(1).expect("plan.json を指定してください");
    let plan = Plan::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    let book = SkillBook::bundled();
    for e in plan.events.iter().filter(|e| e.raidwide || e.tankbuster) {
        let Some(worst) = worst_survival(&plan, &book, e) else { continue };
        let m = plan.member(&worst.member_id).unwrap();
        let mark = if worst.lethal() {
            "死"
        } else if worst.risky() {
            "危"
        } else {
            ""
        };
        println!(
            "{:>7} {:<2} {:<24} 軽減前{:>8} 受ける{:>8} バリア{:>7} {} 残り{:>8} {}",
            format_time(e.time),
            mark,
            e.name,
            worst.raw,
            worst.damage,
            worst.barrier,
            m.name,
            worst.remaining,
            worst.unknown_barriers.join(",")
        );
    }
}
