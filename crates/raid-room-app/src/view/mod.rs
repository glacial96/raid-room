//! タイムライン画面（縦=時間、横=メンバー）。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName as Ic;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::{Popover, PopoverState};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Sizable, checkbox};
use gpui_kit::component::{Icon, Selectable};
use gpui_kit::prelude::*;
use gpui_kit::*;
use raid_room_core::job::{Role, job_name, role_of};
use raid_room_core::{
    Availability, BossEvent, CommentTarget, DamageType, Kind, Plan, Skill, SkillBook, SkillLibrary, availability, conflicts, coverage_at,
    format_time, member_coverage_at,
};

use crate::platform;
use crate::theme::{self, *};
use board::{Board, Table};
use raid_room_store::{Storage, UiSettings};

mod board;
mod body;
mod bound;
mod calendar;
mod disk;
mod edit;
mod fflogs_login;
mod google_login;
mod header;
mod history;
mod import;
mod jobs;
mod live;
mod live_side;
mod log_marks;
mod members;
mod mine;
mod patch;
mod people;
mod plans;
mod review;
mod room;
mod schedule;
mod schedule_edit;
mod schedule_history;
mod sheet_watch;
mod sheets;
mod side;
mod side_comments;
mod side_event;
mod side_member;
mod sidebar;
mod start;
mod sync_news;
mod time_input;
mod timeline;
mod toolbar;

#[cfg(test)]
mod comment_tests;
#[cfg(test)]
mod people_tests;
#[cfg(test)]
mod room_tests;
#[cfg(test)]
mod schedule_edit_tests;
#[cfg(test)]
mod sync_news_tests;
#[cfg(test)]
mod tests;

const TIME_W: f32 = 84.0;
const EVENT_W: f32 = 246.0;
const COV_W: f32 = 132.0;
/// レーン幅（名前つき / アイコンのみ）
const LANE_W_NAME: f32 = 118.0;
const LANE_W_ICON: f32 = 30.0;
/// メンバー列の左右の余白
const COL_PAD: f32 = 5.0;
const MIN_LANES: usize = 2;
/// スキルの列見出しの高さ（名前を2行まで出す）
const LANE_HEAD_H: f32 = 32.0;
const HEADER_H: f32 = 64.0;
const SIDE_W: f32 = 340.0;
const LEFT_W: f32 = TIME_W + EVENT_W + COV_W;

#[derive(Clone, Debug, PartialEq)]
enum Selection {
    None,
    Placement(String),
    Event(String),
    /// メンバー列の空きをクリックした（スキル選択中）
    Slot {
        member_id: String,
        time: f32,
    },
    /// プラン全体へのコメント
    Notes,
    /// 軽減表の列の編集（ジョブ・並び順）
    Member(String),
    /// FF Logs から取り込み
    Import,
    /// 部屋の同期
    Sheets,
    /// スキル定義のパッチを変える
    Patch,
    /// 日程の練習日（ID）
    Session(String),
    /// 日程に練習日を足す（カレンダーで選ぶ）
    NewSessions,
    /// 部屋のメンバー（ID）
    Person(String),
    /// 自分の担当（選んでいなければ、だれが自分かを選ぶ）
    Mine,
    /// 「振り返り」「ログから軽減を見る」の攻撃と、使った軽減（ログの ID）。
    /// 軽減表のものと別にして、編集の操作（移動・削除・名前など）が効かないようにする
    LogEvent(String),
    LogUse(String),
}

impl Selection {
    /// 表の行として選んでいる攻撃
    fn event_id(&self) -> Option<&str> {
        match self {
            Selection::Event(id) | Selection::LogEvent(id) => Some(id),
            _ => None,
        }
    }
}

/// 見ている画面（docs/specs/rooms.md）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// 部屋に入る・作る
    Start,
    /// 軽減表（プラン）
    Plan,
    /// 開いている軽減表の予定と、練習のログの最新の回を比べる（docs/specs/live-review.md）
    Review,
    /// 部屋の日程と出欠
    Schedule,
    /// 部屋のメンバーと、出すことのあるジョブ
    Members,
    /// 部屋や軽減表と関係なく、ログに入っていた軽減を見る
    Log,
}

impl Mode {
    /// 開いている軽減表の画面か
    fn has_plan(self) -> bool {
        matches!(self, Mode::Plan | Mode::Review)
    }

