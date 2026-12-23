//! FF14 軽減表のコアロジック（UI 非依存）。

pub mod analysis;
pub mod job;
pub mod patch;
pub mod plan;
pub mod schedule;
pub mod skill;

pub use analysis::{
    Availability, Candidate, Conflict, Coverage, Deviation, DeviationKind, Down, Habit, Pull, LOW_COVERAGE, ON_TIME_SEC, Review, attack_for, availability,
    candidates, compare_pull, compare_with_log, summarize_practice, PracticeSummary, HP_MARGIN, Survival, lethal_events, match_members, member_max_hp, survival, worst_survival, conflicts, coverage_at, event_coverage, member_coverage_at,
    replace_events, shortfalls,
};
pub use plan::{BossEvent, Comment, CommentTarget, DamageType, Member, Phase, Placement, Plan, SlotRole, FORMAT_VERSION, format_time, format_version_of, group_digits, party_template};
pub use schedule::{Attend, Reply, Schedule, Session};
pub use patch::{PatchChange, change_version, preview_change};
pub use skill::{Kind, Skill, SkillBook, SkillLibrary, Target, compare_versions};
