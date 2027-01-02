//! 時間軸に描く表1枚（docs/architecture.md の「画面」）。
//!
//! 編集する軽減表も、ログを映した読むだけの表（「振り返り」「ログから軽減を見る」）も、同じ `Table` が描く。
//! 表に足した表示は、どちらにも出る。編集できるかは `Table::editable` だけで決める。

use raid_room_core::{BossEvent, Member, PullView, Survival, Unusable};

use super::jobs::named_head_width;
use super::*;

/// 表1枚の、計算した結果・並べ方・見ている位置
pub(super) struct Board {
    /// 置いた時刻には使えない配置と、その理由
    pub(super) conflicts: HashMap<String, Unusable>,
    /// 軽減が足りない攻撃（時刻順の ID。死ぬ見込みの攻撃は除く）
    pub(super) shortfalls: Vec<String>,
    /// 死ぬ見込みの攻撃（時刻順の ID）
    pub(super) lethal: Vec<String>,
    /// 攻撃ごとの HP の判定（判定に使う1人。docs/specs/hp-check.md）
    pub(super) hp: HashMap<String, raid_room_core::Survival>,
    /// メンバーID → レーン（スキルID）の並び
    pub(super) lanes: HashMap<String, Vec<String>>,
    /// 圧縮表示でのレーン割り当て（配置ID → レーン番号）とメンバーごとのレーン数
    pub(super) packed: HashMap<String, usize>,
    pub(super) packed_lanes: HashMap<String, usize>,
    /// 1秒の高さ
    pub(super) pps: f32,
    /// 上の端の時刻
    pub(super) t0: f32,
    pub(super) body_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) scroll: ScrollHandle,
    /// メンバー領域の横スクロール量
    pub(super) h_off: f32,
    /// マウス位置の時刻
    pub(super) hover_t: Option<f32>,
}

impl Board {
    pub(super) fn new() -> Self {
        Self {
            conflicts: HashMap::new(),
            shortfalls: Vec::new(),
            lethal: Vec::new(),
            hp: HashMap::new(),
            lanes: HashMap::new(),
            packed: HashMap::new(),
            packed_lanes: HashMap::new(),
            pps: 7.0,
            t0: -10.0,
            body_bounds: Rc::new(Cell::new(Bounds::default())),
            scroll: ScrollHandle::new(),
            h_off: 0.0,
            hover_t: None,
        }
    }

