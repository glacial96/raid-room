//! コメントのタブの形と、人の編集の当て方。

use super::*;

pub const COMMENT_HEADERS: [&str; 7] = ["ID", "時刻", "メンバー", "対象", "内容", "書いた人", "返信先"];
pub const EVERYONE: &str = "全体";
/// 「書いた人」が空のコメントの書き手
pub(super) const SHEET_AUTHOR: &str = "スプレッドシート";

/// コメントの表の1行（ID列を含む7列。最後の列は返信先のコメントの ID）
pub fn comment_row(plan: &Plan, book: &SkillBook, c: &Comment) -> [String; 7] {
    let member_name = |id: &str| plan.member(id).map(|m| m.name.clone()).unwrap_or_default();
    let (time, member, target) = match &c.target {
        CommentTarget::Event(id) => match plan.event(id) {
            Some(e) => (format_time(e.time), EVERYONE.to_string(), e.name.clone()),
            None => (String::new(), EVERYONE.to_string(), "（削除された攻撃）".into()),
        },
        CommentTarget::Placement(id) => match plan.placement(id) {
            Some(p) => (format_time(p.time), member_name(&p.member_id), book.get(&p.skill_id).map(|s| s.name.clone()).unwrap_or_default()),
            None => (String::new(), String::new(), "（削除されたスキル）".into()),
        },
        CommentTarget::Member { member, time } => (format_time(*time), member_name(member), "メモ".into()),
        CommentTarget::Time(t) => (format_time(*t), EVERYONE.to_string(), "時刻".into()),
        CommentTarget::Plan => (String::new(), EVERYONE.to_string(), "プラン全体".into()),
    };
    let target = if c.reply_to.is_some() { format!("↳ 返信（{target}）") } else { target };
    [c.id.clone(), time, member, target, c.body.clone(), c.author.clone(), c.reply_to.clone().unwrap_or_default()]
}

/// コメントの行の「時刻」「メンバー」から、コメントの対象を決める。
/// 読めなければ、別の対象にせずに Err（理由（「ので、…」と続ける）, 直し方）
fn comment_target(plan: &Plan, time_text: &str, time: Option<f32>, member: &str) -> Result<CommentTarget, (String, &'static str)> {
    let member_id = match member {
        "" | EVERYONE => None,
        name => Some(
            find_member(plan, name)
                .ok_or_else(|| (format!("「{name}」というメンバーがいない"), "メンバーを1人だけ選ぶか、「全体」にしてください"))?,
        ),
    };
    if time.is_none() && !time_text.is_empty() {
        return Err((format!("時刻「{time_text}」が読めない"), "1:23 のように書いてください"));
    }
    Ok(match (member_id, time) {
        (Some(member), Some(time)) => CommentTarget::Member { member, time },
        (Some(_), None) => {
            return Err(("時刻がない".into(), "1:23 のように書いてください"));
        }
        (None, Some(t)) => match plan.events.iter().find(|e| (e.time - t).abs() < 0.6) {
            Some(e) => CommentTarget::Event(e.id.clone()),
            None => CommentTarget::Time(t),
        },
        (None, None) => CommentTarget::Plan,
    })
}

/// 名前のメンバーの ID。同じ名前がなければ、全角と半角・大文字と小文字の違いは無視して探す（1人に決まるときだけ）
fn find_member(plan: &Plan, name: &str) -> Option<String> {
    if let Some(m) = plan.members.iter().find(|m| m.name == name) {
        return Some(m.id.clone());
    }
    let plain = |s: &str| -> String {
        let half = |c: char| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            _ => c,
        };
        s.trim().chars().map(half).collect::<String>().to_lowercase()
    };
    let mut alike = plan.members.iter().filter(|m| plain(&m.name) == plain(name));
    alike.next().filter(|_| alike.next().is_none()).map(|m| m.id.clone())
}

/// コメントのタブの列（見えている列と、書き出したときの値の隠し列）
pub const COMMENT_SNAP_HEADERS: [&str; 4] = ["書き出し:時刻", "書き出し:メンバー", "書き出し:内容", "書き出し:書いた人"];

