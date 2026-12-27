//! 軽減表の攻撃の行と、足したチェックの、人の編集をプランに当てる（docs/specs/sheet-sync.md の 5.2）。

use super::*;

/// 足す攻撃（書かれていた行, 名前, 時刻, 区間の長さと回数, 区分, 種類, 区分と種類の欄の写し, チェックもあるか）
pub(super) type NewEvent = (usize, String, f32, Option<Autos>, (bool, bool), DamageType, Vec<(String, String)>, bool);

/// 足す配置（メンバー, スキル, どこに, 対象）
pub(super) type Add = (String, String, At, Option<String>);

/// チェックを足したところ
#[derive(Clone)]
pub(super) enum At {
    /// 時刻だけの行
    Time(f32),
    /// 攻撃の行（攻撃の ID, 行の時刻）
    Event(String, f32),
    /// 攻撃を足した行（0始まり）
    NewEvent(usize),
}

/// 攻撃の行で人が直した項目
#[derive(Debug, Default)]
pub(super) struct EventEdit {
    pub name: Option<String>,
    /// 書き出したときの名前の欄
    pub was: String,
    pub time: Option<f32>,
    pub tag: Option<(bool, bool)>,
    pub damage_type: Option<DamageType>,
}

impl EventEdit {
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.time.is_none() && self.tag.is_none() && self.damage_type.is_none()
    }
}

/// 消した攻撃の行に足したチェックを置く時刻（攻撃があるときは `Plan::lead_time`）
pub(super) fn before(t: f32) -> f32 {
    t - LEAD
}

/// 名前の欄を、オートアタックの区間として読む。`run` は、もう区間の行（写した行を含む）か。
/// ふつうの攻撃は、終わりがあるか「オートアタック」のときだけ（「ノックバック（2回）」は攻撃の名前）
pub(super) fn run_label(text: &str, run: bool) -> Option<AutosLabel> {
    parse_label(text).filter(|l| run || l.end.is_some() || l.name == AUTO_ATTACK)
}

/// 書き出したときの欄が区間なら、その長さと回数（写した行の長さに使う）
pub(super) fn shown_autos(was: &EventSnap) -> Option<Autos> {
    let l = parse_label(&was.name).filter(|_| was.tag == TAG_AUTOS)?;
    Some(Autos { secs: l.end.map_or(0.0, |end| tenth(end - was.time.floor()).max(0.0)), count: l.count })
}

/// 区間として書いた（`run`: もう区間の行）名前の欄 `text` が読めないときの、理由と直し方。区間として読む所は、どこも先にこれを通す。`was` は書き出したときの欄、`start` は区間の始まり
pub(super) fn unreadable_autos(text: &str, run: bool, was: Option<&str>, start: f32) -> Option<(&'static str, &'static str)> {
    match run_label(text, run) {
        Some(l) => {
            let same = l.end == was.and_then(parse_label).and_then(|w| w.end);
            l.end.is_some_and(|end| !same && end < start.floor()).then_some(("終わりが始まりより前なので", ""))
        }
        // 名前だけに直したものは、名前の直し
        None => ((run || text.starts_with(AUTO_ATTACK)) && text.contains(['〜', '～', '~', '回']))
            .then_some(("終わりと回数が読めないので", "「オートアタック（〜2:01、12回）」の形で書いてください")),
    }
}

/// 名前の欄に書いた文字を、名前と区間の長さ・回数に。`now` は今の長さと回数、`was` は書き出したときの欄、`start` は区間の始まり。
/// 長さを変えるのは、終わりを書き直したときだけ（欄には秒より下を出さないので、いつも読むと縮む。時間を直したときは、区間ごと動く）
pub(super) fn typed_name(text: &str, now: Option<Autos>, was: Option<&str>, start: f32) -> (String, Option<Autos>) {
    // 「（〜2:01、12回）」を消して名前だけにしても、区間のまま
    let Some(l) = run_label(text, now.is_some()) else { return (text.to_string(), now) };
    let secs = now.map_or(0.0, |a| a.secs);
    let shown = was.and_then(parse_label).and_then(|w| w.end);
    let typed = l.end.filter(|end| Some(*end) != shown && (now.is_none() || *end != (start + secs).floor()));
    let secs = typed.map(|end| tenth(end - start)).filter(|s| *s >= 0.0).unwrap_or(secs);
    (l.name, Some(Autos { secs, count: l.count }))
}

