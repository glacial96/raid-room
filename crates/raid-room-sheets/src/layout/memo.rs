//! 軽減表の「メモ」の列と、1人1列の「○○のメモ」の列（docs/specs/sheet-sync.md の 5.2）。アプリのコメントを、対象の行に書き、人の編集を読む。
//!
//! 1つのセルは、コメント1件の本文そのもの（改行も）。だれへのものかは列、何へのものかは行で決まるので、文を読み解かない。
//! 同じセルに当たる2件目からと返信は、セルのメモに書いて見せるだけ（直すのはアプリで）。

use super::comments::SHEET_AUTHOR;
use super::*;

/// 1人のメモの列の印の頭（後ろに枠の ID）
const NOTE_KEY: &str = "memo:";

/// 1人のメモの列の印
pub fn note_key(member: &str) -> String {
    format!("{NOTE_KEY}{member}")
}

/// 列の印が、メモの列のものか。攻撃へのメモなら Some(None)、1人のメモなら Some(枠の ID)
pub fn memo_owner(key: &str) -> Option<Option<&str>> {
    if key == FIXED_KEYS[COL_MEMO] { Some(None) } else { key.strip_prefix(NOTE_KEY).map(Some) }
}

/// セルに書いたコメント
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoSnap {
    #[serde(rename = "i")]
    pub id: String,
    #[serde(rename = "t")]
    pub text: String,
}

/// メモの1つのセル
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Memo {
    pub shown: Option<MemoSnap>,
    /// セルに出しきれないもの（2件目からと、返信）
    pub more: String,
}

fn clean(s: &str) -> String {
    s.replace("\r\n", "\n").trim().to_string()
}

/// コメントを書く行を足すための時刻（攻撃の行に書けるなら None）
pub(super) fn memo_time(plan: &Plan, c: &Comment) -> Option<f32> {
    let t = match c.target {
        CommentTarget::Time(t) | CommentTarget::Member { time: t, .. } => t,
        _ => return None,
    };
    (c.reply_to.is_none() && event_near(plan, t).is_none()).then_some(t)
}

/// その時刻の行に当たる攻撃（「コメント」のタブと同じ近さ）
fn event_near(plan: &Plan, t: f32) -> Option<&BossEvent> {
    let gap = |e: &&BossEvent| (e.time - t).abs();
    plan.events.iter().filter(|e| gap(e) < 0.6).min_by(|a, b| gap(a).total_cmp(&gap(b)))
}