/// コメントのタブの、人の編集を正本のプランに当てる（docs/specs/sheet-sync.md の 5.2）。
///
/// - ID のある行: 隠し列（書き出したときの値）と比べて、直したところだけ当てる。内容を空にしたら削除。時刻・メンバーを直したら対象を付け直す
/// - ID のない行と、行ごとコピーして直した行: 内容があれば新しいコメント
/// - 正本にあるのに、タブから行ごと消えたコメント: 削除
/// - 時刻・メンバーが読めない: 対象を決めつけず、書かれたまま残して知らせる
///
/// 列は1行目の名前で探す。見つからなければ Err（理由）
pub fn apply_comment_edits(plan: &mut Plan, grid: &Grid) -> Result<SheetEdits, String> {
    let mut out = SheetEdits::default();
    let head: Vec<String> = grid.first().map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
    let find = |h: &str| head.iter().position(|x| x == h);
    let cols: Option<Vec<usize>> =
        [COMMENT_HEADERS[0], COMMENT_HEADERS[1], COMMENT_HEADERS[2], COMMENT_HEADERS[4], COMMENT_HEADERS[5], COMMENT_HEADERS[6]]
            .iter()
            .chain(COMMENT_SNAP_HEADERS.iter())
            .map(|h| find(h))
            .collect();
    let Some(c) = cols else {
        return Err("コメントのタブの見出しが見つかりません".into());
    };
    let (c_id, c_time, c_member, c_body, c_author, c_reply) = (c[0], c[1], c[2], c[3], c[4], c[5]);
    let (s_time, s_member, s_body, s_author) = (c[6], c[7], c[8], c[9]);
    let c_target = find(COMMENT_HEADERS[3]).unwrap_or(usize::MAX);
    let get = |row: &Vec<serde_json::Value>, i: usize| row.get(i).map(cell_str).unwrap_or_default();
    let tenth = |v: Option<f32>| v.map(|t| (t * 10.0).round() as i64);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let time = |row: &Vec<serde_json::Value>, i: usize| tenth(row.get(i).and_then(time_value)).map(|t| t.to_string()).unwrap_or_default();
    let trace = |row: &Vec<serde_json::Value>| Line {
        id: get(row, c_id),
        now: vec![get(row, c_body), time(row, c_time), get(row, c_member), get(row, c_author)],
        was: Some(vec![get(row, s_body), time(row, s_time), get(row, s_member), get(row, s_author)]),
    };
    let lines: Vec<Line> = grid.iter().enumerate().map(|(r, x)| if r == 0 { Line::default() } else { trace(x) }).collect();
    // 中身がどの行のものか（並べ替えとコピー）
    let owners = whose(&lines, 0);
    out.adopted.extend(rehomed(&lines, &owners).map(|(r, id)| (IN_COMMENTS, r, id)));
    let mut adds = Vec::new();
    let skip: Vec<&str> = [COMMENT_HEADERS[0], COMMENT_HEADERS[3], COMMENT_HEADERS[6]].into_iter().chain(COMMENT_SNAP_HEADERS).collect();
    for (ri, row) in grid.iter().enumerate().skip(1) {
        let owner = owners[ri];
        // 隠し列（書き出したときの値と返信先）のある行
        let hidden = &grid[owner.from.unwrap_or(ri)];
        let mut id = owner.from.map(|j| lines[j].id.clone()).unwrap_or_default();
        if owner.copy {
            if lines[owner.from.unwrap_or(ri)].was.as_ref() == Some(&lines[ri].now) {
                out.warnings.push(Notice::row(IN_COMMENTS, ri, "同じコメントが2行あります。元の行と同じなので、足しませんでした"));
                continue;
            }
            // コピーして直した行は、新しいコメント
            id.clear();
        }
        let body = get(row, c_body);
        if id.is_empty() {
            if !body.is_empty() {
                match comment_target(plan, &get(row, c_time), row.get(c_time).and_then(time_value), &get(row, c_member)) {
                    Ok(target) => {
                        let reply = Some(get(row, c_reply)).filter(|r| !r.is_empty());
                        adds.push((ri, target, body, get(row, c_author), reply));
                    }
                    Err(reason) => {
                        out.warnings.push(Notice::row(IN_COMMENTS, ri, format!("{}ので、取り込んでいません", reason.0)));
                        out.kept.extend(kept_line(
                            IN_COMMENTS,
                            &head,
                            ri,
                            row,
                            &skip,
                            format!("{}ので、取り込んでいません。{}", reason.0, reason.1),
                        ));
                    }
                }
            } else {
                // 書きかけの行（時刻やメンバーだけ）。消さずに残し、内容が書かれたら取り込む
                let mut why = "内容がまだないので、取り込んでいません。内容を書いてください";
                let mut skip = skip.clone();
                if row.get(c_target).is_some_and(|v| !cell_str(v).is_empty()) {
                    // 隣の「対象」に書いた。アプリが書く列だが、書いた文が消えないように残す
                    skip.retain(|h| *h != COMMENT_HEADERS[3]);
                    why = "取り込んでいません。文は「内容」の列に書いてください";
                    out.warnings.push(Notice::row(IN_COMMENTS, ri, "内容がないので、取り込んでいません"));
                }
                out.kept.extend(kept_line(IN_COMMENTS, &head, ri, row, &skip, why));
            }
            continue;
        }
        seen.insert(id.clone());
        if plan.comments.iter().all(|x| x.id != id) {
            continue; // ほかで消されたコメント
        }
        if body.is_empty() {
            plan.comments.retain(|x| x.id != id);
            out.removed += 1;
            continue;
        }
        let time = row.get(c_time).and_then(time_value);
        let member = get(row, c_member);
        let retarget = tenth(time) != tenth(hidden.get(s_time).and_then(time_value)) || member != get(hidden, s_member);
        let target = match retarget.then(|| comment_target(plan, &get(row, c_time), time, &member)).transpose() {
            Ok(t) => t,
            Err(reason) => {
                out.warnings.push(Notice::row(IN_COMMENTS, ri, format!("{}ので、時刻とメンバーは変えていません", reason.0)));
                // 時刻とメンバーはひと組なので、直したほうはどちらも、書かれたまま残す
                let edited = [(COMMENT_HEADERS[1], c_time, s_time), (COMMENT_HEADERS[2], c_member, s_member)];
                for (key, now, was) in edited {
                    let value = get(row, now);
                    if !value.is_empty() && value != get(hidden, was) {
                        let reason = format!("{}ので、変えていません。{}", reason.0, reason.1);
                        out.kept.push(Kept::Cell { row_id: id.clone(), key: key.into(), value, reason });
                    }
                }
                None
            }
        };
        let (body_changed, author) = (body != get(hidden, s_body), get(row, c_author));
        let author_changed = author != get(hidden, s_author);
        let Some(cm) = plan.comments.iter_mut().find(|x| x.id == id) else { continue };
        let retargeted = target.is_some();
        if let Some(t) = target {
            cm.target = t;
        }
        if body_changed {
            cm.body = body;
        }
        if author_changed {
            cm.author = author;
        }
        if retargeted || body_changed || author_changed {
            out.changed += 1;
        }
    }
    // 行ごと消したコメント（返信を消すと返信だけ、返信先を消すと返信はふつうのコメントに）
    let gone: Vec<String> = plan.comments.iter().filter(|x| !seen.contains(&x.id)).map(|x| x.id.clone()).collect();
    for id in gone {
        plan.comments.retain(|x| x.id != id);
        out.removed += 1;
    }
    for (ri, target, body, author, reply) in adds {
        let author = if author.is_empty() { SHEET_AUTHOR.to_string() } else { author };
        let id = plan.add_comment(target, &author, &body);
        if let Some(r) = reply.filter(|r| plan.comments.iter().any(|x| &x.id == r))
            && let Some(cm) = plan.comments.iter_mut().find(|x| x.id == id)
        {
            cm.reply_to = Some(r);
        }
        out.adopted.push((IN_COMMENTS, ri, id));
        out.added += 1;
    }
    plan.fix_replies();
    Ok(out)
}
