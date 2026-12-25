//! 画面の配色。ライト/ダークを切り替えられるよう、色はすべてここから取る。

use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::theme::Theme;
use gpui_kit::*;
use raid_room_core::DamageType;
use raid_room_core::job::Role;

static DARK: AtomicBool = AtomicBool::new(true);

pub fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

fn pick(dark: u32, light: u32) -> Hsla {
    rgb(if is_dark() { dark } else { light }).into()
}

/// 画面全体の背景
pub fn bg() -> Hsla {
    pick(0x0e1014, 0xd5d9df)
}
/// ツールバー・サイドパネル
pub fn panel() -> Hsla {
    pick(0x15181e, 0xe1e4e9)
}
/// メンバー列の地
pub fn column() -> Hsla {
    // 半透明にして、下の目盛り線が透けるようにする
    if is_dark() { hsla(0.0, 0.0, 1.0, 0.03) } else { hsla(0.0, 0.0, 1.0, 0.28) }
}
/// 自分の列の地。ロールの色を薄く（目盛り線が透ける）
pub fn my_column(role: Hsla) -> Hsla {
    role.opacity(if is_dark() { 0.09 } else { 0.12 })
}
/// カード・リスト行
pub fn surface() -> Hsla {
    pick(0x1c2028, 0xd6dae0)
}
pub fn surface_hover() -> Hsla {
    pick(0x262b35, 0xcbd0d8)
}
/// 倒れていた間の帯（ログを映した表）
pub fn down_band() -> Hsla {
    text_faint().opacity(0.22)
}
/// 部屋の枠・カードの地。まわりの `bg` から浮いて見えるように
pub fn frame() -> Hsla {
    pick(0x1c2028, 0xeceef1)
}
/// 区切り線（最小限にしか使わない）
pub fn line() -> Hsla {
    pick(0x22262e, 0xc5cad2)
}
/// 時間の目盛り線
pub fn grid() -> Hsla {
    pick(0x1b1e25, 0xcdd1d8)
}
pub fn grid_major() -> Hsla {
    pick(0x262a33, 0xbec3cc)
}
pub fn text_main() -> Hsla {
    pick(0xe9ebf0, 0x1e2431)
}
pub fn text_dim() -> Hsla {
    pick(0x8b93a3, 0x535b6b)
}
pub fn text_faint() -> Hsla {
    pick(0x545b69, 0x737b8b)
}
pub fn accent() -> Hsla {
    pick(0x7c9cff, 0x3b63e0)
}
pub fn danger() -> Hsla {
    pick(0xff6b6b, 0xd83a3a)
}
pub fn good() -> Hsla {
    pick(0x4cc38a, 0x127a4a)
}
pub fn warn() -> Hsla {
    pick(0xe3b341, 0x8f6100)
}
/// 部品（ボタン・入力欄・メニュー）の色を、画面の配色に合わせる。
/// ライトの既定は真っ白で眩しいので、少し落とした灰色にする。テーマを切り替えたあとに呼ぶ。
pub fn apply_component_colors(cx: &mut App) {
    if is_dark() {
        return;
    }
    let t = Theme::global_mut(cx);
    let c = |v: u32| -> Hsla { rgb(v).into() };
    t.background = c(0xe1e4e9);
    t.popover = c(0xe6e8ec);
    t.sidebar = c(0xe1e4e9);
    t.title_bar = c(0xe1e4e9);
    t.tab_bar = c(0xd9dde3);
    t.colors.list = c(0xe1e4e9);
    t.list_even = c(0xdcdfe5);
    t.list_head = c(0xd9dde3);
    t.list_hover = c(0xd2d6dd);
    t.list_active = c(0xccd6ef);
    t.secondary = c(0xd6dae0);
    t.secondary_hover = c(0xcbd0d8);
    t.secondary_active = c(0xc2c7d0);
    t.button_secondary = c(0xd6dae0);
    t.button_secondary_hover = c(0xcbd0d8);
    t.button_secondary_active = c(0xc2c7d0);
    t.muted = c(0xd3d7dd);
    t.accent = c(0xcbd0d8);
    t.border = c(0xbfc4cd);
    t.input = c(0xb9bec8);
    t.foreground = c(0x1e2431);
    t.muted_foreground = c(0x5d6575);
}

/// 吹き出し（ガイド表示）
pub fn bubble() -> Hsla {
    pick(0x2d3340, 0x2a3142)
}
pub fn on_bubble() -> Hsla {
    rgb(0xffffff).into()
}

/// `warn` の地に載せる字の色（ダークの地は明るいので、暗い字にする）
pub fn on_warn() -> Hsla {
    pick(0x1a1400, 0xffffff)
}

/// 枠の色。ジョブ・ロールの色で、「DPS（どれでも）」の枠は DPS の色、空き枠は灰色
pub fn member_color(m: &raid_room_core::Member) -> Hsla {
    match (m.role(), m.slot_role) {
        (Some(r), _) => role_color(Some(r)),
        (None, Some(raid_room_core::SlotRole::Dps)) => role_color(Some(Role::Melee)),
        _ => role_color(None),
    }
}

pub fn role_color(role: Option<Role>) -> Hsla {
    match role {
        Some(Role::Tank) => pick(0x5b8def, 0x3a6fd8),
        Some(Role::Healer) => pick(0x4cc38a, 0x23995a),
        Some(_) => pick(0xe06767, 0xcf4848),
        None => pick(0x777777, 0x888888),
    }
}

pub fn type_color(t: DamageType) -> Hsla {
    match t {
        DamageType::Physical => pick(0xf0a14a, 0xb45f06),
        DamageType::Magic => pick(0xab8dff, 0x6340c9),
        DamageType::Unique => pick(0xc8ccd4, 0x667085),
        DamageType::Unknown => text_faint(),
    }
}

/// 軽減率の評価色
pub fn coverage_color(v: f32) -> Hsla {
    if v >= 0.3 {
        good()
    } else if !raid_room_core::is_low(v) {
        warn()
    } else {
        danger()
    }
}
