//! プランJSONの、置いた時刻には使えないもの（リキャスト・先に使うスキル）を一覧表示する（スキル定義の検証用）。
//! 使い方: cargo run -p raid-room-core --example check_plan -- plan.json
use raid_room_core::{Plan, SkillBook, Unusable, conflicts, format_time};

fn main() {
    let path = std::env::args().nth(1).expect("plan.json を指定してください");
    let plan = Plan::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    let book = SkillBook::bundled();
    let mut cs = conflicts(&plan, &book);
    cs.sort_by(|a, b| plan.placement(&a.placement_id).unwrap().time.total_cmp(&plan.placement(&b.placement_id).unwrap().time));
    for c in cs {
        let p = plan.placement(&c.placement_id).unwrap();
        let m = plan.member(&p.member_id).unwrap();
        let s = book.get(&p.skill_id).unwrap();
        if let Unusable::NeedsFirst(first) = &c.why {
            println!("{:>7} {} {:<14} 先に {} が要る（{}秒）", format_time(p.time), m.job, s.name, first.skill, first.within);
            continue;
        }
        let prev = plan
            .placements
            .iter()
            .filter(|q| {
                q.member_id == p.member_id && book.get(&q.skill_id).map(|x| x.recast_group()) == Some(s.recast_group()) && q.time < p.time
            })
            .map(|q| q.time)
            .fold(f32::MIN, f32::max);
        println!(
            "{:>7} {} {:<14} 前回{:>7} 間隔{:>5.1}秒 (定義 recast={} charges={})",
            format_time(p.time),
            m.job,
            s.name,
            format_time(prev),
            p.time - prev,
            s.recast,
            s.charges
        );
    }
}
