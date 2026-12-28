//! シートからは意図が読めない書き込み（行のコピー、チェックの列だけの並べ替え）も、同期の前後を比べれば
//! 何が変わったかが必ず出ることを確かめる（docs/specs/sheet-sync.md の 5.13）。

use raid_room_core::Attend;

use super::fake::FakeSheets;
use super::people_tests::copy_row;
use super::race_tests::{App, attack_row, start};
use super::*;
use crate::layout::{COL_NAME, COL_TIME, KEY_ROW};
use crate::schedule_view::S_DATE;
use crate::{Change, plan_changes, schedule_changes};

/// 同期して、軽減表と日程で変わったもの
fn told(a: &mut App, s: &FakeSheets) -> Vec<String> {
    let (plan, days) = (a.plan.clone(), a.schedule.clone());
    a.sync(s);
    let all = plan_changes(&plan, &a.plan, SkillLibrary::bundled().latest()).into_iter().chain(schedule_changes(&days, &a.schedule));
    all.map(|c: Change| c.text()).collect()
}

/// 攻撃の行のコピーで写ったほかの人のチェックが、使う人の名前つきで出る（U195）
#[test]
fn checks_copied_with_a_row_are_told() {
    let (s, mut a, mut b) = start();
    s.edit(|b| {
        let r = attack_row(b, "全体攻撃");
        copy_row(b, "1層", r, r + 1);
        b.tab("1層").put(r + 1, COL_NAME, json!("コピーした攻撃"));
        b.tab("1層").put(r + 1, COL_TIME, json!(90.0 / 1440.0));
    });
    let want = ["追加 コピーした攻撃 1:30", "追加 ナイト リプライザル コピーした攻撃 1:30"];
    assert_eq!(told(&mut a, &s), want);
    assert_eq!(told(&mut b, &s), want, "コピーした人でなくても、同じに出る");
    // 名前を消して取り消すと、残ったチェックが時刻で出る
    s.edit(|b| {
        let r = attack_row(b, "コピーした攻撃");
        b.tab("1層").put(r, COL_NAME, json!(""));
    });
    assert_eq!(told(&mut a, &s), ["削除 コピーした攻撃 1:30 軽減 1件は残る"]);
    assert_eq!(told(&mut a, &s), Vec::<String>::new());
}

/// 練習日の行のコピーで写った出欠が、名前つきで出る（U146）
#[test]
fn answers_copied_with_a_day_are_told() {
    let (s, mut a, _) = start();
    let day = a.schedule.sessions[0].id.clone();
    a.schedule.set_reply(&day, "MT", Some(Attend::Yes));
    a.schedule.set_reply(&day, "ST", Some(Attend::No));
    assert_eq!(told(&mut a, &s), Vec::<String>::new(), "自分で直したものは出ない");
    s.edit(|b| {
        copy_row(b, "日程", 1, 2);
        b.tab("日程").put(2, S_DATE, json!("2027-01-15"));
    });
    assert_eq!(told(&mut a, &s), ["追加 1/15（金） 21:00〜24:00 ○ MT  × ST"]);
}

/// チェックの列だけを並べ替えて別の攻撃に移った軽減が、どこからどこへ動いたか出る（U174）
#[test]
fn checks_sorted_away_from_their_attacks_are_told() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let c = b.tab("1層").cells[KEY_ROW].iter().position(|k| k == "m1|reprisal").unwrap();
        let (x, y) = (attack_row(b, "全体攻撃"), attack_row(b, "強攻撃"));
        let t = b.tab("1層");
        let (p, q) = (t.cells[x][c].clone(), t.cells[y].get(c).cloned().unwrap_or(json!(false)));
        t.put(x, c, q);
        t.put(y, c, p);
    });
    assert_eq!(told(&mut a, &s), ["移動 ナイト リプライザル 全体攻撃 0:20 → 強攻撃 1:00"]);
}