/// 行ごとの、メモの列に書くもの（列の印 → セル）
pub(super) fn row_memos(
    plan: &Plan,
    book: &SkillBook,
    rows: &[Row],
    placement_cell: &HashMap<String, (String, String)>,
) -> Vec<BTreeMap<String, Memo>> {
    let at = |id: &str| rows.iter().position(|r| r.id == id);
    let at_time = |t: f32| event_near(plan, t).map_or_else(|| free_row_id(t), |e| e.id.clone());
    let mut cells: Vec<BTreeMap<String, Vec<&Comment>>> = vec![BTreeMap::new(); rows.len()];
    // 全体へのものは、いちばん上の戦闘前の行に
    let (whole, others): (Vec<&Comment>, Vec<&Comment>) =
        plan.comments.iter().filter(|c| c.reply_to.is_none()).partition(|c| c.target == CommentTarget::Plan);
    for c in whole.into_iter().chain(others) {
        let (row, member) = match &c.target {
            CommentTarget::Plan => (None, None),
            CommentTarget::Event(id) => (Some(id.clone()), None),
            CommentTarget::Time(t) => (Some(at_time(*t)), None),
            CommentTarget::Member { member, time } => (Some(at_time(*time)), Some(member)),
            CommentTarget::Placement(id) => {
                let p = plan.placement(id);
                let near = || p.map(|p| at_time(p.time)).filter(|r| at(r).is_some());
                (placement_cell.get(id).map(|c| c.0.clone()).or_else(near), p.map(|p| &p.member_id))
            }
        };
        let key = member.filter(|m| plan.member(m).is_some()).map_or_else(|| FIXED_KEYS[COL_MEMO].to_string(), |m| note_key(m));
        let row = row.and_then(|r| at(&r)).unwrap_or(0);
        if let Some(cell) = cells.get_mut(row) {
            cell.entry(key).or_default().push(c);
        }
    }
    let memo = |list: Vec<&Comment>| {
        // 解決済みのものはセルに出さない。上から新しいことを書かれて、消えてしまわないように
        let done = |c: &Comment| c.resolved && c.target == CommentTarget::Plan;
        let first = list.iter().position(|c| !c.is_removed() && !done(c));
        let mut more: Vec<String> = Vec::new();
        let about = |c: &Comment| match &c.target {
            CommentTarget::Placement(id) => plan.placement(id).and_then(|p| book.get(&p.skill_id)).map(|s| format!("（{}）", s.name)),
            _ => None,
        };
        let replies = |c: &Comment| plan.replies_to(&c.id).map(|r| format!("↳ {}", r.line())).collect::<Vec<_>>();
        if let Some(c) = first.map(|i| list[i]) {
            more.extend(about(c));
            more.extend(replies(c));
        }
        for (i, c) in list.iter().enumerate().filter(|(i, _)| Some(*i) != first) {
            debug_assert!(Some(i) != first);
            let mark = if done(c) { "（解決済み）" } else { "" };
            more.push(format!("{mark}{}{}", about(c).unwrap_or_default(), c.line()));
            more.extend(replies(c));
        }
        if !more.is_empty() {
            more.push("（ここを直すのはアプリで）".into());
        }
        let shown = first.map(|i| MemoSnap { id: list[i].id.clone(), text: clean(&list[i].body) });
        Memo { shown, more: more.join("\n") }
    };
    cells.into_iter().map(|row| row.into_iter().map(|(k, list)| (k, memo(list))).collect()).collect()
}

/// 人が直したメモの1つのセル
pub(super) struct MemoEdit {
    /// 書き出したときのもの（人が足した行と、コピーされた行なら None）
    pub was: Option<MemoSnap>,
    pub now: String,
    /// 1人のメモなら、枠の ID
    pub member: Option<String>,
    pub place: MemoPlace,
}

/// メモのある行
#[derive(Clone)]
pub(super) struct MemoPlace {
    /// 攻撃の ID。人が足した攻撃なら、名前と時刻で探す
    pub event: Option<String>,
    pub name: String,
    pub time: f32,
    /// いちばん上の、戦闘前の行（攻撃へのメモは、軽減表の全体へのものになる）
    pub top: bool,
}

/// 人が直したメモを、コメントに当てる。同じものを2回当てても結果は同じ
pub(super) fn apply_memo_edits(plan: &mut Plan, edits: Vec<MemoEdit>, out: &mut SheetEdits) {
    for MemoEdit { was, now, member, place } in edits {
        let now = clean(&now);
        if let Some(was) = was {
            // ほかで消されたコメントなら、直した文を新しいコメントにする
            let there = plan.comments.iter().find(|c| c.id == was.id && !c.is_removed());
            match there {
                Some(c) if !now.is_empty() => {
                    if clean(&c.body) != now {
                        plan.edit_comment(&was.id, &now);
                        out.changed += 1;
                    }
                    continue;
                }
                Some(_) => {
                    plan.remove_comment(&was.id);
                    out.removed += 1;
                    continue;
                }
                None => {}
            }
        }
        if now.is_empty() {
            continue;
        }
        let event = place.event.filter(|id| plan.event(id).is_some()).or_else(|| {
            let same = |x: &&BossEvent| !place.name.is_empty() && x.name == place.name && (x.time - place.time).abs() < 0.05;
            plan.events.iter().find(same).map(|x| x.id.clone())
        });
        let target = match (member, event) {
            (Some(member), _) => CommentTarget::Member { member, time: place.time },
            (None, Some(id)) => CommentTarget::Event(id),
            (None, None) if place.top => CommentTarget::Plan,
            (None, None) => CommentTarget::Time(place.time),
        };
        let same = plan.comments.iter().find(|c| c.reply_to.is_none() && c.target == target && clean(&c.body) == now);
        if let Some(id) = same.filter(|c| c.resolved).map(|c| c.id.clone()) {
            // 解決済みのものと同じことを、もう一度書いた
            plan.set_resolved(&id, false);
            out.changed += 1;
        } else if same.is_none() {
            plan.add_comment(target, SHEET_AUTHOR, &now);
            out.added += 1;
        }
    }
}