    /// まとめて1行に出す攻撃のうち、HP の判定で知らせるもの（倒れる見込みか、余裕がない）。いちばん危ない1つ
    pub(super) fn most_at_risk<'a>(&self, group: &[&'a BossEvent]) -> Option<(&'a BossEvent, &Survival)> {
        let ratio = |s: &Survival| s.remaining as f64 / s.max_hp as f64;
        group
            .iter()
            .filter_map(|e| Some((*e, self.hp.get(&e.id)?)))
            .filter(|(_, s)| s.lethal() || s.risky())
            .min_by(|a, b| ratio(a.1).total_cmp(&ratio(b.1)))
    }

    /// 計算と並べ方をやり直す。`dragging`: 配置をドラッグ中（列が飛び回らないように、並べ方を保つ）。`log`: ログを映した表
    pub(super) fn refresh(&mut self, plan: &Plan, book: &SkillBook, ui: &UiSettings, dragging: bool, log: Option<&PullView>) {
        // 実際に使えたものなので、ログでは疑わない
        self.conflicts = match log {
            Some(_) => HashMap::new(),
            None => conflicts(plan, book).into_iter().map(|c| (c.placement_id, c.why)).collect(),
        };
        self.hp = plan
            .events
            .iter()
            .filter_map(|e| raid_room_core::worst_of(plan, e, survival(plan, book, log, e)).map(|s| (e.id.clone(), s)))
            .collect();
        self.lethal = plan.events.iter().filter(|e| self.hp.get(&e.id).is_some_and(|s| s.lethal())).map(|e| e.id.clone()).collect();
        // 倒れる見込みの攻撃は、ドクロで出すので「軽減が足りない攻撃」には数えない
        self.shortfalls =
            raid_room_core::shortfalls(plan, book).into_iter().filter(|e| !self.lethal.contains(&e.id)).map(|e| e.id.clone()).collect();
        let t_min = plan.events.iter().map(|e| e.time).fold(0.0f32, f32::min);
        self.t0 = (t_min - 10.0).min(-10.0);

        let unused = |m: &Member, skill: &str| {
            log.is_some_and(|l| l.slips.iter().any(|s| s.used.is_none() && s.member_id == m.id && s.skill_id == skill))
        };
        let mut lanes = HashMap::new();
        for m in &plan.members {
            let mut used: Vec<String> = book
                .for_member(m)
                .iter()
                .filter(|s| shows(ui, s))
                .filter(|s| plan.placements.iter().any(|p| p.member_id == m.id && p.skill_id == s.id) || unused(m, &s.id))
                .map(|s| s.id.clone())
                .collect();
            // ドラッグ中などでレーンが消えないよう、既存レーンは保持
            if let Some(prev) = self.lanes.get(&m.id).filter(|_| dragging) {
                for id in prev {
                    if !used.contains(id) {
                        used.push(id.clone());
                    }
                }
            }
            lanes.insert(m.id.clone(), used);
        }
        self.lanes = lanes;
        // ドラッグ中は割り当てを固定して、チップが列を飛び回らないようにする
        if compact(ui) && !dragging {
            self.pack(plan, book, ui, log);
        }
    }

    /// 圧縮表示: 時間が重ならない配置を同じレーンに詰める（効果時間とチップの高さで判定）
    fn pack(&mut self, plan: &Plan, book: &SkillBook, ui: &UiSettings, log: Option<&PullView>) {
        let chip_sec = chip_h(ui) / self.pps;
        let gap_sec = 3.0 / self.pps;
        let label_sec = 14.0 / self.pps;
        let slips = log.map_or(&[][..], |l| &l.slips);
        self.packed.clear();
        self.packed_lanes.clear();
        for m in &plan.members {
            let visible = self.lanes.get(&m.id).cloned().unwrap_or_default();
            let mut items: Vec<(f32, f32, String)> = plan
                .placements
                .iter()
                .filter(|p| p.member_id == m.id && visible.contains(&p.skill_id))
                .filter_map(|p| {
                    let skill = book.get(&p.skill_id)?;
                    let mut end = p.time + skill.duration.max(chip_sec) + gap_sec;
                    // チップの下に出す短い文字の分
                    if self.conflicts.contains_key(&p.id) || slips.iter().any(|s| s.used.as_ref() == Some(&p.id)) {
                        end = end.max(p.time + chip_sec + label_sec + gap_sec);
                    }
                    Some((p.time, end, p.id.clone()))
                })
                .collect();
            let unused = slips.iter().enumerate().filter(|(_, s)| s.used.is_none() && s.member_id == m.id && visible.contains(&s.skill_id));
            items.extend(unused.map(|(i, s)| (s.time, s.time + chip_sec + gap_sec, slip_key(i))));
            items.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut lane_end: Vec<f32> = Vec::new();
            for (start, end, id) in items {
                let lane = match lane_end.iter().position(|e| *e <= start) {
                    Some(i) => i,
                    None => {
                        lane_end.push(f32::MIN);
                        lane_end.len() - 1
                    }
                };
                lane_end[lane] = end;
                self.packed.insert(id, lane);
            }
            self.packed_lanes.insert(m.id.clone(), lane_end.len());
        }
    }

    pub(super) fn y_of(&self, t: f32) -> f32 {
        (t - self.t0) * self.pps
    }

    pub(super) fn time_at_window_y(&self, y: Pixels) -> f32 {
        let b = self.body_bounds.get();
        (f32::from(y) - f32::from(b.origin.y)) / self.pps + self.t0
    }

    /// 時刻が画面の外なら、見えるところまで動かす（打ち込んで遠くへ動かしたものを見失わないように）
    pub(super) fn show_time(&mut self, t: f32) {
        let y = self.y_of(t) + f32::from(self.scroll.offset().y);
        if !(0.0..f32::from(self.scroll.bounds().size.height)).contains(&y) {
            self.scroll_to_time(t);
        }
    }

    /// 時刻 `end` が画面の下から4分の1に来るところを見せる（画面に収まるなら始めから）。`view_h`: 表の高さ。
    /// `scroll_to_bottom` は、描く範囲を決めたあとに効くので使わない（最初の1枚が空になる）
    pub(super) fn scroll_to_end(&mut self, end: f32, view_h: f32) {
        self.scroll.set_offset(point(px(0.0), px((view_h * 0.75 - self.y_of(end)).min(0.0))));
    }

    pub(super) fn scroll_to_time(&mut self, t: f32) {
        let y = (self.y_of(t) - 200.0).max(0.0);
        self.scroll.set_offset(point(px(0.0), px(-y)));
    }
}

