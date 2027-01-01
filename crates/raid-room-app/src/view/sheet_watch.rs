//! シート側で変わったものに、同期の前に気づく（docs/specs/sheet-sync.md の 5.14）。読むだけで、手元もシートも変えない

use super::*;

/// 見に行く間隔（秒）。使っているあいだは1分、ほかのアプリを使っているあいだは5分。
/// Google の読む回数の上限は、アプリを使う全員で分け合うため（1回に2つ読む）
const ACTIVE: f64 = 60.0;
const AWAY: f64 = 300.0;
/// 見に行く番が来たかを見る間隔（秒）。同期や戻ってきたときにも見に行くので、番は決まった時刻には来ない
const TICK: f64 = 5.0;

#[derive(Default)]
pub(super) struct Watch {
    /// まだ取り込んでいないものがある
    there: bool,
    /// 最後に見に行った（か、同期した）時刻
    at: Option<f64>,
    /// 何回目の確かめか。待つあいだに同期したり部屋を移ったりしたら、その答えは使わない
    turn: u64,
}

impl Watch {
    pub(super) fn there(&self) -> bool {
        self.there
    }

    /// 同期してそろった（`at` はその時刻）か、別の部屋に移った
    pub(super) fn reset(&mut self, at: Option<f64>) {
        (self.there, self.at, self.turn) = (false, at, self.turn + 1);
    }

    /// 見に行く番か。もう気づいていれば、同期するまで見に行かない
    fn due(&self, now: f64, every: f64) -> bool {
        !self.there && self.at.is_none_or(|at| !(0.0..every).contains(&(now - at)))
    }

    /// 見に行く。何回目かを返す
    fn begin(&mut self, now: f64) -> u64 {
        (self.at, self.turn) = (Some(now), self.turn + 1);
        self.turn
    }

    fn end(&mut self, turn: u64, there: bool) {
        if turn == self.turn {
            self.there = there;
        }
    }
}

impl PlannerView {
    /// シートの確かめを始める（起動したときに1回だけ呼ぶ）
    pub(super) fn watch_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // アプリに戻ってきたら、次の番を待たずに見る
        cx.observe_window_activation(window, |this, window, cx| this.peek_sheet(window.is_window_active(), cx)).detach();
        cx.spawn_in(window, async move |this, cx| {
            while this.update_in(cx, |this, window, cx| this.peek_sheet(window.is_window_active(), cx)).is_ok() {
                cx.background_executor().timer(std::time::Duration::from_secs_f64(TICK)).await;
            }
        })
        .detach();
    }

    /// シートに新しいものがあるかを、裏で見に行く。つながらないときなどは、何も言わずに次を待つ
    fn peek_sheet(&mut self, active: bool, cx: &mut Context<Self>) {
        let now = platform::now_secs();
        if self.sheets.busy.is_some() || !self.sheets.watch.due(now, if active { ACTIVE } else { AWAY }) {
            return;
        }
        let Ok(auth) = self.google_auth().and_then(|g| g.token_source()) else { return };
        let Some(seen) = self.room_as_synced() else { return };
        let turn = self.sheets.watch.begin(now);
        let sheets = raid_room_sheets::Sheets::new(self.room_id.clone(), auth, platform::http());
        let skills = self.skills.clone();
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { raid_room_sheets::room_has_news(&sheets, &skills, &seen).await }).await;
            let Ok(there) = found else { return };
            this.update(cx, |this, cx| {
                this.sheets.watch.end(turn, there);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 前に同期したときの、今いる部屋。まだ同期したことがなければ None
    pub(super) fn room_as_synced(&self) -> Option<raid_room_sheets::RoomSeen> {
        let sheet = self.room_sheet()?;
        let schedule = self.room.synced_schedule.clone()?;
        let plans = raid_room_store::plans_in(&self.plan_list, sheet, &self.room.order).into_iter().filter_map(|p| {
            let meta = if p.id == self.plan_id { self.meta.clone() } else { self.storage.load_meta(&p.id) };
            let synced = meta.synced.filter(|s| s.spreadsheet_id == sheet)?;
            Some((meta.sheet_plan?, Plan::from_json(&synced.plan_json).ok()?))
        });
        Some(raid_room_sheets::RoomSeen {
            title: self.room.title.clone(),
            plans: plans.collect(),
            removed: self.room.removed.iter().map(|r| r.id.clone()).collect(),
            schedule,
            people: self.room.people.clone(),
            id_salt: self.id_salt.clone(),
            today: platform::today(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{ACTIVE, AWAY, Watch};

    #[test]
    fn looks_once_a_minute_until_something_is_found() {
        let mut w = Watch::default();
        assert!(w.due(0.0, AWAY));
        let turn = w.begin(0.0);
        assert!(!w.due(30.0, ACTIVE));
        w.end(turn, false);
        assert!(!w.due(61.0, AWAY) && w.due(61.0, ACTIVE));
        let turn = w.begin(61.0);
        w.end(turn, true);
        assert!(w.there() && !w.due(1000.0, ACTIVE), "気づいたあとは、同期するまで見に行かない");
        w.reset(Some(1000.0));
        assert!(!w.there() && !w.due(1030.0, ACTIVE) && w.due(1061.0, ACTIVE));
    }

    /// 待つあいだに同期したら、同期の前に見た答えは使わない
    #[test]
    fn an_answer_from_before_the_sync_is_ignored() {
        let mut w = Watch::default();
        let turn = w.begin(0.0);
        w.reset(Some(5.0));
        w.end(turn, true);
        assert!(!w.there());
    }
}
