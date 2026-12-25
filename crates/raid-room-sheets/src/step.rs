//! 1つの操作だけを戻す・やり直す（軽減表の「元に戻す」）。
//!
//! 操作のあとの同期で、ほかの人の変更が入っていることがある。前のプランでまるごと置き換えると、次の同期でその変更を消すので、
//! 操作で変えたところだけを今のプランに当てる。そのあとほかの人が変えたところは、今のままにする。

use std::collections::{HashMap, HashSet};

use raid_room_core::{Comment, CommentTarget, Member, Plan, SkillBook, SkillLibrary};

use crate::Error;
use crate::merge::merge3;
use crate::sync::{align_versions, book_for};

/// `from` を `to` にした変更だけを、`now` に当てる（戻すときは、操作のあとが `from`、前が `to`）。
/// ほかの人が変えていて、当てられなかったところがあれば true
pub fn apply_step(skills: &SkillLibrary, from: &Plan, to: &Plan, now: &Plan) -> Result<(Plan, bool), Error> {
    let (mut from, mut to, mut mine) = (from.clone(), to.clone(), now.clone());
    let mut notes = Vec::new();
    align_versions(skills, &mut from, &mut mine, &mut to, &mut notes)?;
    // 前のパッチに戻すと、ほかの人が置いた、前のパッチにないスキルが外れる: 戻さない
    if now.placements.iter().any(|p| mine.placement(&p.id).is_none() && from.placement(&p.id).is_none()) {
        return Ok((now.clone(), true));
    }
    let book = book_for(skills, &mine)?;
    let mut blocked = !notes.is_empty();
    blocked |= skip_gone(&mut from, &mut to, &mine);
    blocked |= hold_used(&mut to, &from, &mine, book);

    // ぶつかったところは、今の値になる
    let (plan, conflicts, notes) = merge3(&from, &mine, &to, book, &HashMap::new());
    // 戻そうとしたスキルの枠がなくなった・使えないジョブになっていた
    let lost = to.placements.iter().any(|p| from.placement(&p.id).is_none() && plan.placement(&p.id).is_none());
    Ok((plan, blocked || lost || !conflicts.is_empty() || notes.kept()))
}

/// ほかの人が消したものは、中身を戻すために生き返らせない。もう戻っているものは、今のままにする。
/// 戻せないものがあれば true
fn skip_gone(from: &mut Plan, to: &mut Plan, now: &Plan) -> bool {
    fn skip<T: PartialEq + Clone>(from: &mut Vec<T>, to: &mut Vec<T>, now: &[T], id: fn(&T) -> &str) -> bool {
        let has = |v: &[T], x: &T| v.iter().any(|y| id(y) == id(x));
        let before = from.clone();
        let gone = |x: &T| has(&before, x) && !has(now, x);
        let lost = to.iter().any(|x| gone(x) && !before.contains(x));
        // `to` にないものは、消す操作だったので、消えたままでよい
        from.retain(|x| !gone(x));
        to.retain(|x| !gone(x) && (has(&before, x) || !has(now, x)));
        lost
    }
    // どれも必ず見る（`||` で途中で止めない）
    [
        skip(&mut from.members, &mut to.members, &now.members, |x| &x.id),
        skip(&mut from.phases, &mut to.phases, &now.phases, |x| &x.id),
        skip(&mut from.events, &mut to.events, &now.events, |x| &x.id),
        skip(&mut from.placements, &mut to.placements, &now.placements, |x| &x.id),
        skip(&mut from.comments, &mut to.comments, &now.comments, |x| &x.id),
    ]
    .contains(&true)
}

