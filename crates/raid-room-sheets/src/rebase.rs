//! アプリの中で、古い内容で新しい内容を上書きしないための合わせ方。
//!
//! 同期の最中の編集、同期の前の「元に戻す」の記録、ほかのウィンドウで直されたファイルなど、「手元のもの」と「新しいもの」が
//! 同じ元から分かれたときに使う。決まりは同期と同じ（[`crate::merge`]）で、ぶつかったところだけは手元の値にし、
//! 使わなかった値を知らせる。

use std::collections::HashMap;

use raid_room_core::{Plan, Schedule, SkillLibrary};

use crate::Error;
use crate::merge::{Choice, Conflict, MergeNotes, merge_schedule, merge3};
use crate::sync::{align_versions, book_for};

fn keep_mine<T>(merge: impl Fn(&HashMap<String, Choice>) -> (T, Vec<Conflict>, MergeNotes)) -> (T, Vec<String>) {
    // 選ばれていないぶつかりは、手元（アプリ）の値になる
    let (out, conflicts, _) = merge(&HashMap::new());
    let notes = conflicts
        .iter()
        .map(|c| {
            format!("{}は、両方で直されていたので、このウィンドウの「{}」にしました（もう一方は「{}」でした）", c.label, c.local, c.remote)
        })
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
}
