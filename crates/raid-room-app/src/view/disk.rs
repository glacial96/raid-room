//! ほかのウィンドウ（もう1つ起動したアプリ）が同じプランを保存したとき。
//!
//! 気づいたら（`disk_changed`）、両方の編集を合わせるまで保存しない。そのあいだは、どの画面でも上の帯で知らせる。
//! このウィンドウの編集がここにしかないので、プランを離れる・ウィンドウを閉じる前には、必ず合わせて保存する。

use raid_room_core::with_names;

use super::*;

impl PlannerView {
    /// ファイルがほかのウィンドウで直されていないかを見る。直されていたら知らせを出す
    pub(super) fn check_disk(&mut self) -> bool {
        self.disk_changed |=
            raid_room_store::changed_elsewhere(self.disk_text.as_deref(), self.storage.plan_file_text(&self.plan_id).as_deref());
        self.disk_changed
    }

    /// 保存する中身: このウィンドウの内容に、ほかのウィンドウの保存した編集を足したもの（ほかが書いていなければ、そのまま）。
    /// どちらかしか残せなかったところは、知らせの文にして返す
    fn with_disk(&self) -> Result<(Plan, Vec<String>, people::Late), String> {
        let Some(base) = self.disk_text.as_deref() else { return Ok((self.plan.clone(), Vec::new(), people::Late::default())) };
        if !raid_room_store::changed_elsewhere(Some(base), self.storage.plan_file_text(&self.plan_id).as_deref()) {
            return Ok((self.plan.clone(), Vec::new(), people::Late::default()));
        }
        let (mut disk, mut mine) = (self.storage.load_plan(&self.plan_id)?, self.plan.clone());
        let mut base = Plan::from_json(base).map_err(|e| e.to_string())?;
        // どちらかのウィンドウで同期して、枠に初めて人の ID が付いた
        // 部屋の人は、このウィンドウがまだ読んでいないことがある（交代を、改名と取り違える）
        let room = self.storage.read_room(&self.room_id);
        let people = room.map_or_else(|| self.shown_people(), |r| with_names(&r.people, &r.names));
        let (old, mut late) = (base.clone(), people::Late::default());
        base.give_ids(&mine, &people);
        base.give_ids(&disk, &people);
        late.gather(&old, &base, &mut mine, &disk, &people);
        late.gather(&old, &base, &mut disk, &mine, &people);
        let merged = raid_room_sheets::rebase_plan(&self.skills, &base, &mine, &disk).map_err(|e| e.to_string());
        merged.map(|(plan, notes)| (plan, notes, late))
    }

    /// 両方の編集を合わせて保存し、開き直す。片方しか残せなかったところの知らせを返す（下の帯にも出す）。
    /// 合わせられなければ Err で、何も変えない（このウィンドウの編集を捨てない）
    pub(super) fn merge_disk(&mut self, cx: &mut Context<Self>) -> Result<Vec<String>, String> {
        self.commit_inputs(cx);
        let done = self.with_disk().and_then(|(plan, notes, late)| {
            self.take_late(late);
            let selected = self.selection.clone();
            let saved = self.open_plan_file(self.plan_id.clone(), plan, cx);
            self.selection = selected; // なくなっていれば、次の描画で外れる
            saved.map(|_| notes)
        });
        self.status = match &done {
            // うまく合わせられただけなら、上の帯が消えるだけで伝わる
            Ok(notes) => notes.join("\n"),
            Err(e) => format!("まだ保存できていません: {e}"),
        }
        .into();
        cx.notify();
        done
    }

    /// ウィンドウを閉じてよいか。保存していない編集は、合わせて保存してから閉じる。
    /// 片方しか残せなかった・保存できなかったときは、1度は閉じずに知らせる
    pub(super) fn ready_to_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.commit_inputs(cx);
        let told = self.close_told;
        // 空きがないときなどは、いくつも同時に失敗する。全部試してから、まとめて1度だけ知らせる
        let (mut notes, mut lost) = (Vec::new(), Vec::new());
        if self.unsaved {
            match self.merge_disk(cx) {
                Ok(n) => notes = n,
                Err(e) => lost.push(format!("軽減表をまだ保存できていません: {e}")),
            }
        }
        if self.room_unsaved {
            self.save_room();
            if self.room_unsaved {
                lost.push(self.status.to_string());
            }
        }
        if let Err(e) = self.keep_drafts(cx) {
            lost.push(format!("書きかけのコメントを保存できませんでした: {e}"));
        }
        self.close_told = !lost.is_empty();
        if notes.is_empty() && (lost.is_empty() || told) {
            return true;
        }
        let ask = if lost.is_empty() {
            "確かめたら、もう一度閉じてください"
        } else {
            "閉じると消えます。それでもよければ、もう一度閉じてください"
        };
        self.status = notes.into_iter().chain(lost).chain([ask.to_string()]).collect::<Vec<_>>().join("\n").into();
        cx.notify();
        false
    }

    /// ほかのプランへ移る前に、保存していない編集を保存する。元のプランに合わせられなければ、別のプランとして残す。
    /// 知らせることがあれば Some。どこにも保存できなければ Err（移らない）
    pub(super) fn save_before_leaving(&mut self) -> Result<Option<String>, String> {
        if !self.unsaved {
            return Ok(None);
        }
        let title = self.plan.title.clone();
        let merged = self.with_disk().and_then(|(plan, notes, late)| {
            self.take_late(late);
            self.storage.save_plan_file(&self.plan_id, &plan).map(|_| notes)
        });
        let Err(why) = merged else {
            return Ok(merged.ok().filter(|n| !n.is_empty()).map(|n| format!("「{title}」: {}", n.join("。"))));
        };
        let copy = Plan { title: format!("{title}（保存できなかった編集）"), ..self.plan.clone() };
        // 移る先の新しいプランの ID は、まだファイルがないだけで決まっていることがある。重ならないように先の時刻で作る
        let id = self.storage.new_plan_id(platform::now_secs() + 1.0);
        self.storage.save_meta(&id, &plans::private_meta());
        self.storage.save_plan_file(&id, &copy)?;
        Ok(Some(format!("「{title}」に保存できなかったので、編集を「{}」に残しました: {why}", copy.title)))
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
            .child(div().min_w_0().child("まだ保存していません。軽減表がほかのウィンドウでも直されました"))
            .child(Button::new("merge-disk").xsmall().primary().flex_none().label("両方を合わせて保存").on_click(cx.listener(
                |this, _, _, cx| {
                    // 結果は下の帯に出る
                    let _ = this.merge_disk(cx);
                },
            )))
    }
}