/// 足したもの（枠・攻撃・スキル・コメント）に、ほかの人がスキルやメモを付けていたら、消さない。
/// 枠のジョブも、ほかの人がそのジョブのスキルを置いていたら、変えない。どれかがあれば true
fn hold_used(to: &mut Plan, from: &Plan, now: &Plan, book: &SkillBook) -> bool {
    let news: Vec<&Comment> = now.comments.iter().filter(|c| !from.comments.contains(c)).collect();
    let placed: Vec<_> = now.placements.iter().filter(|p| from.placement(&p.id) != Some(*p)).collect();
    let used =
        |id: &str| news.iter().any(|c| belongs(c, id, now)) || placed.iter().any(|p| p.member_id == id || p.target.as_deref() == Some(id));
    let mut held = false;
    for m in &from.members {
        let Some(old) = to.members.iter().position(|x| x.id == m.id) else {
            if used(&m.id) {
                held = true;
                to.members.push(m.clone());
                hold_contents(to, from, &m.id);
            }
            continue;
        };
        let job = |m: &Member| (m.job.clone(), m.slot_role);
        let back = &to.members[old];
        if job(back) == job(m) {
            continue;
        }
        let usable = book.for_member(back);
        let misfit = placed.iter().any(|p| p.member_id == m.id && usable.iter().all(|s| s.id != p.skill_id));
        let changed = now.member(&m.id).is_some_and(|n| job(n) != job(m) && job(n) != job(back));
        if misfit || changed {
            held = true;
            (to.members[old].job, to.members[old].slot_role) = job(m);
            hold_contents(to, from, &m.id);
        }
    }
    for e in &from.events {
        if to.event(&e.id).is_none() && used(&e.id) {
            held = true;
            to.events.push(e.clone());
            hold_contents(to, from, &e.id);
        }
    }
    for p in &from.placements {
        if to.placement(&p.id).is_none() && used(&p.id) {
            held = true;
            to.placements.push(p.clone());
            hold_contents(to, from, &p.id);
        }
    }
    for c in &from.comments {
        if to.comments.iter().all(|x| x.id != c.id) && used(&c.id) {
            held = true;
            to.comments.push(c.clone());
        }
    }
    held
}

/// `id` のもの（枠・攻撃・スキル・コメント）に付いたコメントか
fn belongs(c: &Comment, id: &str, plan: &Plan) -> bool {
    c.reply_to.as_deref() == Some(id)
        || match &c.target {
            CommentTarget::Event(x) => x == id,
            CommentTarget::Placement(x) => x == id || plan.placement(x).is_some_and(|p| p.member_id == id),
            CommentTarget::Member { member, .. } => member == id,
            CommentTarget::Time(_) | CommentTarget::Plan => false,
        }
}

