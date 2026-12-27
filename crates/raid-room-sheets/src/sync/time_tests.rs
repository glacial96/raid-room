//! シートの式が使う時間（読めない字や空でも、書き出したときの時間で計算する）を確かめる（docs/specs/sheet-layout.md）

use super::people_tests::{YELLOW, bg, mine};
use super::race_tests::{assert_settled, attack_row, start};
use super::*;
use crate::layout::{COL_MITIGATION, COL_TIME, COL_TIME_WAS};

/// 時間を読めない字や空にしても、式は書き出したときの時間で計算する（字のまま比べると、後ろの攻撃すべてに効いて見える）。
/// 時間を大きく直した行のスキルも、それより前の攻撃には数えない（シートでの見え方は、本物で確かめた）
#[test]
fn unreadable_times_count_as_the_time_written_before() {
    let (s, mut a, _) = start();
    let time_was = |b: &mut fake::Book, r: usize| b.tab("1層").cells[r][COL_TIME_WAS].as_f64().unwrap();
    let mut b = s.book();
    let r = attack_row(&mut b, "強攻撃");
    let written = time_was(&mut b, r);
    assert_eq!(written, b.tab("1層").cells[r][COL_TIME].as_f64().unwrap());
    let rate = b.tab("1層").cells[r][COL_MITIGATION].as_str().unwrap().to_string();
    assert!(
        rate.contains("all,ARRAYFORMULA(IF(ISNUMBER($E$10:$E$") && rate.contains("IF(ISNUMBER($C$10:$C$"),
        "行の順によらず、表の全部の行を見る: {rate}"
    );
    assert!(rate.contains("(times<=cur+0.05/1440)*(times>cur-(dur-early+"), "{rate}");
    assert!(rate.contains("<>\"（時刻のみ）\")"), "時刻だけの行は、その時刻ちょうどに使ったもの: {rate}");
    // 同期しても字は残り、隠した時間は元のまま
    s.edit(|b| b.tab("1層").put(r, COL_TIME, json!("0:2b")));
    a.sync(&s);
    let mut b = s.book();
    assert_eq!(b.tab("1層").cells[r][COL_TIME], "0:2b");
    assert_eq!(time_was(&mut b, r), written);
}

/// 書き出したときの時間の列がない、前の版の軽減表からも、人の編集と色を引き継ぐ
#[test]
fn a_table_without_the_hidden_time_gets_it() {
    let (s, mut a, _) = start();
    s.edit(|b| {
        let r = attack_row(b, "強攻撃");
        b.tab("1層").resize(false, false, COL_TIME_WAS, COL_TIME_WAS + 1).unwrap();
        for m in b.tabs.iter_mut().flat_map(|t| &mut t.metadata) {
            m.2 = m.2.replace(&format!("|{VIEW_VERSION}|"), "|3|");
        }
        let (time, name) = (COL_TIME - 1, COL_NAME - 1);
        b.tab("1層").put(r, time, json!("0:2b"));
        b.tab("1層").put(r, name, json!("直した名前"));
        b.tab("1層").dress(r, name, bg(YELLOW));
    });
    let r = a.sync(&s);
    assert_eq!((r.sheet_edits.added, r.sheet_edits.changed, r.sheet_edits.removed), (0, 1, 0));
    let mut b = s.book();
    let r = attack_row(&mut b, "直した名前");
    assert_eq!(b.tab("1層").cells[r][COL_TIME], "0:2b");
    assert!(b.tab("1層").cells[r][COL_TIME_WAS].is_number());
    assert_eq!(mine(&mut b, "1層", r, COL_NAME), json!({ "userEnteredFormat": bg(YELLOW) }));
    assert_settled(&s, &mut a);
}
