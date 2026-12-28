//! レイドルーム（raid-room）: FINAL FANTASY XIV の高難度レイドの軽減表を、みんなで作って共有するアプリ。

// Windows のリリース版では、黒いコンソール窓を出さない（開発版はエラーを見るために出す）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod platform;
mod theme;
mod view;

use gpui_kit::component::theme::{Theme, ThemeMode};
use std::borrow::Cow;

use gpui_kit::assets::icon_assets;
use gpui_kit::*;

// 画面で使う追加アイコン（Lucide）。部品が使う標準アイコンと合わせて登録する。
icon_assets!(
    ExtraIcons,
    [
        Sword,
        WandSparkles,
        Sparkle,
        Shield,
        ShieldPlus,
        ShieldCheck,
        MessageCircle,
        CircleQuestionMark,
        SlidersHorizontal,
        Sheet,
        CloudDownload,
        CloudUpload,
        Swords,
        Clock,
        User,
        Users,
        UserPlus,
        Target,
        Skull,
        Timer,
        Hourglass,
        ChevronsLeft,
        ChevronsRight,
        Trash,
        Link,
        CornerDownLeft,
        ZoomIn,
        ZoomOut,
        Columns3,
        Layers,
        RotateCcw,
        CircleDot,
        MousePointerClick,
        GripVertical,
        Keyboard,
        MoveHorizontal,
        KeyRound,
        Mail,
        Info,
        FileText,
        Circle,
        Heart,
        LogIn,
        LogOut,
        FolderOpen,
        Zap,
        ShieldAlert,
        Pencil,
        FilePlus,
        CircleX,
        ListChecks,
        Reply,
        StickyNote,
        CloudOff,
        CloudAlert,
        CloudCheck,
        CircleArrowUp,
        RefreshCw,
        Tag,
        ArrowRightLeft,
        Lock,
        Table2,
        CalendarDays,
        CalendarPlus,
        Repeat,
        UserX,
        ChevronDown,
        ChevronRight,
        X
    ]
);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ExtraIcons.load(path) {
            Ok(Some(data)) => Ok(Some(data)),
            _ => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut v = gpui_kit::assets::Assets.list(path)?;
        v.extend(ExtraIcons.list(path).unwrap_or_default());
        Ok(v)
    }
}

fn main() {
    gpui_kit::application().with_assets(AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        let storage = platform::storage();
        let ui = storage.load_ui_settings();
        theme::set_dark(ui.dark);
        Theme::change(if ui.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        theme::apply_component_colors(cx);
        let bounds = Bounds::centered(None, size(px(1600.0), px(1000.0)), cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("レイドルーム".into()), ..Default::default() }),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| view::PlannerView::new(storage, window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