/// `id` のものに付いたスキルとコメントを、`to` でも `from` と同じにする（この操作では変えない）
fn hold_contents(to: &mut Plan, from: &Plan, id: &str) {
    let drop: HashSet<String> = to.comments.iter().filter(|c| belongs(c, id, to)).map(|c| c.id.clone()).collect();
    to.comments.retain(|c| !drop.contains(&c.id));
    to.placements.retain(|p| p.member_id != id);
    to.placements.extend(from.placements.iter().filter(|p| p.member_id == id).cloned());
    to.comments.extend(from.comments.iter().filter(|c| belongs(c, id, from)).cloned());
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::DamageType;

    fn plan() -> (Plan, String) {
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "PLD"));
        p.members.push(Member::with_job("m2", "H1", "WHM"));
        let e = p.add_event("攻撃", 10.0, DamageType::Magic);
        (p, e)
    }

    /// ほかの人のアプリやシートで直したもの（ID が重ならないように末尾を変える）
    fn others(p: &Plan) -> Plan {
        p.clone().with_id_salt("s")
    }

    fn undo(after: &Plan, before: &Plan, now: &Plan) -> (Plan, bool) {
        apply_step(&SkillLibrary::bundled(), after, before, now).unwrap()
    }

    #[test]
    fn a_field_changed_by_others_stays_and_the_rest_is_undone() {
        let (before, e) = plan();
        let mut after = before.clone();
        after.event_mut(&e).unwrap().name = "自分".into();
        after.event_mut(&e).unwrap().time = 12.0;
        let mut now = others(&after);
        now.event_mut(&e).unwrap().name = "メンバー".into();
        let (p, blocked) = undo(&after, &before, &now);
        let e = p.event(&e).unwrap();
        assert!(blocked && e.name == "メンバー" && e.time == 10.0);
        // 違う項目を直していただけなら、ぶつからない
        let mut now = others(&after);
        now.events[0].memo = "メンバー".into();
        let (p, blocked) = undo(&after, &before, &now);
        assert!(!blocked && p.events[0].name == "攻撃" && p.events[0].memo == "メンバー");
    }

    #[test]
    fn what_others_removed_does_not_come_back() {
        let (before, e) = plan();
        let mut after = before.clone();
        after.event_mut(&e).unwrap().name = "自分".into();
        let mut now = others(&after);
        now.remove_event(&e);
        let (p, blocked) = undo(&after, &before, &now);
        assert!(blocked && p.events.is_empty());
        // 足した攻撃を消されていたら、足す操作を戻しても何も起きない
        let (p, blocked) = undo(&before, &Plan { events: vec![], ..before.clone() }, &now);
        assert!(!blocked && p.events.is_empty());
        // 枠を消されていたら、その枠で消したスキルは戻せない
        let mut before = before;
        before.add_placement("m2", "whm_temperance", 9.0);
        let after = Plan { placements: vec![], ..before.clone() };
        let mut now = others(&after);
        now.remove_member("m2");
        let (p, blocked) = undo(&after, &before, &now);
        assert!(blocked && p.placements.is_empty() && p.member("m2").is_none());
    }

    #[test]
    fn things_others_built_on_are_not_taken_back() {
        let (after, e) = plan();
        // 足した枠に、メンバーがスキルを置いた
        let before = Plan { members: after.members[..1].to_vec(), ..after.clone() };
        let mut now = others(&after);
        let theirs = now.add_placement("m2", "whm_temperance", 9.0);
        let (p, blocked) = undo(&after, &before, &now);
        assert!(blocked && p.member("m2").is_some() && p.placement(&theirs).is_some());
        assert!(!undo(&after, &before, &after).1, "だれも使っていなければ消える");
        // 足した攻撃に、メンバーがメモを書いた
        let before = Plan { events: vec![], ..after.clone() };
        let mut now = others(&after);
        now.add_comment(CommentTarget::Event(e.clone()), "H1", "ここで使う");
        let (p, blocked) = undo(&after, &before, &now);
        assert!(blocked && p.event(&e).is_some() && p.comments[0].target == CommentTarget::Event(e));
        // 書いたコメントに、メンバーが返信した
        let before = after.clone();
        let mut after = before.clone();
        let mine = after.add_comment(CommentTarget::Plan, "MT", "どうする？");
        let mut now = others(&after);
        let reply = now.add_comment(CommentTarget::Plan, "H1", "これで");
        now.comments.iter_mut().find(|c| c.id == reply).unwrap().reply_to = Some(mine.clone());
        let (p, blocked) = undo(&after, &before, &now);
        assert!(blocked && p.comments.len() == 2 && p.comments.iter().any(|c| c.reply_to.as_ref() == Some(&mine)));
    }

    /// ジョブを変えたあと、メンバーが新しいジョブのスキルを置いていたら、ジョブも、外れたスキルもそのまま
    #[test]
    fn a_job_others_already_use_is_not_undone() {
        let (mut before, _) = plan();
        before.add_placement("m2", "whm_temperance", 9.0);
        let mut after = before.clone();
        after.members[1].job = "SCH".into();
        after.placements.clear();
        let (p, blocked) = undo(&after, &before, &others(&after));
        assert!(!blocked && p.members[1].job == "WHM" && p.placements.len() == 1);
        let book = SkillLibrary::bundled();
        let book = book_for(&book, &after).unwrap();
        let whm: Vec<_> = book.for_member(&before.members[1]).iter().map(|s| s.id.clone()).collect();
        let skill = book.for_member(&after.members[1]).iter().map(|s| s.id.clone()).find(|s| !whm.contains(s)).unwrap();
        let mut now = others(&after);
        let theirs = now.add_placement("m2", &skill, 9.0);
        let (p, blocked) = undo(&after, &before, &now);
        assert!(blocked && p.members[1].job == "SCH");
        assert_eq!(p.placements.iter().map(|p| &p.id).collect::<Vec<_>>(), [&theirs]);
    }
}