/// 「表示」の設定で、表と一覧に出すスキルか
pub(super) fn shows(ui: &UiSettings, skill: &Skill) -> bool {
    if ui.mit_only { matches!(skill.kind, Kind::Mit | Kind::Barrier | Kind::Invuln) } else { !(ui.no_heal_spells && skill.is_heal_spell()) }
}

/// 攻撃を受ける人ごとの HP の判定（ログなら、そのとき倒れていた人を除く）
fn survival(plan: &Plan, book: &SkillBook, log: Option<&PullView>, ev: &BossEvent) -> Vec<Survival> {
    log.map_or_else(|| raid_room_core::survival(plan, book, ev), |l| l.survival(book, ev))
}

/// `Board::packed` での、使わなかった軽減（`PullView::slips` の番号）の名前
pub(super) fn slip_key(i: usize) -> String {
    format!("slip-{i}")
}

/// 圧縮表示か（「全員」のときは常に圧縮）
fn compact(ui: &UiSettings) -> bool {
    ui.compact || ui.fit_all
}

/// アイコンのみの表示か（「全員」のときは常にアイコンのみ）
fn icon_only(ui: &UiSettings) -> bool {
    ui.icon_only || ui.fit_all
}

/// チップの高さ（圧縮の詰め方もこれで決める）。「全員」も通常のアイコン表示と同じ大きさ。
/// 列幅には左右されない（列幅は詰め方で決まるので、ここが列幅で変わると詰め方と列幅が互いに揺れる）
fn chip_h(ui: &UiSettings) -> f32 {
    if icon_only(ui) { 24.0 } else { 20.0 }
}

/// 描く表1枚。描画は `header.rs`・`body.rs`・`timeline.rs`・`side_event.rs`・`log_marks.rs`
#[derive(Clone, Copy)]
pub(super) struct Table<'a> {
    /// アイコンの画像、選んでいるもの
    pub(super) app: &'a PlannerView,
    pub(super) plan: &'a Plan,
    pub(super) book: &'a SkillBook,
    pub(super) board: &'a Board,
    pub(super) ui: &'a UiSettings,
    /// 表示メニューで隠したメンバー
    pub(super) hidden: &'a [String],
    /// 「自分」のメンバー
    pub(super) me: Option<&'a str>,
    /// ログを映した表なら、その中身。このときは読むだけ
    pub(super) log: Option<&'a PullView>,
}

impl<'a> Table<'a> {
    pub(super) fn editable(&self) -> bool {
        self.log.is_none()
    }

    /// 攻撃を選んだことにする値
    pub(super) fn event_selection(&self) -> fn(String) -> Selection {
        if self.editable() { Selection::Event } else { Selection::LogEvent }
    }

