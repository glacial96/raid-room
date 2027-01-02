//! プランの分析。中身は役割ごとのファイルにある。

use std::collections::{HashMap, HashSet};

use crate::job::Role;
use crate::plan::{BossEvent, DamageType, Member, Placement, Plan};
use crate::skill::{After, Kind, Skill, SkillBook, Target};

mod coverage;
mod pull;
mod recast;
mod replace;
mod review;
mod survival;

pub use coverage::*;
pub use pull::*;
pub use recast::*;
pub use replace::*;
pub use review::*;
pub use survival::*;

#[cfg(test)]
mod replace_tests;
#[cfg(test)]
mod tests;

const EPS: f32 = 0.05;
/// 効果が付くまでの遅れ（秒）。ゲームでは、押してから少し遅れて効果が付き、そこから効果時間が数えられる。
/// 実際のログで、効果時間ちょうどの攻撃に効いていた（ダムネーション 15 秒を 4.6 秒に使い、19.6 秒の攻撃に効いた）
pub const APPLY_DELAY: f32 = 0.6;
