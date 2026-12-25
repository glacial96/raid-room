//! FF14 軽減表のコアロジック（UI 非依存）。

pub mod analysis;
pub mod job;
pub mod patch;
pub mod plan;
pub mod schedule;
pub mod skill;

pub use analysis::{
    Availability, Candidate, Conflict, Coverage, Deviation, DeviationKind, Down, HP_MARGIN, Habit, LOW_COVERAGE, MarkState, ON_TIME_SEC,
    PlacementCount, PracticeDay, PracticeSummary, Pull, PullAttack, PullCell, PullColumn, PullMark, PullRow, PullTable, Replaced, Retime,
    Review, Survival, attack_for, availability, candidates, comparable, compare_pull, compare_with_log, conflicts, coverage_at,
    event_coverage, fixed_since, is_low, lethal_events, match_members, member_coverage_at, member_max_hp, mit_value, previous_practice,
    pull_table, record_practice, replace_events, same_boss, shortfalls, suggest_times, summarize_practice, survival, worst_survival,
};
pub use patch::{PatchChange, change_version, preview_change};
pub use plan::{
    BossEvent, Comment, CommentTarget, DamageType, FORMAT_VERSION, Member, Phase, Placement, Plan, SlotRole, blank_plan, format_time,
    format_version_of, group_digits, parse_time, party_template,
};
pub use schedule::{Attend, Reply, Schedule, Session};
pub use skill::{Kind, Skill, SkillBook, SkillLibrary, Target, compare_versions};
