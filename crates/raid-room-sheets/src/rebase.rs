//! アプリの中で、古い内容で新しい内容を上書きしないための合わせ方。
//!
//! 同期の最中の編集、ほかのウィンドウで直されたファイルなど、「手元のもの」と「新しいもの」が
//! 同じ元から分かれたときに使う。決まりは同期と同じ（[`crate::merge`]）で、ぶつかったところだけは手元の値にし、
//! 使わなかった値を知らせる。

use std::collections::HashMap;

use raid_room_core::{Person, Plan, Schedule, SkillLibrary};

use crate::Error;
use crate::merge::{Choice, Conflict, MergeNotes, merge_schedule, merge3};
use crate::people::merge_people;
use crate::sync::{align_versions, book_for};

fn keep_mine<T>(merge: impl Fn(&HashMap<String, Choice>) -> (T, Vec<Conflict>, MergeNotes)) -> (T, Vec<String>) {
    // 選ばれていないぶつかりは、手元（アプリ）の値になる
    let (out, conflicts, kept) = merge(&HashMap::new());
    let notes = conflicts
        .iter()
        .map(|c| {
            format!("{}は、両方で直されていたので、このウィンドウの「{}」にしました（もう一方は「{}」でした）", c.label, c.local, c.remote)
        })
        .chain(kept.texts("このウィンドウ", "もう一方"))
        .collect();
    (out, notes)
}

/// `base` から分かれた手元のプラン `mine` に、`theirs` の変更を足す
pub fn rebase_plan(skills: &SkillLibrary, base: &Plan, mine: &Plan, theirs: &Plan) -> Result<(Plan, Vec<String>), Error> {
    let (mut base, mut mine, mut theirs) = (base.clone(), mine.clone(), theirs.clone());
    let mut notes = Vec::new();
    align_versions(skills, &mut base, &mut mine, &mut theirs, &mut notes)?;
    let book = book_for(skills, &mine)?;
    let (plan, more) = keep_mine(|c| merge3(&base, &mine, &theirs, book, c));
    notes.extend(more);
    Ok((plan, notes))
}

/// `base` から分かれた手元の日程 `mine` に、`theirs` の変更を足す
pub fn rebase_schedule(base: &Schedule, mine: &Schedule, theirs: &Schedule) -> (Schedule, Vec<String>) {
    keep_mine(|c| merge_schedule(base, mine, theirs, c))
}

/// 部屋のメンバー。同じ人の同じ項目を両方で直していたら、`theirs`（シートか、ほかのウィンドウ）にそろえて知らせる
pub fn rebase_people(base: &[Person], mine: &[Person], theirs: &[Person]) -> (Vec<Person>, Vec<String>) {
    let (out, notes) = merge_people(base, mine, theirs);
    // どこを直したかは画面で分かるので、件数だけ
    let told = (!notes.is_empty()).then(|| format!("メンバーの {}か所は、もう一方でも直されていたので、そちらにそろえました", notes.len()));
    (out, told.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::DamageType;

    #[test]
    fn both_changes_stay_and_the_unused_value_is_reported() {
        let mut base = Plan::default();
        let id = base.add_event("攻撃", 10.0, DamageType::Magic);
        let (mut mine, mut theirs) = (base.clone(), base.clone().with_id_salt("x"));
        mine.event_mut(&id).unwrap().name = "手元".into();
        theirs.event_mut(&id).unwrap().name = "もう一方".into();
        theirs.add_event("足した", 20.0, DamageType::Magic);
        let (p, notes) = rebase_plan(&SkillLibrary::bundled(), &base, &mine, &theirs).unwrap();
        assert_eq!(p.events.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["手元", "足した"]);
        assert!(notes.len() == 1 && notes[0].contains("もう一方"), "{notes:?}");
    }

    /// 残したもの・外したものも知らせる
    #[test]
    fn kept_and_dropped_items_are_reported() {
        let mut base = Plan::default();
        base.members.push(raid_room_core::Member::with_job("m1", "MT", "PLD"));
        base.members.push(raid_room_core::Member::with_job("m2", "ST", "WAR"));
        base.label_members();
        let id = base.add_event("攻撃", 10.0, DamageType::Magic);
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.event_mut(&id).unwrap().name = "直した".into();
        mine.add_placement("m2", "reprisal", 9.0);
        theirs.remove_event(&id);
        theirs.remove_member("m2");
        let (_, notes) = rebase_plan(&SkillLibrary::bundled(), &base, &mine, &theirs).unwrap();
        assert_eq!(
            notes,
            [
                "攻撃「直した」（もう一方で消されましたが、このウィンドウで直していたので残しました）",
                "「戦士」の列が消え、スキル 1件もなくなりました"
            ]
        );
    }
}
