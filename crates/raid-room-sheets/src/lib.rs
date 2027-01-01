//! Google スプレッドシートとの同期（正本タブ＋表示用のタブ。docs/specs/sheet-sync.md）。
//!
//! 通信は `raid_room_net::Http` を通すので、デスクトップでも Web でも同じ処理を使う。
//! デスクトップだけのもの（ループバックでのログイン）は `desktop` 機能。

pub mod api;
pub mod auth;
pub mod canon;
pub mod changes;
#[cfg(feature = "desktop")]
pub mod desktop_login;
pub mod layout;
pub mod merge;
pub mod people;
pub mod rebase;
pub mod roster;
pub mod schedule_view;
pub mod slots;
mod step;
pub mod sync;

pub use api::{Sheets, spreadsheet_id};
pub use auth::{ClientSecret, ServiceAccount, StaticToken, TokenSource};
pub use canon::PlanSummary;
pub use changes::{Change, people_changes, plan_changes, schedule_changes};
#[cfg(feature = "desktop")]
pub use desktop_login::{InstalledApp, PendingLogin};
pub use layout::{SheetEdits, notice_texts};
pub use merge::{Choice, Conflict};
pub use rebase::{rebase_people, rebase_plan, rebase_schedule};
pub use step::{Theirs, apply_step};
pub use sync::{
    PlanChoice, RoomPlan, RoomReport, RoomRequest, RoomSeen, RoomStop, SyncOutcome, SyncReport, SyncRequest, TakenPlan, list_plans,
    preview, room_has_news, sync, sync_room,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("認証エラー: {0}")]
    Auth(String),
    #[error("スプレッドシートのエラー: {0}")]
    Api(String),
    #[error("通信エラー: {0}")]
    Http(String),
    #[error("{0}")]
    Format(String),
}
