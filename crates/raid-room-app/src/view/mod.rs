//! タイムライン画面（縦=時間、横=メンバー）。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName as Ic;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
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
use raid_room_store::{Storage, UiSettings};

mod body;
mod bound;
mod edit;
mod fflogs_login;
mod header;
mod import;
mod live;
mod mine;
mod patch;
mod plans;
mod review;
mod schedule;
mod sheets;
mod side;
mod side_comments;
mod side_event;
mod side_member;
mod timeline;
mod toolbar;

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
    /// メンバーの編集（名前・ジョブ・並び順）
    Member(String),
    /// FF Logs から取り込み
    Import,
    /// Google スプレッドシートとの同期
    Sheets,
    /// スキル定義のパッチを変える
    Patch,
    /// 日程の練習日（ID）
    Session(String),
    /// 自分の担当（選んでいなければ、だれが自分かを選ぶ）
    Mine,
}

/// 左端の列で選ぶ機能（docs/specs/schedule.md の 3）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// 軽減表（プラン）
    Plan,
    /// 部屋の日程と出欠
    Schedule,
    /// ライブログの直前の回（docs/specs/live-review.md）
    Live,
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

/// 1つのプランの、元に戻す / やり直しの履歴
struct History {
    undo: Vec<Plan>,
    redo: Vec<Plan>,
    /// 離れたときのプラン（保存した形）。開き直したときに同じでなければ（ほかのウィンドウで直されたなど）履歴は使わない
    left: String,
}

/// コメント欄の入力の使い道
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum CommentMode {
    New,
    /// このコメントに返信する
    Reply(String),
    /// このコメントを書き直す
    Edit(String),
}

impl CommentMode {
    /// 空の入力欄に出す文字
    fn placeholder(&self) -> &'static str {
        match self {
            CommentMode::New => "コメント",
            CommentMode::Reply(_) => "返信",
            CommentMode::Edit(_) => "コメントを書き直す",
        }
    }
}

/// スプレッドシートの処理中の操作
#[derive(Clone, Copy, PartialEq)]
enum SheetBusy {
    /// ブラウザでのログイン待ち
    Login,
    Sync,
    /// 新しいスプレッドシートを作っている
    Create,
}

/// 書き出し・読み込みで確認が必要な状態
#[derive(Clone)]
enum SheetConfirm {
    /// アプリとシートで同じところを違う内容に直している。1つずつ選んでもらう
    Conflicts(Vec<raid_room_sheets::Conflict>),
    /// シートにプランがあり、どれと同期するか選んでもらう
    ChoosePlan(Vec<raid_room_sheets::PlanSummary>),
}

