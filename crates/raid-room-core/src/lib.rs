//! FF14 軽減表のコアロジック（UI 非依存）。

pub mod analysis;
mod autos;
pub mod job;
mod link;
mod logged;
pub mod patch;
pub mod plan;
pub mod room;
pub mod schedule;
pub mod skill;

pub use analysis::{
    Availability, Candidate, Conflict, Coverage, Deviation, DeviationKind, Down, HP_MARGIN, Habit, LOW_COVERAGE, ON_TIME_SEC,
    PlacementCount, PlannedAttack, PracticeDay, PracticeSummary, Pull, PullView, Replaced, Retime, Review, Slip, Survival, attack_for,
    availability, candidates, comparable, compare_pull, compare_with_log, conflicts, coverage_at, event_coverage, fixed_since, is_low,
    lethal_events, match_members, member_coverage_at, member_max_hp, mit_value, previous_practice, pull_view, record_practice,
    replace_events, same_attack, same_boss, shortfalls, suggest_times, summarize_practice, survival, worst_of, worst_survival,
};
pub use autos::{AUTO_ATTACK, Autos, AutosLabel, parse_label};
pub use link::{LEAD, shifted};
pub use logged::Logged;
pub use patch::{PatchChange, change_version, preview_change};
pub use plan::{
    BossEvent, Comment, CommentTarget, DamageType, FORMAT_VERSION, Member, Phase, Placement, Plan, SlotRole, blank_plan, format_time,
    format_version_of, group_digits, parse_time, party_template,
};
pub use room::{Person, is_slot_name, name_after_people, people_renames, seat_people, with_names};
pub use schedule::{Attend, Reply, Schedule, Session};
pub use skill::{Kind, Skill, SkillBook, SkillLibrary, Target, compare_versions};
