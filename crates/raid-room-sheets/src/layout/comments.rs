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
    let target = if c.reply_to.is_some() { "↳ 返信".to_string() } else { target };
    [c.id.clone(), time, member, target, c.body.clone(), c.author.clone(), String::new(), c.reply_to.clone().unwrap_or_default()]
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
        // オートアタックの区間が近くにあっても、ふつうの攻撃を先に選ぶ
        (None, Some(t)) => match plan.events.iter().filter(|e| (e.time - t).abs() < 0.6).min_by_key(|e| e.is_autos()) {
            Some(e) => CommentTarget::Event(e.id.clone()),
            None => CommentTarget::Time(t),
        },
        (None, None) => CommentTarget::Plan,
    })
}

/// 名前のメンバーの ID。同じ名前がなければ、全角と半角・大文字と小文字の違いは無視して探す（1人に決まるときだけ）
pub(super) fn find_member(plan: &Plan, name: &str) -> Option<String> {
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
/// - 「返信」の欄に書いた: その行のコメントへの返信を足す
/// - 正本にあるのに、タブから行ごと消えたコメント: 削除
/// - 削除したコメントに返信があれば、返信はその下に残す（[`Plan::remove_comment`]）
/// - 時刻・メンバーが読めない: 対象を決めつけず、書かれたまま残して知らせる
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
    if c_answer.is_none()
        && let Some(title) = renamed_reply(&head, c_reply, grid)
    {
        out.warnings.push(
            format!(
                "コメントの見出し「{title}」の列に書いたものは取り込んでいません。返信は「{}」の列に書いてください",
                COMMENT_HEADERS[C_REPLY]
            )
            .into(),
        );
    }
    let (s_time, s_member, s_body, s_author) = (c[6], c[7], c[8], c[9]);
    let c_target = find(COMMENT_HEADERS[C_TARGET]).unwrap_or(usize::MAX);
    let get = |row: &Vec<serde_json::Value>, i: usize| row.get(i).map(cell_str).unwrap_or_default();
    let tenth = |v: Option<f32>| v.map(|t| (t * 10.0).round() as i64);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let time = |row: &Vec<serde_json::Value>, i: usize| tenth(row.get(i).and_then(time_value)).map(|t| t.to_string()).unwrap_or_default();
    let trace = |row: &Vec<serde_json::Value>| Line {
        id: get(row, c_id),
        now: vec![get(row, c_body), time(row, c_time), get(row, c_member), get(row, c_author)],
        was: Some(vec![get(row, s_body), time(row, s_time), get(row, s_member), get(row, s_author)]),
    };
    let trace_all =
        |grid: &Grid| -> Vec<Line> { grid.iter().enumerate().map(|(r, x)| if r == 0 { Line::default() } else { trace(x) }).collect() };
    let restored = unsort_comments(
        plan,
        grid,
        &trace_all(grid),
        [c_body, c_time, c_member, c_author],
        [s_body, s_time, s_member, s_author],
        c_answer,
    )?;
    let grid = match &restored {
        Some((x, notice)) => {
            out.warnings.push(notice.clone());
            out.unsorted.insert(IN_COMMENTS, x.unsorted.clone());
            &x.grid
        }
        None => grid,
    };
    let lines = trace_all(grid);
    // 中身がどの行のものか（並べ替えとコピー）
    let owners = whose(&lines, 0);
    out.adopted.extend(rehomed(&lines, &owners).map(|(r, id)| (IN_COMMENTS, r, id)));
    let mut adds = Vec::new();
    // 内容を空にした・行ごと消したコメント
    let mut gone: Vec<String> = Vec::new();
    let skip: Vec<&str> = [C_ID, C_TARGET, C_REPLY_TO].map(|i| COMMENT_HEADERS[i]).into_iter().chain(COMMENT_SNAP_HEADERS).collect();
    let mut answers: Vec<Answer> = Vec::new();
    for (ri, row) in grid.iter().enumerate().skip(1) {
        let owner = owners[ri];
        // 隠し列（書き出したときの値と返信先）のある行
        let hidden = &grid[owner.from.unwrap_or(ri)];
        let mut id = owner.from.map(|j| lines[j].id.clone()).unwrap_or_default();
        let answer = c_answer.map(|c| get(row, c)).unwrap_or_default();
        let same_copy = owner.copy && lines[owner.from.unwrap_or(ri)].was.as_ref() == Some(&lines[ri].now);
        if owner.copy && !same_copy {
            // コピーして直した行は、新しいコメント
            id.clear();
        }
        if !id.is_empty() && !answer.is_empty() {
            answers.push(Answer { row: ri, to: id.clone(), body: answer.clone() });
        }
        if same_copy {
            out.warnings.push(Notice::row(IN_COMMENTS, ri, "同じコメントが2行あります。元の行と同じなので、追加しませんでした"));
            continue;
        }
        // 新しいコメントと返信を1つの行に書いたら、そのコメントへの返信にする（黙って捨てない）
        let new_answer = if id.is_empty() { answer } else { String::new() };
        let body = get(row, c_body);
        if id.is_empty() {
            if !body.is_empty() {
                match comment_target(plan, &get(row, c_time), row.get(c_time).and_then(time_value), &get(row, c_member)) {
                    Ok(target) => {
                        let reply = Some(get(row, c_reply)).filter(|r| !r.is_empty());
                        adds.push((ri, target, body, get(row, c_author), reply, new_answer));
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
                let mut why = if new_answer.is_empty() {
                    "内容がまだないので、取り込んでいません。内容を書いてください"
                } else {
                    "返信先が分からないので、取り込んでいません。返信したいコメントの行に書いてください"
                };
                if !new_answer.is_empty() {
                    out.warnings.push(Notice::row(
                        IN_COMMENTS,
                        ri,
                        format!("返信先が分からないので、返信「{new_answer}」は取り込んでいません"),
                    ));
                }
                let mut skip = skip.clone();
                if row.get(c_target).is_some_and(|v| !cell_str(v).is_empty()) {
                    // 隣の「対象」に書いた。アプリが書く列だが、書いた文が消えないように残す
                    skip.retain(|h| *h != COMMENT_HEADERS[C_TARGET]);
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
            gone.push(id);
            continue;
        }
        let time = row.get(c_time).and_then(time_value);
        let member = get(row, c_member);
        let unreadable = time.is_none() && !get(row, c_time).is_empty();
        let retarget = unreadable || tenth(time) != tenth(hidden.get(s_time).and_then(time_value)) || member != get(hidden, s_member);
        let target = match retarget.then(|| comment_target(plan, &get(row, c_time), time, &member)).transpose() {
            Ok(t) => t,
            Err(reason) => {
                out.warnings.push(Notice::row(IN_COMMENTS, ri, format!("{}ので、時刻とメンバーは変えていません", reason.0)));
                // 時刻とメンバーはひと組なので、直したほうはどちらも、書かれたまま残す
                let edited = [(COMMENT_HEADERS[C_TIME], c_time, s_time), (COMMENT_HEADERS[C_MEMBER], c_member, s_member)];
                for (key, now, was) in edited {
                    let value = get(row, now);
                    if !value.is_empty() && value != get(hidden, was) {
                        let reason = format!("{}ので、変えていません。{}", reason.0, reason.1);
                        out.kept.push(Kept::Cell { tab: IN_COMMENTS, row: Some(ri), row_id: id.clone(), key: key.into(), value, reason });
                    }
                }
                None
            }
        };
        let (body_changed, author) = (body != get(hidden, s_body), get(row, c_author));
        let author_changed = author != get(hidden, s_author);
        if body_changed {
            plan.edit_comment(&id, &body);
        }
        let Some(cm) = plan.comments.iter_mut().find(|x| x.id == id) else { continue };
        let retargeted = target.is_some();
        if let Some(t) = target {
            cm.target = t;
        }
        if author_changed {
            cm.author = author;
        }
        if retargeted || body_changed || author_changed {
            out.changed += 1;
        }
    }
    gone.extend(plan.comments.iter().filter(|x| !seen.contains(&x.id)).map(|x| x.id.clone()));
    // 返信が残っていれば、元のコメントは「（消されたコメント）」として残る
    let already: Vec<String> = plan.comments.iter().filter(|x| x.is_removed()).map(|x| x.id.clone()).collect();
    for id in &gone {
        plan.remove_comment(id);
    }
    let back = gone.iter().filter(|id| already.contains(id) && plan.comments.iter().any(|x| x.id == **id)).count();
    out.removed += gone.len() - back;
    if back > 0 {
        out.warnings.push("「（消されたコメント）」の行は、返信があるあいだは残ります".to_string().into());
    }
    for (ri, target, body, author, reply, answer) in adds {
        let author = if author.is_empty() { SHEET_AUTHOR.to_string() } else { author };
        let id = plan.add_comment(target, &author, &body);
        if let Some(r) = reply.filter(|r| plan.comments.iter().any(|x| &x.id == r))
            && let Some(cm) = plan.comments.iter_mut().find(|x| x.id == id)
        {
            cm.reply_to = Some(r);
        }
        if !answer.is_empty() {
            answers.push(Answer { row: ri, to: id.clone(), body: answer });
        }
        out.adopted.push((IN_COMMENTS, ri, id));
        out.added += 1;
    }
    plan.fix_replies();
    add_answers(plan, answers, &head, grid, &mut out);
    Ok(out)
}

/// 一部の列だけが並べ替えられていたら、元に戻した表と、その知らせ。
/// `now` と `was` は、`Line::now` の順（内容・時刻・メンバー・書いた人）の、今の値と書き出したときの値の列。`answer` は「返信」の列
fn unsort_comments(
    plan: &Plan,
    grid: &Grid,
    lines: &[Line],
    now: [usize; 4],
    was: [usize; 4],
    answer: Option<usize>,
) -> Result<Option<(Restored, Notice)>, String> {
    let cell = |r: usize, c: usize| grid[r].get(c).cloned().unwrap_or_default();
    // 「返信」の欄は、いつも空で書き出す
    let with_answer = |(r, line): (usize, &Line)| {
        let mut line = line.clone();
        if r > 0 {
            line.now.push(answer.map(|c| cell_str(&cell(r, c))).unwrap_or_default());
            line.was.iter_mut().for_each(|w| w.push(String::new()));
        }
        line
    };
    let lines: Vec<Line> = lines.iter().enumerate().map(with_answer).collect();
    let at: Vec<Option<usize>> = now.into_iter().map(Some).chain([answer]).collect();
    let written = |r: usize, k: usize| was.get(k).map(|c| cell(r, *c)).unwrap_or_default();
    let odd = |r: usize, k: usize| match k {
        1 => lines[r].now[k].is_empty() && !cell_str(&cell(r, now[k])).is_empty(),
        2 => !["", EVERYONE].contains(&lines[r].now[k].as_str()) && find_member(plan, &lines[r].now[k]).is_none(),
        _ => false,
    };
    let columns = Columns { at: &at, free: &[], written: &written, odd: &odd };
    let rule = Block { name: 0, alone: 2, lone: &[1, 3], shifted: &|_| false };
    let Some(x) = unsort_blocks(grid, &lines, &columns, &rule)? else { return Ok(None) };
    let short = |body: &str| {
        let more = if body.chars().count() > 20 { "…" } else { "" };
        format!("「{}{more}」", body.chars().take(20).collect::<String>())
    };
    // 時刻とメンバーは、並べ替えた表ではほかのコメントのもののことがある
    let row = |r: usize| short(&lines[r].now[0]);
    let item = |r: usize, k: usize| {
        let text = if k == 1 { cell_time(&cell(r, now[1])) } else { lines[r].now[k].clone() };
        format!("{}「{text}」", ["内容", "時刻", "メンバー", "書いた人", "返信"][k])
    };
    let dropped: Vec<String> = dropped_names(&x, &lines, &rule, now[0]).iter().map(|b| short(b)).collect();
    let notice = block_notice(("コメント", "コメント"), "「時刻」から「返信」まで", &x.unclear, &dropped, row, item);
    Ok(Some((x, notice)))
}

/// 時刻のセルの、人に見せる形
fn cell_time(v: &serde_json::Value) -> String {
    time_value(v).map_or_else(|| cell_str(v), |t| format_time(t.trunc()))
}

/// 「返信」の見出しが書き換えられていて、その列に何か書いてあれば、今の見出し（「返信」は「返信先」のすぐ左にある）。
/// 前の版の表のその場所に人が足した列とは見分けられないので、返信とはみなさない
fn renamed_reply(head: &[String], c_reply_to: usize, grid: &Grid) -> Option<String> {
    let c = c_reply_to.checked_sub(1)?;
    let ours = COMMENT_HEADERS.iter().chain(&COMMENT_SNAP_HEADERS).any(|h| *h == head[c]);
    let written = grid.iter().skip(1).any(|r| r.get(c).is_some_and(|v| !cell_str(v).is_empty()));
    (!ours && written).then(|| head[c].clone())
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
            out.warnings.push(Notice::row(IN_COMMENTS, row, format!("返信先が消されたので、返信「{body}」は取り込んでいません")));
            let others: Vec<&str> = head.iter().map(String::as_str).filter(|h| *h != COMMENT_HEADERS[C_REPLY]).collect();
            let reason = "返信先が消されたので、取り込んでいません。「内容」に移すと、新しいコメントになります";
            out.kept.extend(kept_line(IN_COMMENTS, head, row, &grid[row], &others, reason));
        }
        done.push((to, body));
    }
}
