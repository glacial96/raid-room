//! 選んでいる攻撃・スキルの時刻を打ち込む欄（右パネルの « ‹ 時刻 › » の真ん中）。

use super::bound::BoundInput;
use super::*;

/// 打ち込める時刻の範囲（秒）。打ち間違いで、表が何時間もの長さにならないように
const RANGE: std::ops::RangeInclusive<f32> = -300.0..=3600.0;

/// 時刻の欄の状態
pub(super) struct TimeInput {
    field: BoundInput,
    /// 欄が結び付いているもの（選び直したあとに確定しても、取り違えないように）
    of: Selection,
    /// 読めなかったものと、書いた文字（欄の下で知らせる）
    refused: Option<(Selection, String)>,
    _sub: Subscription,
}

impl TimeInput {
    pub fn new(window: &mut Window, cx: &mut Context<PlannerView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("1:23"));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_time(cx);
            }
        });
        Self { field: BoundInput::new(input), of: Selection::None, refused: None, _sub: sub }
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.is_focused(window, cx)
    }

    /// プラン側が入れ替わった（元に戻すなど）ので、次の描画で入れ直す
    pub fn mark_stale(&mut self) {
        self.field.mark_stale();
    }

    /// 選んでいるものの時刻として読めなかったときの知らせ
    pub fn refusal(&self, selection: &Selection) -> Option<String> {
        let (of, text) = self.refused.as_ref()?;
        (of == selection).then(|| format!("「{text}」は読めません。1:23.5 の形で"))
    }

    pub fn field(&self) -> &BoundInput {
        &self.field
    }

    #[cfg(test)]
    pub fn input(&self) -> &Entity<InputState> {
        &self.field.input
    }
}

impl PlannerView {
    fn time_of(&self, sel: &Selection) -> Option<f32> {
        match sel {
            Selection::Event(id) => self.plan.event(id).map(|e| e.time),
            Selection::Placement(id) => self.plan.placement(id).map(|p| p.time),
            _ => None,
        }
    }

    /// 打ち込んだ時刻を確定する（Enter か、欄から離れたとき、別のものを選んだとき）。
    /// 攻撃なら、矢印で動かすのと同じように、合わせて置いたスキルも一緒に動く。読めなかったら false
    pub(super) fn commit_time(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((_, text)) = self.time_input.field.edit_allow_empty(cx) else { return true };
        cx.notify();
        self.time_input.refused = None;
        // 打ったものは確定したとみなし、次の描画でプランの値に入れ直す（読めなかったときは元の時刻に戻る）
        self.time_input.field.committed(text.clone());
        self.time_input.field.mark_stale();
        let of = self.time_input.of.clone();
        let Some(old) = self.time_of(&of) else { return true };
        if text.is_empty() {
            return true;
        }
        match raid_room_core::parse_time(&text).filter(|t| RANGE.contains(t)) {
            Some(new) if (new - old).abs() >= 0.05 => {
                self.move_by(&of, new - old, cx);
                if self.selection == of {
                    self.board.show_time(new);
                }
                true
            }
            Some(_) => true,
            None => {
                self.time_input.refused = Some((of, text));
                false
            }
        }
    }

    /// 時刻の欄を、選んでいるものの今の時刻に合わせる（描画の最初に呼ぶ）
    pub(super) fn sync_time_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bound = |v: &Self| v.time_of(&v.selection).map(|t| (format!("{:?}@{}", v.selection, format_time(t)), t));
        if bound(self).is_some_and(|(key, _)| self.time_input.field.is_bound_to(&key)) {
            return;
        }
        // 選び直した・同期などでプランが変わった。入れ直す前に、打ちかけは前のものに確定しておく
        self.commit_time(cx);
        if let Some((key, time)) = bound(self) {
            self.time_input.of = self.selection.clone();
            self.time_input.field.bind(key, format_time(time), window, cx);
        }
    }
}
