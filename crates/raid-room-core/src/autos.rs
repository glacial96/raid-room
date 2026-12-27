//! オートアタックの続いている区間（docs/specs/auto-attacks.md）。
//!
//! 1発ずつではなく、続いている区間を1つの `BossEvent` にする。`time` が区間の始まりで、長さと回数を `BossEvent::autos` に持つ。
//! 終わりの時刻ではなく長さを持つので、区間を動かしても（アプリ・シート・同期・差し替えのどこでも）長さは変わらない。

use serde::{Deserialize, Serialize};

use crate::plan::{BossEvent, format_time, parse_time};

/// 区間の名前
pub const AUTO_ATTACK: &str = "オートアタック";

/// オートアタックの区間の、長さと回数
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Autos {
    /// 最初の1発から最後の1発まで（秒）
    pub secs: f32,
    pub count: u32,
}

impl BossEvent {
    /// オートアタックの区間か
    pub fn is_autos(&self) -> bool {
        self.autos.is_some()
    }

    /// 終わりの時刻。区間でなければ `time` と同じ
    pub fn end(&self) -> f32 {
        self.time + self.autos.map_or(0.0, |a| a.secs)
    }

    /// 1つの欄で見せるときの名前。区間なら、終わりと回数も付ける（シートの「ボスの攻撃」の欄。`parse_label` で読み戻す）
    pub fn label(&self) -> String {
        let Some(a) = self.autos else { return self.name.clone() };
        // 時間の欄と同じく、秒より下は出さない
        let (start, end) = (format_time(self.time.floor()), format_time(self.end().floor()));
        if start == end { format!("{}（{}回）", self.name, a.count) } else { format!("{}（〜{end}、{}回）", self.name, a.count) }
    }
}

/// 名前の欄に書かれた区間
#[derive(Debug, Clone, PartialEq)]
pub struct AutosLabel {
    pub name: String,
    /// 終わりの時刻。書いていなければ None
    pub end: Option<f32>,
    pub count: u32,
}

/// 「オートアタック（〜2:01、12回）」「オートアタック（1回）」を読む。この形でなければ None。
/// 人が書き直すので、半角のかっこ・読点・波線も読む
pub fn parse_label(text: &str) -> Option<AutosLabel> {
    let body = text.trim().strip_suffix(['）', ')'])?;
    let (name, inner) = body.rsplit_once(['（', '('])?;
    let (end, count) = match inner.rsplit_once(['、', ',', '，']) {
        Some((end, count)) => (Some(parse_time(end.trim().trim_start_matches(['〜', '～', '~']))?), count),
        None => (None, inner),
    };
    let count: String = count.trim().strip_suffix('回')?.trim().chars().map(half).collect();
    let name = name.trim();
    (!name.is_empty()).then_some(AutosLabel { name: name.to_string(), end, count: count.parse().ok().filter(|n| *n > 0)? })
}

fn half(c: char) -> char {
    if ('０'..='９').contains(&c) { char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c) } else { c }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{DamageType, Plan};

    #[test]
    fn labels_read_back() {
        let mut p = Plan::default();
        let id = p.add_event(AUTO_ATTACK, 81.4, DamageType::Physical);
        let e = p.event_mut(&id).unwrap();
        assert_eq!((e.label().as_str(), e.end()), ("オートアタック", 81.4));
        e.autos = Some(Autos { secs: 40.3, count: 12 });
        assert_eq!(e.label(), "オートアタック（〜2:01、12回）");
        assert_eq!(parse_label(&e.label()), Some(AutosLabel { name: AUTO_ATTACK.into(), end: Some(121.0), count: 12 }));
        e.autos = Some(Autos { secs: 0.0, count: 1 });
        assert_eq!(e.label(), "オートアタック（1回）");
        assert_eq!(parse_label(&e.label()), Some(AutosLabel { name: AUTO_ATTACK.into(), end: None, count: 1 }));
        assert_eq!(parse_label("AA (~2:01, １２回)").map(|l| (l.name, l.end, l.count)), Some(("AA".into(), Some(121.0), 12)));
        for text in ["オートアタック", "大技（2回目）", "大技（魔法）", "（〜2:01、12回）", "大技（あと、2回）", "大技（0回）"]
        {
            assert_eq!(parse_label(text), None, "{text}");
        }
    }

    /// 長さのない前の保存ファイルも読め、区間はそのまま戻る
    #[test]
    fn files_keep_the_length() {
        let mut p = Plan::default();
        let id = p.add_event(AUTO_ATTACK, 80.0, DamageType::Physical);
        assert!(!p.to_json().contains("autos"));
        assert_eq!(Plan::from_json(&p.to_json()).unwrap().events, p.events);
        p.event_mut(&id).unwrap().autos = Some(Autos { secs: 40.0, count: 12 });
        assert_eq!(Plan::from_json(&p.to_json()).unwrap().events, p.events);
        assert_eq!(p.end_time(), 120.0);
        p.move_event(&id, 70.0);
        assert_eq!(p.event(&id).unwrap().end(), 110.0);
    }
}