    fn shows_log(self) -> bool {
        matches!(self, Mode::Review | Mode::Log)
    }
}

/// FF Logs から取り込んだプランの反映のしかた
#[derive(Clone, Copy, PartialEq, Debug)]
enum ImportMode {
    /// 新しいプランとして開く（今のプランはそのまま残る）
    NewPlan,
    /// 今のプランを置き換える
    Replace,
    /// 攻撃のタイムラインだけ差し替える（メンバーと割り当ては残す）
    EventsOnly,
    /// プランは変えずに、練習のログと照合する（使わなかった・早い・遅い・予定外）
    Compare,
}

/// 照合に使った練習のログと、その結果。プランを直すたびに結果を計算し直すので、一覧もその場で変わる
struct ReviewLog {
    /// どのログと照合したか（ボスの名前と何回目か）
    label: String,
    pulls: Vec<raid_room_core::Pull>,
    result: ReviewResult,
    /// 前の練習日の控え（1晩ぶんの照合で、残っているとき）
    before: Option<raid_room_core::PracticeDay>,
    /// 予定のほうを動かす案（いつも同じだけずれている軽減）
    retimes: Vec<raid_room_core::Retime>,
    /// ログの攻撃が、プランの攻撃と合っている（違うボスのログではない）
    same_boss: bool,
    /// 攻撃が合わなくても、結果を見る（攻撃の名前を自分で付けたプラン）
    anyway: bool,
    /// 一覧で押した行と、その軽減（予定にない使用なら None）。軽減表で枠を付ける
    pointed: Option<(String, Option<String>)>,
}

enum ReviewResult {
    /// 1つの戦闘との照合
    One(raid_room_core::Review),
    /// 1晩の練習をまとめた照合
    Night(raid_room_core::PracticeSummary),
}

struct Drag {
    id: String,
    start_y: f32,
    start_time: f32,
    moved: bool,
}

/// 矢印で動かしているスキル。1回押すごとに決め直すと、通っただけの攻撃に結び付くので、動かし始めの結び付きを覚えておく
struct Nudge {
    id: String,
    /// 動かし始めの結び付き
    start: Option<String>,
    /// 前に押したあとの時刻と結び付き（ほかの操作で変わっていたら、動かし始めからにする）
    after: (f32, Option<String>),
}

