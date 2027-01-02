//! プランのパッチ（スキル定義の版）を変える（docs/runbooks/skills-update.md）。
//!
//! 置いたスキルは ID で引き継ぐ。決まりは:
//! - 両方の版にある ID: そのまま（効果量が変わっても、リキャストが変わっても引き継ぐ。間に合わなくなった使用は競合で知らせる）
//! - 新しい版のスキルが `replaces` に古い ID を書いている: そのスキルに移す（名前が変わった・まとめられた）
//! - どちらでもない（なくなった、内容が大きく変わって新しい ID になった）: 捨てる。そのスキルへのコメントはメンバーと時刻へのコメントにして残す
//!
//! 版が離れていれば、間の版を1つずつ通る（7.5 → 8.0 → 8.1）。古い版へ戻すこともできる（`replaces` を逆にたどる）。

use std::collections::BTreeMap;

use crate::plan::{CommentTarget, Plan};
use crate::skill::{SkillBook, SkillLibrary, Target};

/// パッチを変えた結果（変える前に見せる一覧にも使う）
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PatchChange {
    pub from: String,
    pub to: String,
    /// そのまま引き継いだ配置の数
    pub kept: usize,
    /// 別のスキルに移した配置（前の名前, 新しい名前, 件数）
    pub moved: Vec<(String, String, usize)>,
    /// 捨てた配置（スキルの名前, 件数）
    pub dropped: Vec<(String, usize)>,
    /// 対象を選ばないスキルになったので、対象を外した配置の数
    pub targets_cleared: usize,
    /// 捨てた配置へのコメントで、メンバーと時刻へのコメントに付け直した数
    pub comments_moved: usize,
    /// 変えたあとに、置いた時刻には使えなくなる使用（リキャスト・先に使うスキル）の数（変える前より増えた分）
    pub new_conflicts: usize,
}

/// 1段の移し方: 古い版の ID → 新しい版の ID（None なら捨てる）
fn step_map(from: &SkillBook, to: &SkillBook, forward: bool, id: &str) -> Option<String> {
    if to.get(id).is_some() {
        return Some(id.to_string());
    }
    if forward {
        // 新しい版で、このスキルを引き継ぐと書いたもの
        to.all().iter().find(|s| s.replaces.iter().any(|r| r == id)).map(|s| s.id.clone())
    } else {
        // 古い版へ戻す: このスキルが引き継いだ前の ID のうち、戻す先にあるもの（1つだけのとき）
        let olds: Vec<&String> = from.get(id)?.replaces.iter().filter(|r| to.get(r).is_some()).collect();
        (olds.len() == 1).then(|| olds[0].clone())
    }
}

/// プランのパッチを `to` に変える。知らない版なら Err（理由）
pub fn change_version(plan: &mut Plan, lib: &SkillLibrary, to: &str) -> Result<PatchChange, String> {
    let versions = lib.versions();
    let from_book = lib.for_plan(plan).ok_or_else(|| {
        format!(
            "この軽減表はパッチ {} の定義で作られていますが、このアプリにはその定義がありません。新しい版のアプリにしてください",
            plan.game_version
        )
    })?;
    let from = from_book.game_version.clone();
    let (Some(i), Some(j)) = (versions.iter().position(|v| *v == from), versions.iter().position(|v| *v == to)) else {
        return Err(format!("パッチ {to} の定義がありません"));
    };
    let mut out = PatchChange { from: from.clone(), to: to.to_string(), ..Default::default() };
    if i == j {
        return Ok(out);
    }
    let before = crate::analysis::conflicts(plan, from_book).len();
    // ジョブを変えて外れているスキルも、置いてあるものと同じに移す
    let seats = plan.unpark_all();
    // 間の版を1つずつ通る
    let path: Vec<usize> = if i < j { (i..=j).collect() } else { (j..=i).rev().collect() };
    let books = lib.books();
    // 元の ID → 今の ID（捨てたら None）
    let mut current: BTreeMap<String, Option<String>> =
        plan.placements.iter().map(|p| (p.skill_id.clone(), Some(p.skill_id.clone()))).collect();
    current.extend(plan.barriers.keys().map(|k| (k.clone(), Some(k.clone()))));
    for w in path.windows(2) {
        let (a, b) = (&books[w[0]], &books[w[1]]);
        for v in current.values_mut() {
            if let Some(id) = v.clone() {
                *v = step_map(a, b, i < j, &id);
            }
        }
    }
    let to_book = &books[j];
    let name_in = |book: &SkillBook, id: &str| book.get(id).map(|s| s.name.clone()).unwrap_or_else(|| id.to_string());
    let mut moved: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut dropped: BTreeMap<String, usize> = BTreeMap::new();
    let mut drop_ids = Vec::new();
    for p in plan.placements.iter_mut() {
        match current.get(&p.skill_id).cloned().flatten() {
            Some(new) if new == p.skill_id => out.kept += 1,
            Some(new) => {
                *moved.entry((name_in(from_book, &p.skill_id), name_in(to_book, &new))).or_default() += 1;
                p.skill_id = new;
            }
            None => {
                *dropped.entry(name_in(from_book, &p.skill_id)).or_default() += 1;
                drop_ids.push(p.id.clone());
                continue;
            }
        }
        if p.target.is_some() && to_book.get(&p.skill_id).is_some_and(|s| s.target != Target::Single) {
            p.target = None;
            out.targets_cleared += 1;
        }
    }
    // 捨てる配置へのコメントは、メンバーと時刻へのコメントにして残す
    for pid in &drop_ids {
        let Some(p) = plan.placement(pid).cloned() else { continue };
        for c in plan.comments.iter_mut().filter(|c| c.target == CommentTarget::Placement(pid.clone())) {
            c.target = CommentTarget::Member { member: p.member_id.clone(), time: p.time };
            out.comments_moved += 1;
        }
        plan.remove_placement(pid);
    }
    plan.fix_replies();
    // バリアの量（スキル ID ごと）も移す
    plan.barriers =
        std::mem::take(&mut plan.barriers).into_iter().filter_map(|(k, v)| Some((current.get(&k).cloned().flatten()?, v))).collect();
    plan.game_version = to.to_string();
    plan.park_again(to_book, &seats);
    out.moved = moved.into_iter().map(|((a, b), n)| (a, b, n)).collect();
    out.dropped = dropped.into_iter().collect();
    out.new_conflicts = crate::analysis::conflicts(plan, to_book).len().saturating_sub(before);
    Ok(out)
}

