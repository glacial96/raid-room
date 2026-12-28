//! 軽減表の枠の見出しの読み方と、枠への当て方（docs/specs/sheet-sync.md の 4・5.2）。通信はしない。

use raid_room_core::job::{all_jobs, job_name, job_named};
use raid_room_core::{Plan, SkillBook, SlotRole};

use crate::layout::{HeadEdit, IN_MITIGATION, Kept, Notice, SheetEdits};

/// 空き枠の見出し
const EMPTY_SLOT: &str = "空き";

/// 枠に入るもの: ジョブか、ジョブ未定のロール（None なら空き枠）
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    Job(&'static str),
    Role(Option<SlotRole>),
}

/// 見出しで選べるもの
pub fn slot_choices() -> Vec<String> {
    let jobs = all_jobs().filter_map(job_name);
    jobs.chain(SlotRole::ALL.iter().map(|r| r.label())).chain([EMPTY_SLOT]).map(str::to_string).collect()
}

/// 見出しを読む。同じジョブを分ける番号（「忍者2」）は付いたままでよい。
/// 前の版の見出しは、人の名前が前に付いている（「名前 忍者」「名前 タンク（未定）」）
fn parse_slot(text: &str) -> Option<Slot> {
    let last = text.split_whitespace().last()?;
    let s = last.trim_end_matches(|c: char| c.is_numeric()).trim_end_matches("（未定）");
    let role = || SlotRole::ALL.into_iter().find(|r| r.label() == s).map(|r| Slot::Role(Some(r)));
    job_named(s).map(Slot::Job).or_else(role).or((s == EMPTY_SLOT).then_some(Slot::Role(None)))
}

/// 見出しの編集を軽減表に当てる。もう当ててあるものには何もしない
///
/// - 選び直した: 枠のジョブを変える（使えないスキルは外れ、元のジョブに戻すと戻る。アプリで変えたときと同じ）
/// - 空にした: 枠を消す（その枠のスキルとメモも消える）
/// - 右端の列で選んだ: 枠を足す
pub fn apply_heads(plan: &mut Plan, book: &SkillBook, heads: &[HeadEdit]) -> SheetEdits {
    let mut out = SheetEdits::default();
    for h in heads {
        let mut refuse = |why: String| {
            out.warnings.push(Notice::cell(IN_MITIGATION, 0, h.col, &why));
            // 空の見出しは、次に書くときに元の文字へ戻る
            if !h.text.is_empty() {
                out.kept.push(Kept::Head { member: h.member.clone(), value: h.text.clone(), reason: why });
            }
        };
        let slot = parse_slot(&h.text);
        let Some(id) = &h.member else {
            match slot {
                Some(slot) => {
                    let id = plan.add_member(None);
                    set_slot(plan, book, &id, slot);
                    out.added += 1;
                }
                None => refuse(format!("「{}」というジョブはないので、列を足しませんでした。一覧から選んでください", h.text)),
            }
            continue;
        };
        let Some(was) = plan.member(id).cloned() else { continue }; // ほかで消された枠
        if h.text.is_empty() {
            let skills = plan.placements.iter().filter(|p| p.member_id == *id).count();
            if !plan.remove_member(id) {
                refuse("最後の列は消せません".into());
                continue;
            }
            out.removed += 1;
            if skills > 0 {
                out.dropped.push(format!("「{}」の列を消したので、スキル {skills}件も外れました", was.name));
            }
            continue;
        }
        let Some(slot) = slot else {
            refuse(format!("「{}」というジョブはないので、変えませんでした。一覧から選んでください", h.text));
            continue;
        };
        let now = match slot {
            Slot::Job(j) => was.job == j,
            Slot::Role(r) => was.job.is_empty() && was.slot_role == r,
        };
        if now {
            continue;
        }
        let dropped = set_slot(plan, book, id, slot);
        out.changed += 1;
        if dropped > 0 {
            let name = plan.member(id).map_or("", |m| m.name.as_str());
            out.dropped.push(format!(
                "「{}」を「{name}」に変えたので、使えないスキル {dropped}件が外れました（元のジョブに戻すと戻ります）",
                was.name
            ));
        }
    }
    out
}

/// 枠のジョブを変え、置けなくなって外れたスキルの件数を返す
fn set_slot(plan: &mut Plan, book: &SkillBook, id: &str, slot: Slot) -> usize {
    match slot {
        Slot::Job(j) => plan.set_member_job(book, id, j),
        Slot::Role(r) => plan.set_member_slot_role(book, id, r),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::Member;

    fn head(member: Option<&str>, text: &str) -> HeadEdit {
        HeadEdit { member: member.map(str::to_string), col: 12, text: text.into() }
    }

    #[test]
    fn heads_read_back() {
        for c in slot_choices() {
            let slot = parse_slot(&c).expect(&c);
            assert_eq!(parse_slot(&format!("{c}2")), Some(slot), "{c}");
            assert_eq!(parse_slot(&format!("だれか {c}")), Some(slot), "{c}");
        }
        assert_eq!(parse_slot("nin"), Some(Slot::Job("NIN")));
        assert_eq!(parse_slot("D1 近接（未定）"), Some(Slot::Role(Some(SlotRole::Melee))));
        assert_eq!((parse_slot("だれか"), parse_slot("")), (None, None));
    }

    #[test]
    fn heads_change_the_seats() {
        let book = SkillBook::bundled();
        let mut p = Plan {
            members: vec![Member::with_job("a", "", "PLD"), Member::with_job("b", "", "WAR"), Member::with_job("c", "", "NIN")],
            ..Default::default()
        };
        p.label_members();
        p.add_placement("b", "reprisal", 10.0);
        p.add_placement("b", "war_shake_it_off", 20.0);
        let names = |p: &Plan| p.members.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        let before = p.clone();
        // 選び直すと、使えないスキルだけが外れる。戻すと戻る。もう一度当てても同じ
        let edits = [head(Some("b"), "暗黒騎士"), head(None, "忍者")];
        let e = apply_heads(&mut p, &book, &edits);
        assert_eq!((e.changed, e.added, e.dropped.len(), e.warnings.len()), (1, 1, 1, 0));
        assert_eq!((names(&p), p.placements.len()), (vec!["ナイト".into(), "暗黒騎士".into(), "忍者".into(), "忍者2".into()], 1));
        assert_eq!(apply_heads(&mut p, &book, &edits[..1]), SheetEdits::default());
        apply_heads(&mut p, &book, &[head(Some("b"), "戦士")]);
        assert_eq!(p.placements, before.placements);
        // 空にすると列が消える。読めない字は残して知らせる。前の版の見出しは、名前のあとのジョブを読む
        let edits = [head(Some("c"), ""), head(Some("a"), "なにか"), head(Some("b"), "ST 戦士"), head(None, "だれか")];
        let e = apply_heads(&mut p, &book, &edits);
        assert_eq!((e.removed, e.changed, e.warnings.len(), e.kept.len()), (1, 0, 2, 2));
        assert_eq!(names(&p), ["ナイト", "戦士", "忍者"]);
        // 最後の1つは消えない
        let all: Vec<HeadEdit> = p.members.iter().map(|m| head(Some(&m.id), "")).collect();
        let e = apply_heads(&mut p, &book, &all);
        assert_eq!((names(&p), e.warnings.len(), e.kept.len()), (vec!["忍者".to_string()], 1, 0));
    }
}
