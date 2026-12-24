//! コメントのタブの形と、人の編集の当て方。

use super::*;

pub const COMMENT_HEADERS: [&str; 8] = ["ID", "時刻", "メンバー", "対象", "内容", "書いた人", "返信", "返信先"];
pub const C_ID: usize = 0;
pub const C_TIME: usize = 1;
pub const C_MEMBER: usize = 2;
pub const C_TARGET: usize = 3;
pub const C_BODY: usize = 4;
pub const C_AUTHOR: usize = 5;
/// 人が返信を書く欄。いつも空で書き出し、書かれたものは次の同期で返信の行になる
pub const C_REPLY: usize = 6;
/// 返信先のコメントの ID（非表示）
pub const C_REPLY_TO: usize = 7;
pub const EVERYONE: &str = "全体";
/// 「書いた人」が空のコメントの書き手
pub(super) const SHEET_AUTHOR: &str = "スプレッドシート";

/// コメントの表の1行（[`COMMENT_HEADERS`] の列）
pub fn comment_row(plan: &Plan, book: &SkillBook, c: &Comment) -> [String; 8] {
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
    [c.id.clone(), time, member, target, c.body.clone(), c.author.clone(), String::new(), c.reply_to.clone().unwrap_or_default()]
}

/// コメントの行の「時刻」「メンバー」から、コメントの対象を決める。
fn comment_target(plan: &Plan, time: Option<f32>, member: &str) -> CommentTarget {
    let member_id = plan.members.iter().find(|m| m.name == member).map(|m| m.id.clone());
    match (member_id, time) {
        (Some(m), Some(t)) => CommentTarget::Member { member: m, time: t },
        (Some(m), None) => CommentTarget::Member { member: m, time: 0.0 },
        (None, Some(t)) => match plan.events.iter().find(|e| (e.time - t).abs() < 0.6) {
            Some(e) => CommentTarget::Event(e.id.clone()),
            None => CommentTarget::Time(t),
        },
        (None, None) => CommentTarget::Plan,
    }
}

/// コメントのタブの列（見えている列と、書き出したときの値の隠し列）
pub const COMMENT_SNAP_HEADERS: [&str; 4] = ["書き出し:時刻", "書き出し:メンバー", "書き出し:内容", "書き出し:書いた人"];

