//! ほかのウィンドウ（もう1つ起動したアプリ）が同じプランを保存したとき。
//!
//! 気づいたら（`disk_changed`）、両方の編集を合わせるまで保存しない。そのあいだは、どの画面でも上の帯で知らせる。
//! このウィンドウの編集がここにしかないので、プランを離れる・ウィンドウを閉じる前には、必ず合わせて保存する。

use super::*;

impl PlannerView {
    /// ファイルがほかのウィンドウで直されていないかを見る。直されていたら知らせを出す
    pub(super) fn check_disk(&mut self) -> bool {
        self.disk_changed |=
            raid_room_store::changed_elsewhere(self.disk_text.as_deref(), self.storage.plan_file_text(&self.plan_id).as_deref());
        self.disk_changed
    }

    /// ファイルの内容に、このウィンドウの保存していない編集を足したもの。どちらかしか残せなかったところは、知らせの文にして返す
    fn with_disk(&self) -> Result<(Plan, Vec<String>), String> {
        let disk = self.storage.load_plan(&self.plan_id)?;
        let base = self.disk_text.as_deref().ok_or("前に保存した内容がありません")?;
        let base = Plan::from_json(base).map_err(|e| e.to_string())?;
        raid_room_sheets::rebase_plan(&self.skills, &base, &self.plan, &disk).map_err(|e| e.to_string())
    }

    /// 両方の編集を合わせて保存し、開き直す。知らせることなく済んだら true。
    /// 合わせられなければ何も変えない（このウィンドウの編集を捨てない）
    pub(super) fn merge_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.commit_inputs(cx);
        match self.with_disk() {
            Ok((plan, notes)) => {
                let selected = self.selection.clone();
                self.open_plan_file(self.plan_id.clone(), plan, window, cx);
                self.selection = selected; // なくなっていれば、次の描画で外れる
                if !self.status.is_empty() {
                    return false; // 保存できなかった
                }
                let clean = notes.is_empty();
                self.status = [vec!["両方の編集を合わせて保存しました".to_string()], notes].concat().join("。").into();
                clean
            }
            Err(e) => {
                self.status = format!("合わせられませんでした: {e}").into();
                cx.notify();
                false
            }
        }
    }

    /// ウィンドウを閉じてよいか。保存していない編集は、合わせて保存してから閉じる。
    /// 知らせることがあれば、1度は閉じずに見せる
    pub(super) fn ready_to_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.commit_inputs(cx);
        if !self.disk_changed || self.merge_disk(window, cx) {
            return true;
        }
        std::mem::replace(&mut self.close_told, true)
    }

    /// ほかのプランへ移る前に、今のプランの保存していない編集を合わせて保存する。知らせることがあれば返す
    pub(super) fn save_before_leaving(&mut self) -> Option<String> {
        // 消したプランは書き戻さない
        if !self.disk_changed || self.storage.plan_file_text(&self.plan_id).is_none() {
            return None;
        }
        let title = &self.plan.title;
        let saved = self.with_disk().and_then(|(plan, notes)| self.storage.save_plan_file(&self.plan_id, &plan).map(|_| notes));
        match saved {
            Ok(notes) if notes.is_empty() => None,
            Ok(notes) => Some(format!("「{title}」: {}", notes.join("。"))),
            Err(e) => Some(format!("「{title}」の、このウィンドウでの編集を保存できませんでした: {e}")),
        }
    }

    /// 合わせるまで保存しないことの知らせ。右のパネルや画面の切り替えで隠れないよう、ツールバーの下に帯で出す
    pub(super) fn render_disk_changed(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("disk-changed")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_1p5()
            .bg(warn().opacity(0.14))
            .text_sm()
            .child(Icon::new(Ic::TriangleAlert).size(px(15.0)).flex_none().text_color(warn()))
            .child(div().min_w_0().child("この軽減表は、ほかのウィンドウでも直されました。ここでの編集はまだ保存していません"))
            .child(Button::new("merge-disk").xsmall().primary().flex_none().label("両方を合わせて保存").on_click(cx.listener(
                |this, _, window, cx| {
                    this.merge_disk(window, cx);
                },
            )))
    }
}