    /// 配置を選んだことにする値
    pub(super) fn placement_selection(&self) -> fn(String) -> Selection {
        if self.editable() { Selection::Placement } else { Selection::LogUse }
    }

    pub(super) fn survival(&self, ev: &BossEvent) -> Vec<Survival> {
        survival(self.plan, self.book, self.log, ev)
    }

    /// 置いた時刻に使えない理由の文
    pub(super) fn unusable_text(&self, why: &Unusable) -> String {
        match why {
            Unusable::Recasting(at) => format!("リキャストが間に合いません（{} から使えます）", format_time(*at)),
            Unusable::NeedsFirst(first) => {
                let name = self.book.get(&first.skill).map_or("先のスキル", |s| &s.name);
                format!("先に「{name}」が要ります（使ってから{:.0}秒の間だけ使えます）。軽減やバリアに数えていません", first.within)
            }
        }
    }

    pub(super) fn is_me(&self, m: &Member) -> bool {
        self.me == Some(m.id.as_str())
    }

    pub(super) fn compact(&self) -> bool {
        compact(self.ui)
    }

    pub(super) fn icon_only(&self) -> bool {
        icon_only(self.ui)
    }

    pub(super) fn chip_h(&self) -> f32 {
        chip_h(self.ui)
    }

    pub(super) fn y_of(&self, t: f32) -> f32 {
        self.board.y_of(t)
    }

    /// 時間軸に出すメンバー（表示メニューで隠した人を除く）
    pub(super) fn visible_members(&self) -> Vec<&'a Member> {
        self.plan.members.iter().filter(|m| !self.hidden.contains(&m.id)).collect()
    }

    pub(super) fn lane_count(&self, member_id: &str) -> usize {
        if self.compact() {
            return self.board.packed_lanes.get(member_id).copied().unwrap_or(0).max(2);
        }
        // 編集する表では、スキルを足すための空きを1列残す
        self.board.lanes.get(member_id).map_or(0, |l| l.len()).max(MIN_LANES) + usize::from(self.editable())
    }

    pub(super) fn lane_w(&self) -> f32 {
        if self.ui.fit_all {
            // 「全員」: 表示中のメンバーが画面の幅に収まるよう、列を少しだけ（22〜30px）縮める
            let members = self.visible_members();
            let lanes: usize = members.iter().map(|m| self.lane_count(&m.id)).sum();
            let fixed = members.len() as f32 * (self.memo_w() + COL_PAD * 2.0);
            let avail = f32::from(self.board.body_bounds.get().size.width) - LEFT_W - fixed;
            if lanes > 0 && avail > 0.0 {
                return (avail / lanes as f32).clamp(22.0, LANE_W_ICON);
            }
            return LANE_W_ICON;
        }
        if self.icon_only() { LANE_W_ICON } else { LANE_W_NAME }
    }

    /// メンバー列のメモ欄に本文を出すか（隠したとき・「全員」のときはコメントのアイコンだけ。ログにコメントはない）
    pub(super) fn memo_text(&self) -> bool {
        self.ui.show_notes && !self.ui.fit_all && self.editable()
    }

    /// メンバー列の右端にあるメモ欄の幅（ログでは、倒れた印を出す）
    pub(super) fn memo_w(&self) -> f32 {
        if self.memo_text() { 132.0 } else { 18.0 }
    }

    /// 中身（スキルとメモ）に要る列の幅
    fn content_width(&self, member_id: &str) -> f32 {
        self.lane_count(member_id) as f32 * self.lane_w() + self.memo_w() + COL_PAD * 2.0
    }

    /// 列の幅。見出しに名前を出すときは、名前も入る幅
    pub(super) fn column_width(&self, member_id: &str) -> f32 {
        let content = self.content_width(member_id);
        match self.plan.member(member_id).filter(|_| self.named_heads()) {
            Some(m) => content.max(named_head_width(&m.name, self.is_me(m))),
            None => content,
        }
    }

    /// 列の見出しにジョブの名前も出すか。どの列もそろえる（1つでも入らなければ、すべてアイコンだけ）。
    /// 狭い列は、画面の余りで足りるときだけ広げる（名前のために横スクロールを増やさない）
    pub(super) fn named_heads(&self) -> bool {
        let widths = self.visible_members().into_iter().map(|m| (self.content_width(&m.id), named_head_width(&m.name, self.is_me(m))));
        let (fits, total) = widths.fold((true, 0.0), |(fits, sum), (has, needs)| (fits && needs <= has, sum + has.max(needs)));
        fits || total <= self.viewport_members_width()
    }

    pub(super) fn members_width(&self) -> f32 {
        self.visible_members().iter().map(|m| self.column_width(&m.id)).sum::<f32>()
    }

    pub(super) fn viewport_members_width(&self) -> f32 {
        (f32::from(self.board.body_bounds.get().size.width) - LEFT_W).max(1.0)
    }

    pub(super) fn max_h_off(&self) -> f32 {
        (self.members_width() - self.viewport_members_width()).max(0.0)
    }

    /// 横にずらす量。表が広くなって（窓や左の列の幅）、覚えた量では右に空きができるなら、右の端まで
    pub(super) fn h_off(&self) -> f32 {
        self.board.h_off.min(self.max_h_off())
    }

    /// 時刻の表示（通し時間 + フェーズ内時間）
    pub(super) fn time_label(&self, t: f32) -> (String, Option<String>) {
        let rel = self.plan.phase_at(t).filter(|ph| ph.start > 0.0).map(|ph| format!("{} {}", ph.name, format_time(t - ph.start)));
        (format_time(t), rel)
    }

    /// 表の全体（見出し・時間軸・横スクロールバー）
    pub(super) fn render(&self, window: &Window, cx: &mut Context<PlannerView>) -> AnyElement {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.render_header(cx))
            .child(self.render_body(window, cx))
            .children(self.render_hbar(cx))
            .into_any_element()
    }
}

