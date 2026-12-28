//! 部屋のメンバー（名前とジョブ）の3者の合わせ（docs/specs/sheet-sync.md の 5.12）。通信はしない。
//!
//! 1人ずつ（ID で）、項目ごとに合わせる。両方が同じ項目を違う値に直していたら、シートの値にそろえて知らせる
//! （だれのことかは変わらないので、選んでもらうほどではない）。

use raid_room_core::Person;

/// `base`（前回の同期）から分かれたアプリの `local` と、シートの `remote` を合わせる。返すのは、合わせた人と知らせ
pub fn merge_people(base: &[Person], local: &[Person], remote: &[Person]) -> (Vec<Person>, Vec<String>) {
    fn find<'a>(list: &'a [Person], id: &str) -> Option<&'a Person> {
        list.iter().find(|p| p.id == id)
    }
    let mut notes = Vec::new();
    let mut out: Vec<Person> = Vec::new();
    for r in remote {
        let (b, l) = (find(base, &r.id), find(local, &r.id));
        match (b, l) {
            (Some(b), None) if b == r => {}
            (Some(_), None) => {
                notes.push(format!("「{}」（アプリで外しましたが、シートで直されていたので残しました）", r.name));
                out.push(r.clone());
            }
            (Some(b), Some(l)) => out.push(merge_one(b, l, r, &mut notes)),
            (None, _) => out.push(r.clone()),
        }
    }
    // アプリにだけいる人。アプリで隣にいる人の下に
    let mut left = 0;
    for l in local {
        if let Some(i) = out.iter().position(|p| p.id == l.id) {
            left = i + 1;
            continue;
        }
        match find(base, &l.id) {
            Some(b) if b == l => continue,
            Some(_) => notes.push(format!("「{}」（シートで消されましたが、アプリで直していたので残しました）", l.name)),
            // 2人が別々に足した同じ名前の人は、同じ人
            None if out.iter().any(|p| p.name == l.name) => {
                let same = out.iter_mut().find(|p| p.name == l.name && p.jobs().next().is_none());
                if let Some(p) = same {
                    (p.job, p.subs) = (l.job.clone(), l.subs.clone());
                } else if let Some(p) = out.iter().find(|p| p.name == l.name && l.jobs().next().is_some() && !p.jobs().eq(l.jobs())) {
                    notes.push(told(p, "ジョブ", &job_list(l), &job_list(p)));
                }
                continue;
            }
            None => {}
        }
        out.insert(left.min(out.len()), l.clone());
        left += 1;
    }
    undo_same_names(&mut out, remote, base, &mut notes);
    // 並びは、アプリで並べ替えていればアプリの順
    let order = |list: &[Person], other: &[Person]| -> Vec<String> {
        list.iter().filter(|p| find(other, &p.id).is_some()).map(|p| p.id.clone()).collect()
    };
    if order(local, base) != order(base, local) {
        let mut at = 0;
        let mut key = |p: &Person| {
            at = local.iter().position(|l| l.id == p.id).unwrap_or(at);
            at
        };
        let keys: Vec<usize> = out.iter().map(&mut key).collect();
        let mut both: Vec<(usize, Person)> = keys.into_iter().zip(out).collect();
        both.sort_by_key(|x| x.0);
        out = both.into_iter().map(|x| x.1).collect();
    }
    (out, notes)
}

/// シートの値にそろえた知らせ
fn told(r: &Person, what: &str, mine: &str, theirs: &str) -> String {
    let show = |s: &str| if s.is_empty() { "なし".to_string() } else { s.to_string() };
    let (theirs, mine) = (show(theirs), show(mine));
    format!("「{}」の{what}は、シートでも直されていたので、シートの「{theirs}」にそろえました（アプリでは「{mine}」でした）", r.name)
}

fn job_list(p: &Person) -> String {
    p.jobs().cloned().collect::<Vec<_>>().join("・")
}

fn merge_one(b: &Person, l: &Person, r: &Person, notes: &mut Vec<String>) -> Person {
    let mut out = r.clone();
    if l.name != b.name && l.name != r.name {
        if r.name == b.name { out.name.clone_from(&l.name) } else { notes.push(told(r, "名前", &l.name, &r.name)) }
    }
    // メインとサブは、まとめて1つの項目（片方ずつ合わせると、同じジョブが2つになることがある）
    let jobs = |p: &Person| (p.job.clone(), p.subs.clone());
    if jobs(l) != jobs(b) && jobs(l) != jobs(r) {
        if jobs(r) == jobs(b) {
            (out.job, out.subs) = jobs(l);
        } else {
            notes.push(told(r, "ジョブ", &job_list(l), &job_list(r)));
        }
    }
    out
}