pub struct PlannerView {
    plan: Plan,
    /// スキル定義（パッチごと）
    skills: SkillLibrary,
    /// 開いているプランのパッチの定義（`pick_book` で選ぶ）
    book: SkillBook,
    /// パッチを変える画面で選んだパッチ
    patch_target: Option<String>,
    /// このウィンドウが最後に読んだ・保存したプランのファイルの中身（ほかのウィンドウが書いたかを見分ける）
    disk_text: Option<String>,
    /// ほかのウィンドウ（もう1つ起動したアプリ）が同じプランを保存した。合わせるまで保存しない（`disk.rs`）
    disk_changed: bool,
    /// このウィンドウの編集が、まだファイルに入っていない（ほかのウィンドウとのぶつかり、書き込みの失敗）
    unsaved: bool,
    /// 部屋（日程・メンバー）の変更を、ファイルに書けていない
    room_unsaved: bool,
    /// 保存できていないことを、閉じる前にもう知らせた（編集すると、また知らせる）
    close_told: bool,
    /// 開いている軽減表の、計算した結果と見ている位置
    board: board::Board,
    /// 元に戻す / やり直し
    history: history::History,
    selection: Selection,
    drag: Option<Drag>,
    nudge: Option<Nudge>,
    /// 「タイミングを合わせる攻撃」の一覧を開いているスキル（開いているあいだは、説明を重ねない）
    link_menu: Option<String>,
    /// テーマ・表示モード（保存される）
    ui: UiSettings,
    /// 横スクロールバーをドラッグ中なら、つまみの左端からつかんだ位置までの幅
    hbar_drag: Option<f32>,
    /// 左の列の境目を引っぱっているあいだの、つかんだ位置と境目の差
    side_drag: Option<f32>,
    /// キャッシュ済みのアイコンファイル名
    icons_ready: HashSet<String>,
    /// 新しい版（あればツールバーで知らせる）
    update_available: Option<platform::update::Release>,
    /// コメントの入力欄と書きかけ
    comments: side_comments::CommentBox,
    /// 選んでいる攻撃の名前
    event_name: bound::BoundInput,
    /// 選んでいる攻撃・スキルの時刻の欄
    time_input: time_input::TimeInput,
    /// 日程の画面
    days: schedule::Days,
    mode: Mode,
    /// いる部屋（スプレッドシートの ID。入っていなければ `raid_room_store::LOCAL_ROOM`）と、その控え。
    /// 開いているプランの部屋とは限らない（部屋にいるまま「自分だけ」のプランも開ける。`plan_is_in_room`）
    room_id: String,
    room: raid_room_store::Room,
    /// 最後に読んだ・保存した部屋のファイルの中身（ほかのウィンドウが書いたかを見分ける）
    room_seen: raid_room_store::Room,
    /// 部屋の名前の欄（部屋のメニューの中）
    room_name: bound::BoundInput,
    /// メンバーの画面
    members: members::MembersPage,
    /// 招待のリンクをコピーしたことを、少しのあいだ見せる
    invite_copied: bool,
    start: start::StartForm,
    mine: mine::Mine,
    /// ウィンドウのタイトルに出している文字（変わったときだけ入れ直す）
    window_title: String,
    /// プランの名前（プランのメニューの中）
    plan_title: bound::BoundInput,
    /// 左の列に出す一覧（プランを開く・同期するたびに読み直す）
    plan_list: Vec<raid_room_store::PlanEntry>,
    /// 削除の確認を出しているプラン
    confirm_delete: Option<String>,
    /// 左の列で「…」のメニューを開いているプラン
    row_menu: Option<String>,
    url_input: Entity<InputState>,
    sheets: sheets::SheetPanel,
    /// ID の末尾に付ける、この起動だけの文字列（ほかの PC とぶつからないように。テストでは空）
    id_salt: String,
    /// 開いているプランの ID（なければ空）と、その付属情報（部屋・同期の記録）
    plan_id: String,
    meta: raid_room_store::PlanMeta,
    import_mode: ImportMode,
    /// URL だけではどの戦闘か決まらず、選んでもらっているところ
    import_ask: Option<import::Ask>,
    /// 今のプランを照合したログ（別のプランを開くと消す）
    review_log: Option<ReviewLog>,
    /// 前の練習日から直った軽減の一覧を開いている
    show_fixed: bool,
    /// 「振り返り」と「ログから軽減を見る」のログ（どちらも保存しない）
    review: live::LiveLog,
    log: live::LiveLog,
    importing: bool,
    import_msg: Option<import::Note>,
    /// FF Logs へのログイン（ID を保存してあるとき）
    ff_login: Option<std::sync::Arc<raid_room_fflogs::login::UserLogin>>,
    ff_id_input: Entity<InputState>,
    /// ログインの設定を開いている（ログインしていても、変えるために開いたとき）
    ff_setup_open: bool,
    ff_msg: Option<String>,
    /// Redirect URLs の値を写した（アイコンで知らせる）
    ff_copied: bool,
    /// ブラウザで FF Logs にログインするのを待っている
    ff_wait: Option<fflogs_login::LoginWait>,
    author: String,
    status: SharedString,
    /// 通信をせず、この PC の認証情報も読まない（テスト用）
    offline: bool,
    /// 保存先
    storage: Storage,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

/// 起動時に読み込む材料。テストでは保存先やネットワークに触れない形で作る。
pub struct Startup {
    pub plan: Plan,
    /// 開いているプランの ID（保存先のファイル名）。空なら、まだプランがないので初めの画面を出す
    pub plan_id: String,
    /// プランごとの付属情報（部屋と同期の記録）
    pub meta: raid_room_store::PlanMeta,
    pub skills: SkillLibrary,
    pub ui: UiSettings,
    /// ステータスバーに出す知らせ（スキル定義の読み込みエラーなど）
    pub status: String,
    /// true なら、通信をせず、この PC の認証情報も読まない（テスト用）
    pub offline: bool,
    /// 保存先
    pub storage: Storage,
}

impl Startup {
    /// 保存先から読み込む（普段の起動）
    pub fn load(storage: Storage) -> Self {
        let (skills, skill_msg) = storage.load_skills();
        let mut ui = storage.load_ui_settings();
        let plans = storage.list_plans();
        room::first_room(&storage, &mut ui, &plans);
        // 前回開いていたプラン → 部屋のプランで最近のもの → どれか最近のもの。1つもなければ初めの画面
        let mut ids: Vec<(bool, bool, &str)> =
            plans.iter().map(|p| (p.id != ui.current_plan, p.room != ui.current_room, p.id.as_str())).collect();
        ids.sort_by_key(|p| (p.0, p.1));
        let found = ids.into_iter().find_map(|(.., id)| storage.load_plan_file(id).map(|p| (id.to_string(), p)));
        let (plan_id, plan) = found.unwrap_or_default();
        if ui.current_plan != plan_id {
            ui.current_plan = plan_id.clone();
            storage.save_ui_settings(&ui);
        }
        let meta = storage.load_meta(&plan_id);
        Self { plan, plan_id, meta, skills, ui, status: skill_msg.unwrap_or_default(), offline: false, storage }
    }

