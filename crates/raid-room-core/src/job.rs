//! ジョブとロールの定義。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Tank,
    Healer,
    Melee,
    Ranged,
    Caster,
}

impl Role {
    /// スキル定義の `job` 欄でロールアクションを表すキー。
    pub fn key(self) -> &'static str {
        match self {
            Role::Tank => "tank",
            Role::Healer => "healer",
            Role::Melee => "melee",
            Role::Ranged => "ranged",
            Role::Caster => "caster",
        }
    }
}

/// (略称, 日本語名, ロール)
const JOBS: &[(&str, &str, Role)] = &[
    ("PLD", "ナイト", Role::Tank),
    ("WAR", "戦士", Role::Tank),
    ("DRK", "暗黒騎士", Role::Tank),
    ("GNB", "ガンブレイカー", Role::Tank),
    ("WHM", "白魔道士", Role::Healer),
    ("SCH", "学者", Role::Healer),
    ("AST", "占星術師", Role::Healer),
    ("SGE", "賢者", Role::Healer),
    ("MNK", "モンク", Role::Melee),
    ("DRG", "竜騎士", Role::Melee),
    ("NIN", "忍者", Role::Melee),
    ("SAM", "侍", Role::Melee),
    ("RPR", "リーパー", Role::Melee),
    ("VPR", "ヴァイパー", Role::Melee),
    ("BRD", "吟遊詩人", Role::Ranged),
    ("MCH", "機工士", Role::Ranged),
    ("DNC", "踊り子", Role::Ranged),
    ("BLM", "黒魔道士", Role::Caster),
    ("SMN", "召喚士", Role::Caster),
    ("RDM", "赤魔道士", Role::Caster),
    ("PCT", "ピクトマンサー", Role::Caster),
];

pub fn all_jobs() -> impl Iterator<Item = &'static str> {
    JOBS.iter().map(|(j, _, _)| *j)
}

pub fn role_of(job: &str) -> Option<Role> {
    JOBS.iter().find(|(j, _, _)| *j == job).map(|(_, _, r)| *r)
}

pub fn job_name(job: &str) -> Option<&'static str> {
    JOBS.iter().find(|(j, _, _)| *j == job).map(|(_, n, _)| *n)
}

/// ジョブの名前（「忍者」）か略称（大文字と小文字は問わない）から略称へ
pub fn job_named(text: &str) -> Option<&'static str> {
    JOBS.iter().find(|(j, n, _)| *n == text || j.eq_ignore_ascii_case(text)).map(|(j, _, _)| *j)
}

/// FF Logs の `type`（例: "Gunbreaker"）から略称へ。
pub fn job_from_fflogs(name: &str) -> Option<&'static str> {
    Some(match name {
        "Paladin" => "PLD",
        "Warrior" => "WAR",
        "DarkKnight" => "DRK",
        "Gunbreaker" => "GNB",
        "WhiteMage" => "WHM",
        "Scholar" => "SCH",
        "Astrologian" => "AST",
        "Sage" => "SGE",
        "Monk" => "MNK",
        "Dragoon" => "DRG",
        "Ninja" => "NIN",
        "Samurai" => "SAM",
        "Reaper" => "RPR",
        "Viper" => "VPR",
        "Bard" => "BRD",
        "Machinist" => "MCH",
        "Dancer" => "DNC",
        "BlackMage" => "BLM",
        "Summoner" => "SMN",
        "RedMage" => "RDM",
        "Pictomancer" => "PCT",
        _ => return None,
    })
}