/// 合わせたら同じ名前の人が2人になったとき、名前を直す前に戻す（出欠は名前で結ぶので、取り違える）
fn undo_same_names(out: &mut [Person], remote: &[Person], base: &[Person], notes: &mut Vec<String>) {
    while let Some(i) = (0..out.len()).rev().find(|i| {
        let p = &out[*i];
        let old = remote.iter().chain(base).find(|x| x.id == p.id);
        old.is_some_and(|o| o.name != p.name) && out.iter().any(|x| x.id != p.id && x.name == p.name)
    }) {
        let Some(old) = remote.iter().chain(base).find(|x| x.id == out[i].id).map(|p| p.name.clone()) else { break };
        notes.push(format!("「{}」という名前の人がもういるので、「{old}」の名前は変えませんでした", out[i].name));
        out[i].name = old;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, name: &str, jobs: &[&str]) -> Person {
        let mut p = Person { id: id.into(), name: name.into(), ..Default::default() };
        p.set_jobs(jobs.iter().map(|j| j.to_string()).collect());
        p
    }

    #[test]
    fn both_sides_are_kept() {
        let base = [p("1", "MT", &["ナイト"]), p("2", "ST", &[]), p("3", "H1", &[])];
        let local = [p("1", "タンク", &["ナイト"]), p("3", "H1", &[]), p("a", "D1", &["忍者"])];
        let remote = [p("1", "MT", &["戦士", "ナイト"]), p("2", "ST", &[]), p("3", "H1", &[]), p("s", "D2", &[])];
        let (out, notes) = merge_people(&base, &local, &remote);
        assert_eq!(out, [p("1", "タンク", &["戦士", "ナイト"]), p("3", "H1", &[]), p("a", "D1", &["忍者"]), p("s", "D2", &[])]);
        assert!(notes.is_empty(), "{notes:?}");
        // もう一度合わせても同じ
        assert_eq!(merge_people(&out, &out, &out), (out.clone(), vec![]));
    }

    #[test]
    fn the_sheet_wins_and_says_so() {
        let base = [p("1", "MT", &["ナイト"]), p("2", "ST", &[]), p("3", "H1", &[])];
        let local = [p("1", "あ", &["戦士"]), p("3", "H1", &["学者"])];
        let remote = [p("1", "い", &["暗黒騎士"]), p("2", "ST", &["戦士"])];
        let (out, notes) = merge_people(&base, &local, &remote);
        assert_eq!(out, [p("1", "い", &["暗黒騎士"]), p("3", "H1", &["学者"]), p("2", "ST", &["戦士"])]);
        assert_eq!(notes.len(), 4, "{notes:?}");
    }

    /// 名前は重ねない。2人が別々に足した同じ名前の人は、1人にする
    #[test]
    fn names_stay_unique() {
        let base = [p("1", "MT", &[]), p("2", "ST", &[])];
        let local = [p("1", "D1", &[]), p("2", "ST", &[]), p("a", "H1", &["学者"])];
        let remote = [p("1", "MT", &[]), p("2", "ST", &[]), p("s", "D1", &[]), p("t", "H1", &[])];
        let (out, notes) = merge_people(&base, &local, &remote);
        assert_eq!(out, [p("1", "MT", &[]), p("2", "ST", &[]), p("s", "D1", &[]), p("t", "H1", &["学者"])]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        // 名前の入れ替えは、そのまま通る
        let swapped = [p("1", "ST", &[]), p("2", "MT", &[])];
        assert_eq!(merge_people(&base, &swapped, &base), (swapped.to_vec(), vec![]));
        // 並べ替えも
        let moved = [p("2", "ST", &[]), p("1", "MT", &[])];
        assert_eq!(merge_people(&base, &moved, &base).0, moved);
    }

    /// 2台で同じ人を別々に足したら1人にし、捨てたジョブを知らせる
    #[test]
    fn the_same_new_person_with_another_job_is_told() {
        let sheet = [p("s", "D1", &["忍者"])];
        let merge = |jobs: &[&str]| merge_people(&[], &[p("a", "D1", jobs)], &sheet);
        let (out, notes) = merge(&["侍", "竜騎士"]);
        assert_eq!(out, sheet);
        assert_eq!(
            notes,
            ["「D1」のジョブは、シートでも直されていたので、シートの「忍者」にそろえました（アプリでは「侍・竜騎士」でした）"]
        );
        assert_eq!(merge(&["忍者"]), (sheet.to_vec(), vec![]));
        assert_eq!(merge(&[]), (sheet.to_vec(), vec![]));
    }
}