/// 攻撃の直しを当てる。動かした攻撃の時刻（前, 後）を `memo_moves` に足す
pub(super) fn apply_event_edits(plan: &mut Plan, edits: Vec<(String, EventEdit)>, memo_moves: &mut Vec<(f32, f32)>, out: &mut SheetEdits) {
    for (id, edit) in edits {
        let Some(e) = plan.event(&id).cloned() else { continue };
        if edit.name.as_deref() == Some("") {
            plan.remove_event(&id);
            out.removed += 1;
            continue;
        }
        let mut changed = false;
        if let Some(t) = edit.time
            && plan.move_event(&id, t)
        {
            memo_moves.push((e.time, t));
            changed = true;
        }
        if let Some(ev) = plan.event_mut(&id) {
            if let Some(n) = edit.name.filter(|n| *n != ev.label()) {
                (ev.name, ev.autos) = match ev.raidwide || ev.tankbuster {
                    true => (n, None),
                    false => typed_name(&n, ev.autos, Some(&edit.was), ev.time),
                };
                changed = true;
            }
            if let Some((rw, tb)) = edit.tag
                && (ev.raidwide, ev.tankbuster) != (rw, tb)
            {
                (ev.raidwide, ev.tankbuster) = (rw, tb);
                changed = true;
            }
            if let Some(t) = edit.damage_type.filter(|t| *t != ev.damage_type) {
                ev.damage_type = t;
                changed = true;
            }
        }
        if changed {
            out.changed += 1;
        }
    }
}

/// 攻撃を足す。`named` は、名前を書いて攻撃にした時刻だけの行（何行目か, もう入っていた配置）。返すのは、行（0始まり）→ そこに書かれた攻撃
pub(super) fn add_events(
    plan: &mut Plan,
    new_events: Vec<NewEvent>,
    named: Vec<(usize, Vec<String>)>,
    out: &mut SheetEdits,
) -> HashMap<usize, String> {
    let mut row_events: HashMap<usize, String> = HashMap::new();
    for (ri, name, t, autos, (rw, tb), ty, marks, checked) in new_events {
        if let Some(same) = plan.events.iter().find(|e| e.name == name && (e.time - t).abs() < 0.05) {
            row_events.insert(ri, same.id.clone());
            let time = format_time(t);
            out.warnings.push(Notice::row(
                IN_MITIGATION,
                ri,
                format!("{time} に同じ名前の攻撃「{name}」がもうあるので、追加しませんでした"),
            ));
            out.kept.push(Kept::Row {
                row: ri,
                time_text: String::new(),
                name,
                phase: String::new(),
                cells: marks,
                reason: format!(
                    "{time} に同じ攻撃があります{}。別の攻撃なら、名前を変えて時間を書いてください",
                    if checked { "（チェックは取り込みました）" } else { "" }
                ),
            });
            continue;
        }
        let id = plan.add_event(&name, t, ty);
        if let Some(e) = plan.event_mut(&id) {
            (e.raidwide, e.tankbuster) = (rw, tb);
            e.autos = autos;
        }
        row_events.insert(ri, id.clone());
        out.adopted.push((IN_MITIGATION, ri, id));
        out.added += 1;
    }
    for (ri, pids) in named {
        let Some(e) = row_events.get(&ri).and_then(|id| plan.event(id)).cloned() else { continue };
        for pid in &pids {
            if let Some(p) = plan.placement_mut(pid).filter(|p| p.event.is_none() && (p.time - e.time).abs() < 0.05) {
                p.event = Some(e.id.clone());
            }
        }
    }
    row_events
}

/// 足したチェックの配置を足す。攻撃の行のものは、その攻撃に結び付ける
pub(super) fn add_checks(plan: &mut Plan, adds: Vec<Add>, row_events: &HashMap<usize, String>, out: &mut SheetEdits) {
    for (m, sk, at, target) in adds {
        let event = match &at {
            At::Time(_) => None,
            At::Event(id, _) => plan.event(id),
            At::NewEvent(ri) => row_events.get(ri).and_then(|id| plan.event(id)),
        };
        let t = match (&at, event) {
            (_, Some(e)) => plan.lead_time(e),
            (At::Time(t), None) => tenth(*t),
            (At::Event(_, t), None) => tenth(before(*t)),
            (At::NewEvent(_), None) => continue,
        };
        // もう一度当てたときに二重に足さない（同じ攻撃に結び付けたものは、前の攻撃が動いて置く時刻が変わっていても同じもの）
        let event = event.map(|e| e.id.clone());
        let same =
            |p: &raid_room_core::Placement| (p.time - t).abs() < if event.is_some() && p.event == event { LEAD + 0.05 } else { 0.05 };
        if !plan.placements.iter().any(|p| p.member_id == m && p.skill_id == sk && same(p)) {
            let id = match &event {
                Some(e) => plan.add_placement_for(&m, &sk, e).unwrap_or_default(),
                None => plan.add_placement(&m, &sk, t),
            };
            if let Some(p) = plan.placement_mut(&id) {
                p.target = target;
            }
            out.added += 1;
        }
    }
}
