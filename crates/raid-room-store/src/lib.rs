//! 手元の保存。プラン・部屋（日程）・画面の設定を、領域とキーで読み書きする。
//!
//! - 保存先の約束は [`Store`]。デスクトップは [`FileStore`]（`desktop` 機能）、テストは [`MemoryStore`]
//! - 何をどのキーに、どの形で保存するかは [`Storage`]。画面はこれだけを使う
//!
//! 画面（GPUI）・通信・時計には依存しない。今の時刻は引数で受け取る。

mod storage;
mod store;

pub use storage::*;
pub use store::*;
