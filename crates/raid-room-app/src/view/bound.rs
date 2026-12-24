//! 選んでいるもの（攻撃・メンバー・プラン）の名前を編集する入力欄。
//!
//! 入力欄は1つを使い回すので、「いまどれに結び付いているか」と「結び付けたときの値」を覚えておき、
//! 打ち直した分だけを確定する。こうすると、
//! - 確定前に別のものを選んでも、打った内容は前のものに確定される（黙って消えない）
//! - 元に戻すのあとなど、プラン側が変わったときは入力欄を入れ直すだけで、古い値を書き戻さない

use super::*;

pub(super) struct BoundInput {
    pub input: Entity<InputState>,
    /// 結び付いている対象の ID
    for_id: Option<String>,
    /// 結び付けた（または最後に確定した）ときの値
    bound: String,
    /// 次の描画で入れ直す（プラン側が変わった）
    stale: bool,
    /// 読めなかった内容と理由
    refused: Option<(String, &'static str)>,
}

impl BoundInput {
    pub fn new(input: Entity<InputState>) -> Self {
        Self { input, for_id: None, bound: String::new(), stale: false, refused: None }
    }

    /// 打ち直した内容（対象の ID と新しい値）。打っていない・空なら None
    pub fn edit(&self, cx: &App) -> Option<(String, String)> {
        let id = self.for_id.clone()?;
        let value = self.input.read(cx).value().trim().to_string();
        (!value.is_empty() && value != self.bound).then_some((id, value))
    }

    /// 打ち直した内容（対象の ID と新しい値）。空にしたのも直したとみなす（メモ・終了の時刻など、消せる欄）
    pub fn edit_allow_empty(&self, cx: &App) -> Option<(String, String)> {
        let id = self.for_id.clone()?;
        let value = self.input.read(cx).value().trim().to_string();
        (value != self.bound).then_some((id, value))
    }

    /// 読めなかったので、確定しなかった
    pub fn refuse(&mut self, value: String, why: &'static str) {
        self.refused = Some((value, why));
    }

    /// 欄に残っている内容が読めない理由（書き直すと消える）
    pub fn refusal(&self, cx: &App) -> Option<&'static str> {
        self.refused.as_ref().filter(|(v, _)| *v == self.input.read(cx).value().trim()).map(|r| r.1)
    }

    /// 確定したことを覚える
    pub fn committed(&mut self, value: String) {
        self.bound = value;
    }

    /// 次の描画で、プランの値を入れ直す
    pub fn mark_stale(&mut self) {
        self.stale = true;
    }

    pub fn is_bound_to(&self, id: &str) -> bool {
        !self.stale && self.for_id.as_deref() == Some(id)
    }

    /// 対象に結び付け直して、値を入れる
    pub fn bind(&mut self, id: String, value: String, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |s, cx| s.set_value(value.clone(), window, cx));
        self.for_id = Some(id);
        self.bound = value;
        self.stale = false;
        self.refused = None;
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }
}