struct Drag {
    id: String,
    start_y: f32,
    start_time: f32,
    moved: bool,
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
    /// ほかのウィンドウ（もう1つ起動したアプリ）が同じプランを保存した。読み直すまで保存しない
    disk_changed: bool,
    conflicts: HashMap<String, f32>,
    /// 軽減が足りない攻撃（時刻順の ID。死ぬ見込みの攻撃は除く）
    shortfalls: Vec<String>,
    /// 死ぬ見込みの攻撃（時刻順の ID）
    lethal: Vec<String>,
    /// 攻撃ごとの HP の判定（判定に使う1人。docs/specs/hp-check.md）
    hp: HashMap<String, raid_room_core::Survival>,
    /// メンバーID → レーン（スキルID）の並び
    lanes: HashMap<String, Vec<String>>,
    /// 圧縮表示でのレーン割り当て（配置ID → レーン番号）とメンバーごとのレーン数
    packed: HashMap<String, usize>,
    packed_lanes: HashMap<String, usize>,
    /// 元に戻す / やり直し（変更前のプランを積む）
    undo_stack: Vec<Plan>,
    redo_stack: Vec<Plan>,
    /// 開いていないプランの履歴（アプリを閉じるまで）。戻ってきたときに、続きから元に戻せる
    histories: HashMap<String, History>,
    /// 最後に確定した状態（次の変更で undo_stack に積む）
    committed: Plan,
    pps: f32,
    t0: f32,
    selection: Selection,
    drag: Option<Drag>,
    body_bounds: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    /// メンバー領域の横スクロール量
    h_off: f32,
    /// マウス位置の時刻
    hover_t: Option<f32>,
    /// テーマ・表示モード（保存される）
    ui: UiSettings,
    /// 横スクロールバーをドラッグ中なら、つまみの左端からつかんだ位置までの幅
    hbar_drag: Option<f32>,
    /// キャッシュ済みのアイコンファイル名
    icons_ready: HashSet<String>,
    /// 新しい版（あればツールバーで知らせる）
    update_available: Option<platform::update::Release>,
    comment_input: Entity<InputState>,
    /// コメント欄の入力が、新しいコメント・返信・編集のどれか
    comment_mode: CommentMode,
    /// コメント欄の入力がどれのものか（プランの ID と対象）。選び直したら入れ替える
    comment_for: (String, CommentTarget),
    /// ほかの対象に書きかけたコメント
    comment_drafts: Vec<((String, CommentTarget), CommentMode, String)>,
    /// 選んでいる攻撃の名前
    event_name: bound::BoundInput,
    /// 選んでいる練習日の日付・開始・終了・メモ
    session_inputs: [bound::BoundInput; 4],
    /// 左端の列で選んでいる機能
    mode: Mode,
    /// 開いているプランの部屋（スプレッドシートの ID。つないでいなければ `raid_room_store::LOCAL_ROOM`）と、その控え
    room_id: String,
    room: raid_room_store::Room,
    /// 最後に消した練習日（部屋の ID と中身）。戻せるように覚えておく
    deleted_session: Option<(String, raid_room_core::Session)>,
    /// 「自分」を選び直しているところ
    picking_me: bool,
    /// 日程で、過ぎた練習日をすべて出すか
    show_past: bool,
    /// ウィンドウのタイトルに出している文字（変わったときだけ入れ直す）
    window_title: String,
    /// 攻撃を動かすときに一緒に動かすスキル（最初に動かしたときに決めて、選び直すまで変えない）
    event_move_group: Option<(String, Vec<String>)>,
    /// 選んでいるメンバーの名前
    member_name: bound::BoundInput,
    /// プランの名前（プランのメニューの中）
    plan_title: bound::BoundInput,
    /// プランのメニューに出す一覧（開いたときに読み直す）
    plan_list: Vec<raid_room_store::PlanEntry>,
    /// 削除の確認を出しているプランの ID
    confirm_delete: Option<String>,
    url_input: Entity<InputState>,
    sheet_input: Entity<InputState>,
    google: Option<Result<platform::google::GoogleAuth, String>>,
    sheet_busy: Option<SheetBusy>,
    sheet_msg: Option<String>,
    sheet_warnings: Vec<String>,
    sheet_confirm: Option<SheetConfirm>,
    /// ぶつかりの選んだ結果（次の同期に渡す）
    sheet_choices: HashMap<String, raid_room_sheets::Choice>,
    /// ID の末尾に付ける、この起動だけの文字列（ほかの PC とぶつからないように。テストでは空）
    id_salt: String,
    /// 開いているプランの ID と、その付属情報（スプレッドシートの URL・同期の記録）
    plan_id: String,
    meta: raid_room_store::PlanMeta,
    import_mode: ImportMode,
    /// URL だけではどの戦闘か決まらず、選んでもらっているところ
    fight_pick: Option<import::FightPick>,
    /// 今のプランを照合したログ（別のプランを開くと消す）
    review_log: Option<ReviewLog>,
    /// 前の練習日から直った軽減の一覧を開いている
    show_fixed: bool,
    /// ライブログの直前の回（保存しない）
    live: live::LiveLog,
    importing: bool,
    import_msg: Option<String>,
    /// FF Logs の接続設定（Client ID / Secret の入力）
    ff_id_input: Entity<InputState>,
    ff_secret_input: Entity<InputState>,
    /// 接続設定を開いている（認証情報があっても、変えるために開いたとき）
    ff_setup_open: bool,
    /// 入力した ID / Secret で FF Logs につながるか確かめている
    ff_checking: bool,
    ff_msg: Option<String>,
    /// FF Logs へのログインを待っている
    ff_login_busy: bool,
    /// ログインできる版でも、自分のクライアント（ID と Secret）の設定を開いている
    ff_custom: bool,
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
    /// 開いているプランの ID（保存先のファイル名）
    pub plan_id: String,
    /// プランごとの付属情報（スプレッドシートの URL と同期の記録）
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
        // 前回開いていたプラン → いちばん最近のプラン → なければサンプルから作る
        let id =
            Some(ui.current_plan.clone()).filter(|id| plans.iter().any(|p| &p.id == id)).or_else(|| plans.first().map(|p| p.id.clone()));
        let (plan_id, plan) = match id.and_then(|id| storage.load_plan_file(&id).map(|p| (id, p))) {
            Some(x) => x,
            None => {
                let id = storage.new_plan_id(platform::now_secs());
                let plan = raid_room_store::sample_plan();
                let _ = storage.save_plan_file(&id, &plan);
                (id, plan)
            }
        };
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
        let comment_input = cx.new(|cx| InputState::new(window, cx).placeholder("コメント"));
        let sub = cx.subscribe_in(&comment_input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_comment(window, cx);
            }
        });
        // 練習日の日付・開始・終了・メモの入力欄（Enter か、ほかを押したら確定）
        let session_inputs = ["2027/1/8", "21:00", "24:00", "メモ"].map(|ph| cx.new(|cx| InputState::new(window, cx).placeholder(ph)));
        let session_subs: Vec<Subscription> = session_inputs
            .iter()
            .map(|i| {
                cx.subscribe_in(i, window, |this, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_session_inputs(cx);
                    }
                })
            })
            .collect();
        let room_id = meta.synced.as_ref().map(|s| s.spreadsheet_id.clone()).unwrap_or_else(|| raid_room_store::LOCAL_ROOM.to_string());
        let event_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("攻撃の名前"));
        let sub_ev = cx.subscribe_in(&event_name_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_event_name(cx);
            }
        });
        let member_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("名前"));
        let sub_m = cx.subscribe_in(&member_name_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_member_name(cx);
            }
        });
        let plan_title_input = cx.new(|cx| InputState::new(window, cx).placeholder("プランの名前"));
        let sub_t = cx.subscribe_in(&plan_title_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_plan_title(cx);
            }
        });
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder("https://ja.fflogs.com/reports/...?fight=6"));
        let ff_id_input = cx.new(|cx| InputState::new(window, cx).placeholder("Client ID"));
        let ff_secret_input = cx.new(|cx| InputState::new(window, cx).placeholder("Client Secret").masked(true));
        let saved_sheet = meta.sheet_url.clone();
        let sheet_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("https://docs.google.com/spreadsheets/d/...");
            s.set_value(saved_sheet, window, cx);
            s
        });
        let committed = plan.clone();
        let mut this = Self {
            plan,
            skills,
            book,
            patch_target: None,
            disk_text: storage.plan_file_text(&plan_id),
            disk_changed: false,
            conflicts: HashMap::new(),
            shortfalls: Vec::new(),
            lethal: Vec::new(),
            hp: HashMap::new(),
            lanes: HashMap::new(),
            packed: HashMap::new(),
            packed_lanes: HashMap::new(),
            undo_stack: Vec::new(),
            histories: HashMap::new(),
            redo_stack: Vec::new(),
            committed,
            pps: 7.0,
            t0: -10.0,
            selection: Selection::None,
            drag: None,
            body_bounds: Rc::new(Cell::new(Bounds::default())),
            scroll: ScrollHandle::new(),
            h_off: 0.0,
            hover_t: None,
            ui,
            hbar_drag: None,
            icons_ready: HashSet::new(),
            update_available: None,
            comment_input,
            comment_mode: CommentMode::New,
            comment_for: (String::new(), CommentTarget::Plan),
            comment_drafts: Vec::new(),
            deleted_session: None,
            event_name: bound::BoundInput::new(event_name_input),
            session_inputs: session_inputs.map(bound::BoundInput::new),
            mode: Mode::Plan,
            room_id: room_id.clone(),
            room: storage.load_room(&room_id),
            picking_me: false,
            show_past: false,
            window_title: String::new(),
            event_move_group: None,
            member_name: bound::BoundInput::new(member_name_input),
            plan_title: bound::BoundInput::new(plan_title_input),
            plan_list: Vec::new(),
            confirm_delete: None,
            url_input,
            sheet_input,
            google: None,
            sheet_busy: None,
            sheet_msg: None,
            sheet_warnings: Vec::new(),
            sheet_confirm: None,
            sheet_choices: HashMap::new(),
            id_salt: if offline { String::new() } else { platform::random_token(3) },
            plan_id,
            meta,
            import_mode: ImportMode::NewPlan,
            fight_pick: None,
            review_log: None,
            show_fixed: false,
            live: live::LiveLog::new(window, cx),
            importing: false,
            import_msg: None,
            ff_id_input,
            ff_secret_input,
            ff_setup_open: false,
            ff_checking: false,
            ff_msg: None,
            ff_login_busy: false,
            ff_custom: false,
            author: platform::author(),
            // ステータスバーは知らせる必要があるときだけ出す（普段の読み込み・保存は出さない）
            status: status.into(),
            offline,
            storage,
            focus: cx.focus_handle(),
            _subs: {
                let mut v = vec![sub, sub_ev, sub_m, sub_t];
                v.extend(session_subs);
                v
            },
        };
        this.refresh();
        if !this.offline {
            this.load_icons(cx);
            this.check_update(cx);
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
        for f in self.book.all().iter().filter_map(|s| s.icon_file()) {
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
        self.sync_name_inputs(window, cx);
        // 入力欄で文字を打っているときは、矢印キーや Delete を時間軸の操作に使わない
        let input_focused =
            [&self.comment_input, &self.url_input, &self.sheet_input, &self.live.url].iter().any(|i| i.focus_handle(cx).is_focused(window))
                || [&self.event_name, &self.member_name, &self.plan_title]
                    .into_iter()
                    .chain(self.session_inputs.iter())
                    .any(|b| b.is_focused(window, cx));
        // ウィンドウのタイトルに部屋の名前
        let title = format!("{} — レイドルーム", self.room_title());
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
                        "z" if m.shift => this.redo(cx),
                        "z" => this.undo(cx),
                        "y" => this.redo(cx),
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
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            // 横スクロールバーのドラッグは、ポインタがバーから外れてもボタンを離すまで追う
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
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
                    if this.hbar_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    .child(self.render_rail(cx))
                    .child(match self.mode {
                        Mode::Plan => div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(self.render_header(cx))
                            .child(self.render_body(window, cx))
                            .children(self.render_hbar(cx))
                            .into_any_element(),
                        Mode::Schedule => self.render_schedule(cx).into_any_element(),
                        Mode::Live => self.render_live(cx).into_any_element(),
                    })
                    .when(self.side_visible(), |d| d.child(self.render_side(cx))),
            )
            .when(!self.status.is_empty(), |d| {
                d.child(
                    div()
                        .h(px(26.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .bg(warn().opacity(0.12))
                        .text_xs()
                        .text_color(text_main())
                        .child(Icon::new(Ic::CircleAlert).size(px(13.0)).text_color(warn()))
                        .child(self.status.clone()),
                )
            })
    }
}
