//! 攻撃とフェーズの、ログから取り込んだときの値の控え。
//!
//! 「攻撃だけ差し替え」で、人が直したもの・足したものを見分けて残すために使う（docs/specs/practice-review.md）。
//! 直す場所（アプリ・シート）では何もしなくてよい。控えと今の値が違えば、人が直したものと分かる。

use serde::{Deserialize, Serialize};

use crate::{Autos, BossEvent, DamageType, Phase};

/// ログから取り込んだときの値
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Logged {
    /// ログでの名前
    pub name: String,
    pub damage_type: DamageType,
    pub raidwide: bool,
    pub tankbuster: bool,
    /// オートアタックの区間の長さと回数
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autos: Option<Autos>,
    /// 人が足した攻撃が、あとからログの攻撃と結べたもの
    #[serde(default)]
    pub added: bool,
}

impl BossEvent {
    /// 今の値を、ログから取り込んだ値として控える（取り込んだ直後に呼ぶ）
    pub fn mark_logged(&mut self) {
        self.logged = Some(Logged {
            name: self.name.clone(),
            damage_type: self.damage_type,
            raidwide: self.raidwide,
            tankbuster: self.tankbuster,
            autos: self.autos,
            added: false,
        });
    }

    /// 今の名前か、ログでの名前が `name` か（名前を直しても、ログの同じ攻撃と結べるように）
    pub fn called(&self, name: &str) -> bool {
        self.name == name || self.logged.as_ref().is_some_and(|l| l.name == name)
    }

    /// 人が足した攻撃か。控えを持つ前に取り込んだものは、命中した人数があるのでログのものと分かる
    pub fn added_by_hand(&self) -> bool {
        self.logged.as_ref().map_or(self.hits.is_none(), |l| l.added)
    }

    /// 人が足したか、名前・種類・印・区間の長さや回数を直したか、メモを書いた攻撃か
    pub fn touched(&self) -> bool {
        let edited = |l: &Logged| {
            (&l.name, l.damage_type, l.raidwide, l.tankbuster, l.autos)
                != (&self.name, self.damage_type, self.raidwide, self.tankbuster, self.autos)
        };
        self.added_by_hand() || !self.memo.is_empty() || self.logged.as_ref().is_some_and(edited)
    }

    /// 人が長さを決めたオートアタックの区間か（足したもの・長さを直したもの）
    pub(crate) fn own_length(&self) -> bool {
        let logged = self.logged.as_ref().and_then(|l| l.autos);
        self.autos.is_some_and(|a| logged.is_none_or(|l| l.secs != a.secs))
    }

    /// ログの同じ攻撃 `log` の値に入れ替える。人が直した名前・種類・印・区間の長さと、メモは残す。受ける人は呼ぶ側が決める
    pub(crate) fn take_from_log(&mut self, log: BossEvent) {
        // 控えがなければ、人が足したものは「種類も印も決めていない」から、前に取り込んだものはログの値から直したとみなす
        let mut was = self.logged.take().unwrap_or_else(|| {
            let name = log.name.clone();
            if self.hits.is_none() {
                Logged { name, added: true, ..Default::default() }
            } else {
                Logged {
                    name,
                    damage_type: log.damage_type,
                    raidwide: log.raidwide,
                    tankbuster: log.tankbuster,
                    autos: log.autos,
                    added: false,
                }
            }
        });
        settle(&mut self.name, &mut was.name, &log.name);
        settle(&mut self.damage_type, &mut was.damage_type, &log.damage_type);
        settle(&mut self.raidwide, &mut was.raidwide, &log.raidwide);
        settle(&mut self.tankbuster, &mut was.tankbuster, &log.tankbuster);
        settle(&mut self.autos, &mut was.autos, &log.autos);
        *self = BossEvent {
            id: std::mem::take(&mut self.id),
            name: std::mem::take(&mut self.name),
            damage_type: self.damage_type,
            raidwide: self.raidwide,
            tankbuster: self.tankbuster,
            memo: std::mem::take(&mut self.memo),
            autos: self.autos,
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