/// 時間を直した行の、時刻に付いたコメントを一緒に動かす（`from` の行にあったもの）
pub(super) fn move_memos(plan: &mut Plan, from: f32, to: f32) -> bool {
    let mut moved = false;
    for c in &mut plan.comments {
        if let CommentTarget::Time(t) | CommentTarget::Member { time: t, .. } = &mut c.target
            && (*t - from).abs() < 0.6
        {
            *t = to;
            moved = true;
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::Member;

    fn plan() -> Plan {
        let mut p = Plan { members: vec![Member::with_job("a", "MT", "PLD"), Member::with_job("b", "H1", "WHM")], ..Default::default() };
        p.add_event("連鎖爆印刻", 20.0, DamageType::Magic);
        p.add_event("爆印", 60.0, DamageType::Magic);
        p
    }

    fn cells(p: &Plan) -> Vec<(f32, String, String, String)> {
        let t = build_table(p, &SkillBook::bundled());
        let row = |(r, m): (&Row, &BTreeMap<String, Memo>)| {
            let cell = |(k, m): (&String, &Memo)| (r.time, k.clone(), m.shown.clone().unwrap_or_default().text, m.more.clone());
            m.iter().map(cell).collect::<Vec<_>>()
        };
        t.rows.iter().zip(&t.memos).flat_map(row).collect()
    }

    #[test]
    fn each_comment_goes_to_the_cell_of_what_it_is_about() {
        let mut p = plan();
        let to = CommentTarget::Event(p.events[0].id.clone());
        let c = p.add_comment(to.clone(), "H1", "散開\n西：タンク");
        p.add_reply(&c, "MT", "了解");
        p.add_comment(to, "MT", "MT：外周");
        p.add_comment(CommentTarget::Plan, "MT", "2層の後半から");
        p.add_comment(CommentTarget::Member { member: "a".into(), time: 20.4 }, "MT", "無敵は次に");
        p.add_comment(CommentTarget::Member { member: "b".into(), time: 35.0 }, "H1", "ここでベル");
        let id = p.add_placement("a", "rampart", 59.0);
        p.add_comment(CommentTarget::Placement(id), "MT", "早めに");
        let s = |t: f32, k: &str, a: &str, b: &str| (t, k.to_string(), a.to_string(), b.to_string());
        assert_eq!(
            cells(&p),
            [
                s(PREPULL_TIME, "memo", "2層の後半から", ""),
                s(20.0, "memo", "散開\n西：タンク", "↳ MT：了解\nMT：MT：外周\n（ここを直すのはアプリで）"),
                s(20.0, "memo:a", "無敵は次に", ""),
                s(35.0, "memo:b", "ここでベル", ""),
                s(60.0, "memo:a", "早めに", "（ランパート）\n（ここを直すのはアプリで）"),
            ]
        );
        // 返信の付いたコメントを消すと、次のものが出て、返信は残る
        p.remove_comment(&c);
        let (_, _, shown, more) = cells(&p).into_iter().find(|x| x.0 == 20.0 && x.1 == "memo").unwrap();
        assert_eq!((shown.as_str(), more.as_str()), ("MT：外周", "（消されたコメント）\n↳ MT：了解\n（ここを直すのはアプリで）"));
    }

    /// 解決済みのものはセルに出さず、セルのメモで見せる。空いたセルに書いたものは、新しいコメントになる
    #[test]
    fn resolved_notes_are_not_overwritten() {
        let mut p = plan();
        let a = p.add_comment(CommentTarget::Plan, "MT", "2層の後半から");
        p.set_resolved(&a, true);
        let c = cells(&p).remove(0);
        assert_eq!((c.2.as_str(), c.3.as_str()), ("", "（解決済み）MT：2層の後半から\n（ここを直すのはアプリで）"));
        p.add_comment(CommentTarget::Plan, "D1", "南東でいい？");
        let c = cells(&p).remove(0);
        assert_eq!((c.2.as_str(), c.3.as_str()), ("南東でいい？", "（解決済み）MT：2層の後半から\n（ここを直すのはアプリで）"));
        let place = || MemoPlace { event: None, name: String::new(), time: PREPULL_TIME, top: true };
        let mut write = |was: Option<&MemoSnap>, now: &str| {
            p.set_resolved(&a, true);
            let edit = MemoEdit { was: was.cloned(), now: now.into(), member: None, place: place() };
            apply_memo_edits(&mut p, vec![edit], &mut SheetEdits::default());
            (p.open_notes(), p.comments.len())
        };
        assert_eq!(write(None, "3層から"), (2, 3), "新しいコメント");
        assert_eq!(write(None, "2層の後半から"), (3, 3), "同じ文なら、未解決に戻す");
        // 書き出したあとに解決済みになったものを、シートで直した
        let was = MemoSnap { id: a.clone(), text: "2層の後半から".into() };
        assert_eq!(write(Some(&was), "2層の後半から"), (2, 3));
        assert_eq!(write(Some(&was), "4層から"), (3, 3));
    }

    #[test]
    fn a_cell_is_one_comment() {
        let mut p = plan();
        let event = p.events[0].id.clone();
        let place = |event: Option<&String>, time: f32| MemoPlace { event: event.cloned(), name: String::new(), time, top: time < 0.0 };
        let mut write = |was: Option<&MemoSnap>, now: &str, member: Option<&str>, place: MemoPlace| {
            let mut out = SheetEdits::default();
            let edit = || MemoEdit { was: was.cloned(), now: now.into(), member: member.map(Into::into), place: place.clone() };
            apply_memo_edits(&mut p, vec![edit()], &mut out);
            let once = p.to_json();
            apply_memo_edits(&mut p, vec![edit()], &mut SheetEdits::default());
            assert_eq!(p.to_json(), once, "2回当てても同じ");
            ((out.added, out.changed, out.removed), p.comments.clone())
        };
        let (n, c) = write(None, "散開\nH1：西", None, place(Some(&event), 20.0));
        assert_eq!((n, c[0].body.as_str(), c[0].author.as_str()), ((1, 0, 0), "散開\nH1：西", SHEET_AUTHOR));
        assert_eq!(c[0].target, CommentTarget::Event(event.clone()));
        let was = MemoSnap { id: c[0].id.clone(), text: c[0].body.clone() };
        assert_eq!(write(Some(&was), "集合", None, place(Some(&event), 20.0)).1[0].body, "集合");
        let (_, c) = write(None, "無敵", Some("a"), place(Some(&event), 20.0));
        assert_eq!(c[1].target, CommentTarget::Member { member: "a".into(), time: 20.0 });
        assert_eq!(write(None, "がんばる", None, place(None, -5.0)).1[2].target, CommentTarget::Plan);
        assert_eq!(write(None, "ここ", None, place(None, 33.0)).1[3].target, CommentTarget::Time(33.0));
        assert_eq!(write(Some(&was), "", None, place(Some(&event), 20.0)).0, (0, 0, 1));
        // ほかの人が消していたコメントに書いた文は、なくさない
        assert_eq!(write(Some(&was), "直した", None, place(Some(&event), 20.0)).0, (1, 0, 0));
    }
}