/// 変えたらどうなるか（プランは変えない）
pub fn preview_change(plan: &Plan, lib: &SkillLibrary, to: &str) -> Result<PatchChange, String> {
    change_version(&mut plan.clone(), lib, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Member;

    fn book(v: &str, skills: &[(&str, &str, &str)]) -> SkillBook {
        let body: String = skills
            .iter()
            .map(|(id, target, replaces)| {
                let rep = if replaces.is_empty() { String::new() } else { format!("replaces = [\"{replaces}\"]\n") };
                format!("[[skill]]\nid = \"{id}\"\njob = \"PLD\"\nname = \"{id}の名前\"\nrecast = 60\nduration = 10\ntarget = \"{target}\"\nkind = \"mit\"\n{rep}")
            })
            .collect();
        SkillBook::from_toml(&format!("game_version = \"{v}\"\n{body}")).unwrap()
    }

    fn lib() -> SkillLibrary {
        SkillLibrary::from_books(vec![
            book("7.5", &[("keep", "single", ""), ("old", "self", ""), ("gone", "self", "")]),
            // 8.0: keep は全体に、old は new に名前が変わり、gone はなくなった
            book("8.0", &[("keep", "party", ""), ("new", "self", "old")]),
            // 8.1: new が newer にまとめられた
            book("8.1", &[("keep", "party", ""), ("newer", "self", "new")]),
        ])
        .unwrap()
    }

    fn plan() -> Plan {
        let mut p = Plan {
            title: "t".into(),
            game_version: "7.5".into(),
            members: vec![Member::with_job("m1", "MT", "PLD"), Member::with_job("m2", "ST", "PLD")],
            ..Default::default()
        };
        let k = p.add_placement("m1", "keep", 10.0);
        p.placement_mut(&k).unwrap().target = Some("m2".into());
        p.add_placement("m1", "old", 20.0);
        let g = p.add_placement("m1", "gone", 30.0);
        p.add_comment(CommentTarget::Placement(g), "A", "ここで使う");
        p.barriers.insert("old".into(), 1000);
        p.barriers.insert("gone".into(), 500);
        p
    }

    #[test]
    fn carries_over_renames_and_drops() {
        let mut p = plan();
        let preview = preview_change(&p, &lib(), "8.1").unwrap();
        let c = change_version(&mut p, &lib(), "8.1").unwrap();
        assert_eq!(preview, c, "見せた一覧と同じことが起きる");
        assert_eq!(c.kept, 1);
        assert_eq!(c.moved, vec![("oldの名前".to_string(), "newerの名前".to_string(), 1)], "間の版を通って移る");
        assert_eq!(c.dropped, vec![("goneの名前".to_string(), 1)]);
        assert_eq!((c.targets_cleared, c.comments_moved), (1, 1));
        assert_eq!(p.game_version, "8.1");
        let ids: Vec<&str> = p.placements.iter().map(|x| x.skill_id.as_str()).collect();
        assert_eq!(ids, ["keep", "newer"]);
        assert!(p.placements[0].target.is_none(), "全体に効くスキルになったので対象を外す");
        assert_eq!(p.comments[0].target, CommentTarget::Member { member: "m1".into(), time: 30.0 }, "コメントは残す");
        assert_eq!(p.barriers.keys().map(|k| k.as_str()).collect::<Vec<_>>(), ["newer"]);
        // 戻すと、名前の変わったものは元に戻る（なくなったものは戻らない）
        let back = change_version(&mut p, &lib(), "7.5").unwrap();
        assert_eq!(back.moved.len(), 1);
        assert_eq!(p.placements.iter().map(|x| x.skill_id.as_str()).collect::<Vec<_>>(), ["keep", "old"]);
    }

    /// ジョブを替えて外れているスキルも、外していないときと同じに移る
    #[test]
    fn parked_skills_change_like_placed_ones() {
        let lib = lib();
        let mut placed = plan();
        let mut off = plan();
        off.set_member_job(&lib.books()[0], "m1", "WAR");
        assert!(off.placements.is_empty() && off.members[0].parked.len() == 3);
        let c = change_version(&mut placed, &lib, "8.1").unwrap();
        assert_eq!(change_version(&mut off, &lib, "8.1").unwrap(), c, "なくなるスキルも知らせる");
        assert!(off.placements.is_empty());
        off.set_member_job(&lib.books()[2], "m1", "PLD");
        assert_eq!((&off.placements, &off.comments), (&placed.placements, &placed.comments));
    }

    #[test]
    fn unknown_versions_are_refused() {
        let mut p = plan();
        assert!(change_version(&mut p, &lib(), "9.0").is_err());
        p.game_version = "9.0".into();
        assert!(change_version(&mut p, &lib(), "8.0").is_err());
        // 版のない古いプランは最初の版として扱う
        p.game_version = String::new();
        assert_eq!(change_version(&mut p, &lib(), "8.0").unwrap().from, "7.5");
    }
}