/// コメントのタブの、人の編集を正本のプランに当てる（docs/specs/sheet-sync.md の 5.2）。
///
/// - ID のある行: 隠し列（書き出したときの値）と比べて、直したところだけ当てる。内容を空にしたら削除。時刻・メンバーを直したら対象を付け直す
/// - ID のない行と、行ごとコピーして直した行: 内容があれば新しいコメント
/// - 「返信」の欄に書いた: その行のコメントへの返信を足す
/// - 正本にあるのに、タブから行ごと消えたコメント: 削除
///
/// 列は1行目の名前で探す。見つからなければ Err（理由）
pub fn apply_comment_edits(plan: &mut Plan, grid: &Grid) -> Result<SheetEdits, String> {
    let mut out = SheetEdits::default();
    let head: Vec<String> = grid.first().map(|r| r.iter().map(cell_str).collect()).unwrap_or_default();
    let find = |h: &str| head.iter().position(|x| x == h);
    let cols: Option<Vec<usize>> = [C_ID, C_TIME, C_MEMBER, C_BODY, C_AUTHOR, C_REPLY_TO]
        .iter()
        .map(|i| &COMMENT_HEADERS[*i])
        .chain(COMMENT_SNAP_HEADERS.iter())
        .map(|h| find(h))
        .collect();
    let Some(c) = cols else {
        return Err("コメントのタブの見出しが見つかりません".into());
    };
    let (c_id, c_time, c_member, c_body, c_author, c_reply) = (c[0], c[1], c[2], c[3], c[4], c[5]);
    // 返信を書く欄は、前の版が書いた表にはない
    let c_answer = find(COMMENT_HEADERS[C_REPLY]);
    let (s_time, s_member, s_body, s_author) = (c[6], c[7], c[8], c[9]);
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
    let skip: Vec<&str> = [C_ID, C_TARGET, C_REPLY_TO].map(|i| COMMENT_HEADERS[i]).into_iter().chain(COMMENT_SNAP_HEADERS).collect();
    let mut answers: Vec<Answer> = Vec::new();
    for (ri, row) in grid.iter().enumerate().skip(1) {
        let owner = owners[ri];
        // 隠し列（書き出したときの値と返信先）のある行
        let hidden = &grid[owner.from.unwrap_or(ri)];
        let mut id = owner.from.map(|j| lines[j].id.clone()).unwrap_or_default();
        let answer = c_answer.map(|c| get(row, c)).unwrap_or_default();
        if !id.is_empty() && !answer.is_empty() {
            answers.push(Answer { row: ri, to: id.clone(), body: answer.clone() });
        }
        if owner.copy {
            if lines[owner.from.unwrap_or(ri)].was.as_ref() == Some(&lines[ri].now) {
                out.warnings.push(format!("コメントの {}行目: 同じコメントが2行あります。元の行と同じなので、足しませんでした", ri + 1));
                continue;
            }
            // コピーして直した行は、新しいコメント
            id.clear();
        }
        let body = get(row, c_body);
        if id.is_empty() {
            if !body.is_empty() {
                let reply = Some(get(row, c_reply)).filter(|r| !r.is_empty());
                adds.push((ri, row.get(c_time).and_then(time_value), get(row, c_member), body, get(row, c_author), reply));
            } else {
                // 書きかけの行（時刻やメンバーだけ）。消さずに残し、内容が書かれたら取り込む
                let reason = if answer.is_empty() {
                    "内容がまだないので、取り込んでいません。内容を書いてください"
                } else {
                    "どのコメントへの返信か分からないので、取り込んでいません。返信したいコメントの行の「返信」の欄に書いてください"
                };
                out.kept.extend(kept_line(IN_COMMENTS, &head, ri, row, &skip, reason));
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
        let target = retarget.then(|| comment_target(plan, time, &member));
        let (body_changed, author) = (body != get(hidden, s_body), get(row, c_author));
        let author_changed = author != get(hidden, s_author);
        let Some(cm) = plan.comments.iter_mut().find(|x| x.id == id) else { continue };
        if let Some(t) = target {
            cm.target = t;
        }
        if body_changed {
            cm.body = body;
        }
        if author_changed {
            cm.author = author;
        }
        if retarget || body_changed || author_changed {
            out.changed += 1;
        }
    }
    // 行ごと消したコメント（返信を消すと返信だけ、返信先を消すと返信はふつうのコメントに）
    let gone: Vec<String> = plan.comments.iter().filter(|x| !seen.contains(&x.id)).map(|x| x.id.clone()).collect();
    for id in gone {
        plan.comments.retain(|x| x.id != id);
        out.removed += 1;
    }
    for (ri, time, member, body, author, reply) in adds {
        let target = comment_target(plan, time, &member);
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
    add_answers(plan, answers, &head, grid, &mut out);
    Ok(out)
}

/// 「返信」の欄に書かれたもの
struct Answer {
    /// 書かれた行
    row: usize,
    /// その行のコメントの ID
    to: String,
    body: String,
}

/// 「返信」の欄に書かれたものを、その行のコメントへの返信として足す（欄は、書き出すときに空に戻る）。
/// 返信先が消されていたら、書いたものを表の下に残す
fn add_answers(plan: &mut Plan, answers: Vec<Answer>, head: &[String], grid: &Grid, out: &mut SheetEdits) {
    let mut done: Vec<(String, String)> = Vec::new();
    for Answer { row, to, body } in answers {
        // 行ごとコピーすると、同じ返信が2つになる
        if done.contains(&(to.clone(), body.clone())) {
            continue;
        }
        if plan.add_reply(&to, SHEET_AUTHOR, &body).is_some() {
            out.added += 1;
        } else {
            out.warnings.push(format!("コメントの {}行目: 返信先のコメントが消されているので、返信「{body}」は足しませんでした", row + 1));
            let others: Vec<&str> = head.iter().map(String::as_str).filter(|h| *h != COMMENT_HEADERS[C_REPLY]).collect();
            let reason = "返信先のコメントが消されているので、取り込んでいません。残すなら「内容」の欄に移すと、新しいコメントになります";
            out.kept.extend(kept_line(IN_COMMENTS, head, row, &grid[row], &others, reason));
        }
        done.push((to, body));
    }
}
