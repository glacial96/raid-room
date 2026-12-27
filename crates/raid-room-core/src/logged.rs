//! 攻撃とフェーズの、ログから取り込んだときの値の控え。
//!
//! 「攻撃だけ差し替え」で、人が直したもの・足したものを見分けて残すために使う（docs/specs/practice-review.md）。
//! 直す場所（アプリ・シート）では何もしなくてよい。控えと今の値が違えば、人が直したものと分かる。

use serde::{Deserialize, Serialize};

use crate::{BossEvent, DamageType, Phase};

/// ログから取り込んだときの値。
/// 人が足した攻撃がログの攻撃と結べたときは、名前を空にして控える（ログにあったことと、人が足したことの両方が分かる）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Logged {
    pub name: String,
    pub damage_type: DamageType,
    pub raidwide: bool,
    pub tankbuster: bool,
}

impl BossEvent {
    /// 今の値を、ログから取り込んだ値として控える（取り込んだ直後に呼ぶ）
    pub fn mark_logged(&mut self) {
        self.logged =
            Some(Logged { name: self.name.clone(), damage_type: self.damage_type, raidwide: self.raidwide, tankbuster: self.tankbuster });
    }

    /// 今の名前か、ログでの名前が `name` か（名前を直しても、ログの同じ攻撃と結べるように）
    pub fn called(&self, name: &str) -> bool {
        self.name == name || self.logged.as_ref().is_some_and(|l| l.name == name)
    }

    /// 人が足した攻撃か。控えを持つ前に取り込んだものは、命中した人数があるのでログのものと分かる
    pub fn added_by_hand(&self) -> bool {
        self.logged.as_ref().map_or(self.hits.is_none(), |l| l.name.is_empty())
    }

    /// 人が足したか、名前・種類・印を直したか、メモを書いた攻撃か
    pub fn touched(&self) -> bool {
        let edited = |l: &Logged| {
            (&l.name, l.damage_type, l.raidwide, l.tankbuster) != (&self.name, self.damage_type, self.raidwide, self.tankbuster)
        };
        self.added_by_hand() || !self.memo.is_empty() || self.logged.as_ref().is_some_and(edited)
    }

    /// ログの同じ攻撃 `log` の値に入れ替える。人が直した名前・種類・印と、メモは残す。受ける人は呼ぶ側が決める
    pub(crate) fn take_from_log(&mut self, log: BossEvent) {
        // 控えがなければ、人が足したものは「何も決めていない」から、前に取り込んだものはログの値から直したとみなす
        let mut was = self.logged.take().unwrap_or_else(|| {
            if self.hits.is_none() {
                Logged::default()
            } else {
                Logged { name: log.name.clone(), damage_type: log.damage_type, raidwide: log.raidwide, tankbuster: log.tankbuster }
            }
        });
        let mut marks = (self.raidwide, self.tankbuster);
        let mut marks_were = (was.raidwide, was.tankbuster);
        settle(&mut self.name, &mut was.name, &log.name);
        settle(&mut self.damage_type, &mut was.damage_type, &log.damage_type);
        settle(&mut marks, &mut marks_were, &(log.raidwide, log.tankbuster));
        (was.raidwide, was.tankbuster) = marks_were;
        *self = BossEvent {
            id: std::mem::take(&mut self.id),
            name: std::mem::take(&mut self.name),
            damage_type: self.damage_type,
            raidwide: marks.0,
            tankbuster: marks.1,
            memo: std::mem::take(&mut self.memo),
            logged: Some(was),
            ..log
        };
    }
}

/// 人が直していなければ、値と控えをログの値にする。
/// 直してあれば控えも変えない（ログの値がたまたま直した値と同じ回をはさんでも、直したことを忘れないように）
fn settle<T: PartialEq + Clone>(now: &mut T, was: &mut T, log: &T) {
    if now == was {
        now.clone_from(log);
        was.clone_from(log);
    }
}

impl Phase {
    pub fn mark_logged(&mut self) {
        self.logged = Some(self.name.clone());
    }

    /// 今の名前か、ログでの名前が `name` か
    pub fn called(&self, name: &str) -> bool {
        self.name == name || self.logged.as_deref() == Some(name)
    }

    /// 人が足したか、名前を直したフェーズか
    pub fn touched(&self) -> bool {
        self.logged.as_ref() != Some(&self.name)
    }
}
