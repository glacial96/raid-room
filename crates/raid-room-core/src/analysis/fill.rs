//! 足りない攻撃に、使える軽減をまとめて置く下書き（docs/specs/fill-gaps.md）。

use super::*;

/// 1つの攻撃のために足した軽減
#[derive(Debug, Clone, PartialEq)]
pub struct Filled {
    pub event_id: String,
    pub placements: Vec<Candidate>,
}

/// まとめて埋めた結果。プランは変えずに、置くものと、埋めきれなかった攻撃を返す。どちらも攻撃の時刻順
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fill {
    pub filled: Vec<Filled>,
    /// 使える軽減を足しても、まだ足りない攻撃
    pub left: Vec<String>,
}

/// 攻撃がまだ足りないところ。HP はプランにログの値があるときだけ分かる
#[derive(Clone, Copy, PartialEq)]
struct Gap {
    /// 軽減率が LOW_COVERAGE 未満でバリアもない
    weak: bool,
    /// 倒れる見込み
    lethal: bool,
}

impl Gap {
    fn of(plan: &Plan, book: &SkillBook, ev: &BossEvent, use_hp: bool) -> Self {
        Self { weak: is_short(plan, book, ev), lethal: use_hp && worst_survival(plan, book, ev).is_some_and(|s| s.lethal()) }
    }

    fn any(self) -> bool {
        self.weak || self.lethal
    }
}

/// 軽減が足りない攻撃（`use_hp` なら倒れる見込みの攻撃も）に、使える軽減を置く下書きを作る。
///
/// - 今ある配置は動かさず、消さない。リキャストが間に合わなくなる置き方もしない（候補は `candidates`）
/// - 大きな軽減が要る攻撃から順に決める。1つで足りるなら1つだけにし、長く効いてほかの足りない攻撃にも届くものを選ぶ
/// - GCD を使うバリアと無敵は、ほかで足りないときだけ
/// - 使えるものを全部足しても足りない攻撃には、無駄に置かずに `left` で返す（倒れる見込みは消せなくても、15% には届かせる）
pub fn fill_gaps(plan: &Plan, book: &SkillBook, use_hp: bool) -> Fill {
    let mut work = plan.clone();
    let mut todo: Vec<(&BossEvent, f32)> = plan
        .events
        .iter()
        .filter(|e| Gap::of(plan, book, e, use_hp).any())
        .map(|e| (e, if use_hp { worst_survival(plan, book, e).and_then(|s| s.needed_mitigation()).unwrap_or(0.0) } else { 0.0 }))
        .collect();
    // 安定な並べ替え。同じなら時刻順のまま
    todo.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.time.total_cmp(&b.0.time)));

    let mut out = Fill::default();
    for (ev, _) in &todo {
        let gap = Gap::of(&work, book, ev, use_hp);
        // 倒れる見込みを消せなければ、せめて軽減率だけでも足りるようにする
        let added = match gap {
            g if !g.any() => Vec::new(),
            g => solve(&work, book, ev, use_hp, &todo)
                .or_else(|| if g.lethal && g.weak { solve(&work, book, ev, false, &todo) } else { None })
                .unwrap_or_default(),
        };
        for c in &added {
            work.add_placement(&c.member_id, &c.skill_id, c.time);
        }
        if !added.is_empty() {
            out.filled.push(Filled { event_id: ev.id.clone(), placements: added });
        }
    }
    let time = |id: &str| plan.event(id).map_or(0.0, |e| e.time);
    out.filled.sort_by(|a, b| time(&a.event_id).total_cmp(&time(&b.event_id)));
    out.left = work.events.iter().filter(|e| Gap::of(&work, book, e, use_hp).any()).map(|e| e.id.clone()).collect();
    out.left.sort_by(|a, b| time(a).total_cmp(&time(b)));
    out
}

/// 1つの攻撃を足りるようにする組み合わせ。足りるようにできなければ None
fn solve(plan: &Plan, book: &SkillBook, ev: &BossEvent, use_hp: bool, todo: &[(&BossEvent, f32)]) -> Option<Vec<Candidate>> {
    let mut work = plan.clone();
    // 置いたもの（配置の ID と候補）
    let mut added: Vec<(String, Candidate)> = Vec::new();
    while Gap::of(&work, book, ev, use_hp).any() {
        let before = strength(&work, book, ev);
        let options: Vec<Choice> = candidates(&work, book, ev)
            .into_iter()
            .filter_map(|c| {
                let skill = book.get(&c.skill_id)?;
                let mut trial = work.clone();
                trial.add_placement(&c.member_id, &c.skill_id, c.time);
                let gain = strength(&trial, book, ev) - before;
                let enough = !Gap::of(&trial, book, ev, use_hp).any();
                // 物理の攻撃に魔法だけの軽減を足す、量の分からないバリアを HP のために足す、などは意味がない
                if !enough && gain <= 0.0 {
                    return None;
                }
                let reach = c.time + skill.duration + APPLY_DELAY;
                let also =
                    todo.iter().filter(|(e, _)| e.id != ev.id && e.time >= c.time && e.time < reach && fits_same_kind(ev, e)).count();
                let last_resort = if skill.kind == Kind::Invuln { 2 } else { skill.gcd as u8 };
                Some(Choice { cand: c, enough, gain, also, last_resort, recast: skill.recast })
            })
            .collect();
        let best = options.into_iter().min_by(|a, b| {
            a.last_resort
                .cmp(&b.last_resort)
                .then(b.enough.cmp(&a.enough))
                .then(b.also.cmp(&a.also))
                // 1つで足りるなら小さいもので済ませ、足りないなら大きいものから
                .then(if a.enough { a.gain.total_cmp(&b.gain) } else { b.gain.total_cmp(&a.gain) })
                .then(a.recast.total_cmp(&b.recast))
        })?;
        let id = work.add_placement(&best.cand.member_id, &best.cand.skill_id, best.cand.time);
        added.push((id, best.cand));
    }
    // あとから足したもので足りて、要らなくなったものを外す
    let mut i = 0;
    while added.len() > 1 && i < added.len() {
        let mut trial = work.clone();
        trial.remove_placement(&added[i].0);
        if Gap::of(&trial, book, ev, use_hp).any() {
            i += 1;
        } else {
            work = trial;
            added.remove(i);
        }
    }
    Some(added.into_iter().map(|(_, c)| c).collect())
}

/// 置き方の1案
struct Choice {
    cand: Candidate,
    /// これ1つで足りる
    enough: bool,
    gain: f32,
    /// 効果の間に来る、ほかの足りない攻撃の数
    also: usize,
    /// 0: ふつう、1: GCD を使う、2: 無敵
    last_resort: u8,
    recast: f32,
}

/// 同じ相手（全体かタンクか）に効かせる攻撃どうしか
fn fits_same_kind(a: &BossEvent, b: &BossEvent) -> bool {
    a.raidwide == b.raidwide
}

/// 攻撃への効き目。HP が分かるなら残りの HP の割合、分からなければ軽減率（バリアは 15% とみなす）
fn strength(plan: &Plan, book: &SkillBook, ev: &BossEvent) -> f32 {
    match worst_survival(plan, book, ev) {
        Some(s) if s.invuln => 10.0,
        Some(s) => s.remaining as f32 / s.max_hp as f32,
        None => {
            let (v, barrier) = event_coverage(plan, book, ev);
            v + if barrier { LOW_COVERAGE } else { 0.0 }
        }
    }
}
