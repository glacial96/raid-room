//! 選んでいるもの（攻撃・メンバー・プラン）の名前を編集する入力欄。
//!
//! 入力欄は1つを使い回すので、「いまどれに結び付いているか」と「結び付けたときの値」を覚えておき、
//! 打ち直した分だけを確定する。こうすると、
//! - 確定前に別のものを選んでも、打った内容は前のものに確定される（黙って消えない）
//! - 欄の外を押したら確定する（[`commit_on_click_out`]）。ウィンドウを閉じるときも確定する（`PlannerView::commit_inputs`）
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
    /// 読めなかった内容と、書き方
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
    pub fn refuse(&mut self, value: String, how: &'static str) {
        self.refused = Some((value, how));
    }

    /// 欄に残っている内容が読めないときの知らせ（書き直すと消える）
    pub fn refusal(&self, cx: &App) -> Option<String> {
        self.refused
            .as_ref()
            .filter(|(v, _)| *v == self.input.read(cx).value().trim())
            .map(|(v, how)| format!("「{v}」は読めません。{how}"))
    }

    /// 書きかけを捨てる（ほかの方法で値を決めたとき）
    pub fn discard(&mut self, cx: &App) {
        self.bound = self.input.read(cx).value().trim().to_string();
        self.refused = None;
        self.stale = true;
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

/// 書いて確定する欄を包み、欄の外のどこかを押したら確定する。
/// 押したところが何もない場所だと、欄は選ばれたままで `InputEvent::Blur` が来ないので、こちらで離れる
pub(super) fn commit_on_click_out(view: Entity<PlannerView>, input: &Entity<InputState>, field: impl IntoElement) -> Div {
    let input = input.clone();
    div().child(field).on_mouse_down_out(move |_, window, cx| {
        if input.focus_handle(cx).is_focused(window) {
            view.update(cx, |v, cx| {
                v.commit_inputs(cx);
                v.focus.focus(window, cx);
            });
        }
    })
}

/// メニューの中の、書いて確定する欄。外を押すとメニューごと閉じ、先に欄から離れるので、選ばれているかを見ずに確定する
pub(super) fn menu_field(view: Entity<PlannerView>, field: impl IntoElement) -> Div {
    div().child(field).on_mouse_down_out(move |_, _, cx| view.update(cx, |v, cx| v.commit_inputs(cx)))
}

impl PlannerView {
    /// 名前などの入力欄
    pub(super) fn bound_field(&self, b: &BoundInput, cx: &Context<Self>) -> Div {
        commit_on_click_out(cx.entity(), &b.input, Input::new(&b.input).small())
    }

    /// 書きかけの欄（攻撃・メンバー・プランの名前、時刻、練習日）をすべて確定する。
    /// プランを入れ替える・同期する・閉じるなど、書きかけが行き場をなくす前に呼ぶ
    pub(super) fn commit_inputs(&mut self, cx: &mut Context<Self>) {
        self.commit_event_name(cx);
        self.commit_time(cx);
        self.commit_member_name(cx);
        self.commit_plan_title(cx);
        self.commit_room_name(cx);
        self.commit_session_inputs(cx);
    }
}