impl PlannerView {
    /// 見えている表（ログの画面ならログを映したもの、ほかは開いている軽減表）
    pub(super) fn table(&self) -> Table<'_> {
        if let Some(live) = self.shown_log() {
            return live.table(self);
        }
        let me = self.my_member().map(|m| m.id.as_str());
        let hidden = &self.meta.hidden_members;
        Table { app: self, plan: &self.plan, book: &self.book, board: &self.board, ui: &self.ui, hidden, me, log: None }
    }

    /// 見えている表の `Board`
    pub(super) fn shown_board(&self) -> &Board {
        self.shown_log().map_or(&self.board, |l| &l.board)
    }

    pub(super) fn shown_board_mut(&mut self) -> &mut Board {
        if self.shown_log().is_some() { &mut self.live_mut(self.mode != Mode::Log).board } else { &mut self.board }
    }

    pub(super) fn set_h_off(&mut self, v: f32) {
        let max = self.table().max_h_off();
        self.shown_board_mut().h_off = v.clamp(0.0, max);
    }

    /// 拡大の割合を変える（`pps`: 1秒の高さ）
    pub(super) fn set_pps(&mut self, pps: f32) {
        self.shown_board_mut().pps = pps.clamp(2.0, 40.0);
        self.refresh();
    }

    /// 画面上の y 位置の時刻を動かさずにズームする
    pub(super) fn zoom_at(&mut self, factor: f32, window_y: Pixels) {
        let board = self.shown_board();
        let t = board.time_at_window_y(window_y);
        let offset = f32::from(board.scroll.offset().y);
        let view_top = f32::from(board.body_bounds.get().origin.y) - offset;
        let mouse_rel = f32::from(window_y) - view_top;
        self.set_pps(board.pps * factor);
        let board = self.shown_board();
        let y = (board.y_of(t) - mouse_rel).max(0.0);
        board.scroll.set_offset(point(px(0.0), px(-y)));
    }
}