    /// この PC の保存先・通信・認証に触れない（テスト用）。保存はメモリの保存先に、本番と同じ流れで行う
    #[cfg(test)]
    pub fn offline(plan: Plan) -> Self {
        let storage = Storage::memory();
        storage.save_plan_file("test", &plan).expect("メモリへの保存は失敗しない");
        Self {
            plan,
            plan_id: "test".into(),
            meta: raid_room_store::PlanMeta::default(),
            skills: SkillLibrary::bundled(),
            ui: UiSettings::default(),
            status: String::new(),
            offline: true,
            storage,
        }
    }
}

impl PlannerView {
    pub fn new(storage: Storage, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_startup(Startup::load(storage), window, cx)
    }

    pub fn with_startup(start: Startup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Startup { plan, plan_id, meta, skills, ui, status, offline, storage } = start;
        let book = skills.for_plan(&plan).unwrap_or(skills.latest()).clone();
        let days = schedule::Days::new(window, cx);
        // 書きかけのまま閉じても、書いたものを残す
        let closing = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| closing.update(cx, |this, cx| this.ready_to_close(cx)).unwrap_or(true));
        // 開くプランが部屋のものなら、その部屋にいる
        let room_id = match meta.room_id() {
            raid_room_store::LOCAL_ROOM if !ui.current_room.is_empty() => ui.current_room.clone(),
            room => room.to_string(),
        };
        let event_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("攻撃の名前"));
        let sub_ev = cx.subscribe_in(&event_name_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_event_name(cx);
            }
        });
        let plan_title_input = cx.new(|cx| InputState::new(window, cx).placeholder("軽減表の名前"));
        let sub_t = cx.subscribe_in(&plan_title_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_plan_title(cx);
            }
        });
        let room_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("部屋の名前"));
        let sub_r = cx.subscribe_in(&room_name_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_room_name(cx);
            }
        });
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder("https://ja.fflogs.com/reports/...?fight=6"));
        let ff_client_id = storage.fflogs_client_id().unwrap_or_default();
        let ff_login = (!offline && !ff_client_id.is_empty()).then(|| platform::fflogs_login(&ff_client_id));
        let ff_id_input = cx.new(|cx| InputState::new(window, cx).placeholder("Client ID").default_value(ff_client_id));
        let sub_ff = cx.subscribe_in(&ff_id_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.fflogs_login_start(cx);
            }
        });
        let review = live::LiveLog::new(true, book.clone(), window, cx);
        let log = live::LiveLog::new(false, book.clone(), window, cx);
        let mut this = Self {
            history: history::History::new(&plan),
            plan,
            skills,
            book,
            patch_target: None,
            disk_text: storage.plan_file_text(&plan_id),
            disk_changed: false,
            unsaved: false,
            room_unsaved: false,
            close_told: false,
            board: board::Board::new(),
            selection: Selection::None,
            drag: None,
            nudge: None,
            link_menu: None,
            ui,
            hbar_drag: None,
            side_drag: None,
            icons_ready: HashSet::new(),
            update_available: None,
            comments: side_comments::CommentBox::new(side_comments::kept_drafts(&storage), window, cx),
            event_name: bound::BoundInput::new(event_name_input),
            time_input: time_input::TimeInput::new(window, cx),
            days,
            mode: if plan_id.is_empty() { Mode::Start } else { Mode::Plan },
            room_id: room_id.clone(),
            room: storage.load_room(&room_id),
            room_seen: storage.load_room(&room_id),
            room_name: bound::BoundInput::new(room_name_input),
            members: members::MembersPage::new(window, cx),
            invite_copied: false,
            start: start::StartForm::new(window, cx),
            mine: mine::Mine::default(),
            window_title: String::new(),
            plan_title: bound::BoundInput::new(plan_title_input),
            plan_list: Vec::new(),
            confirm_delete: None,
            row_menu: None,
            url_input,
            sheets: sheets::SheetPanel::new(),
            id_salt: if offline { String::new() } else { platform::random_token(3) },
            plan_id,
            meta,
            import_mode: ImportMode::NewPlan,
            import_ask: None,
            review_log: None,
            show_fixed: false,
            review,
            log,
            importing: false,
            import_msg: None,
            ff_login,
            ff_id_input,
            ff_setup_open: false,
            ff_msg: None,
            ff_copied: false,
            ff_wait: None,
            author: platform::author(),
            // ステータスバーは知らせる必要があるときだけ出す（普段の読み込み・保存は出さない）
            status: status.into(),
            offline,
            storage,
            focus: cx.focus_handle(),
            _subs: vec![sub_ev, sub_t, sub_r, sub_ff],
        };
        this.refresh_plan_list();
        this.refresh();
        if !this.offline {
            this.load_icons(cx);
            this.check_update(cx);
            this.watch_sheet(window, cx);
        }
        this
    }

    /// 新しい版があるか、裏で確かめる（確かめる先が入っていない版では何もしない。失敗しても何も出さない）
    fn check_update(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = platform::update::repo() else { return };
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { platform::update::check(platform::http().as_ref(), repo, platform::update::CURRENT).await })
                .await;
            if let Some(release) = found {
                this.update(cx, |this, cx| {
                    this.update_available = Some(release);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// アイコンをキャッシュから読み、足りないものは裏で取得する。
    fn load_icons(&mut self, cx: &mut Context<Self>) {
        let mut missing = Vec::new();
        for f in self.book.all().iter().filter_map(|s| s.icon_file()).chain(jobs::icon_files()) {
            if platform::icon_path(&f).exists() {
                self.icons_ready.insert(f);
            } else {
                missing.push(f);
            }
        }
        if missing.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let ok = cx.background_executor().spawn(async move { platform::fetch_icons(&missing) }).await;
            this.update(cx, |this, cx| {
                this.icons_ready.extend(ok);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn icon(&self, skill: &Skill, size: f32) -> AnyElement {
        match skill.icon_file().filter(|f| self.icons_ready.contains(f)) {
            Some(f) => img(platform::icon_path(&f)).flex_none().size(px(size)).rounded_sm().into_any_element(),
            None => div().flex_none().size(px(size)).rounded_sm().bg(surface_hover()).into_any_element(),
        }
    }
}

/// アイコンだけのボタン（ツールチップ必須）
fn icon_btn(id: &'static str, icon: Ic, tooltip: impl Into<SharedString>) -> Button {
    Button::new(id).small().ghost().icon(icon).tooltip(tooltip)
}

/// 物理・魔法などの攻撃の種類を表すアイコン
fn dmg_icon(t: DamageType, size: f32) -> Svg {
    let path = match t {
        DamageType::Physical => "icons/sword.svg",
        DamageType::Magic => "icons/wand-sparkles.svg",
        DamageType::Unique => "icons/sparkle.svg",
        DamageType::Unknown => "icons/circle-question-mark.svg",
    };
    svg().path(path).flex_none().size(px(size))
}

fn skill_summary(s: &Skill) -> String {
    let mut parts = vec![s.target.label().to_string(), s.kind.label().to_string()];
    if s.kind == Kind::Mit {
        if s.physical == s.magic {
            parts.push(format!("{}%", s.physical));
        } else {
            parts.push(format!("物理{}% 魔法{}%", s.physical, s.magic));
        }
    }
    if s.duration > 0.0 {
        parts.push(format!("効果{}秒", s.duration));
    }
    if s.gcd {
        parts.push("GCD".into());
    } else {
        match s.recast_min {
            Some(min) => parts.push(format!("リキャスト{min}〜{}秒", s.recast)),
            None => parts.push(format!("リキャスト{}秒", s.recast)),
        }
    }
    if s.charges > 1 {
        parts.push(format!("{}チャージ", s.charges));
    }
    parts.join(" · ")
}

impl Render for PlannerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drop_stale_selection();
        self.sync_name_inputs(window, cx);
        self.mark_sheet_read();
        let sidebar = self.mode != Mode::Start || self.room_sheet().is_some() || !self.plan_list.is_empty();
        // 練習日の欄や、足すカレンダーが閉じたあとも、Ctrl+Z が届くように
        if self.days.is_focused(window, cx) && self.editing_field().is_none() && self.selection != Selection::NewSessions {
            self.focus.focus(window, cx);
        }
        let naming = self.members.name_focused(window, cx) && !matches!(self.selection, Selection::Person(_));
        if naming || (self.members.is_focused(window, cx) && self.mode != Mode::Members) {
            self.focus.focus(window, cx);
        }
        if self.start.is_focused(window, cx) && self.mode != Mode::Start {
            self.focus.focus(window, cx);
        }
        // 入力欄で文字を打っているときは、矢印キーや Delete を時間軸の操作に使わない
        let input_focused = [&self.comments.input, &self.url_input, &self.review.url, &self.log.url, &self.ff_id_input]
            .iter()
            .any(|i| i.focus_handle(cx).is_focused(window))
            || [&self.event_name, &self.plan_title, &self.room_name].into_iter().any(|b| b.is_focused(window, cx))
            || self.days.is_focused(window, cx)
            || self.members.is_focused(window, cx)
            || self.time_input.is_focused(window, cx)
            || self.start.is_focused(window, cx);
        // ウィンドウのタイトルに部屋の名前
        let title = match self.room_title() {
            "" => "レイドルーム".to_string(),
            room => format!("{room} — レイドルーム"),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg())
            .text_color(text_main())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                if input_focused {
                    return;
                }
                let m = &ev.keystroke.modifiers;
                if m.control || m.platform {
                    match ev.keystroke.key.as_str() {
                        "z" if m.shift => this.redo_here(cx),
                        "z" => this.undo_here(cx),
                        "y" => this.redo_here(cx),
                        _ => {}
                    }
                    return;
                }
                let step = if ev.keystroke.modifiers.shift { 5.0 } else { 1.0 };
                match ev.keystroke.key.as_str() {
                    "up" => this.move_selected(-step, cx),
                    "down" => this.move_selected(step, cx),
                    // 攻撃は Delete だけで消す（Backspace の打ち間違いで取り込んだ攻撃を消さないように）
                    "delete" => this.delete_selected(cx),
                    "backspace" if !matches!(this.selection, Selection::Event(_)) => this.delete_selected(cx),
                    "escape" => {
                        this.selection = Selection::None;
                        this.days.range = None;
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            // 横スクロールバーのドラッグは、ポインタがバーから外れてもボタンを離すまで追う
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.drag_side(ev, window, cx);
                if this.hbar_drag.is_some() {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.drag_hbar(ev.position.x);
                    } else {
                        this.hbar_drag = None;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.end_side_drag(cx);
                    if this.hbar_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    // 部屋の列は、画面の上端から（軽減表の名前や道具は、部屋の中のもの）
                    .when(sidebar, |d| d.child(self.render_sidebar(window, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(self.render_toolbar(cx))
                            .when(self.disk_changed, |d| d.child(self.render_disk_changed(cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .min_h_0()
                                    .child(match self.mode {
                                        Mode::Plan => self.table().render(window, cx),
                                        Mode::Schedule => self.render_schedule(cx).into_any_element(),
                                        Mode::Members => self.render_members(cx).into_any_element(),
                                        Mode::Review | Mode::Log => self.render_live(window, cx),
                                        Mode::Start => self.render_start(cx).into_any_element(),
                                    })
                                    .when(self.side_visible(), |d| d.child(self.render_side(cx))),
                            ),
                    )
                    .when(sidebar, |d| d.children(self.width_handle(window, cx))),
            )
            .when(!self.status.is_empty(), |d| {
                d.child(
                    div()
                        // 知らせが何行かあれば、その分だけ高くする
                        .min_h(px(26.0))
                        .py_1()
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .bg(warn().opacity(0.12))
                        .text_xs()
                        .text_color(text_main())
                        .child(Icon::new(Ic::CircleAlert).size(px(13.0)).flex_none().text_color(warn()))
                        .child(div().min_w_0().child(self.status.clone())),
                )
            })
    }
}
