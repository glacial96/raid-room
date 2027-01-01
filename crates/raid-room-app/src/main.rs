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
        Ellipsis,
        Link,
        CornerDownLeft,
        ZoomIn,
        ZoomOut,
        Columns3,
        Layers,
        RotateCcw,
        CircleCheck,
        CircleDot,
        CircleDashed,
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

#[cfg(test)]
mod tests {
    use gpui_kit::AssetSource;

    use super::AppAssets;

    fn sources(dir: &std::path::Path, out: &mut String) {
        for f in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()) {
            if f.is_dir() {
                sources(&f, out);
            } else if f.extension().is_some_and(|e| e == "rs") {
                out.push_str(&std::fs::read_to_string(&f).unwrap());
            }
        }
    }

    /// `CircleDashed` → `icons/circle-dashed.svg`、`Undo2` → `icons/undo-2.svg`
    fn icon_file(name: &str) -> String {
        let mut out = String::from("icons/");
        for (i, c) in name.char_indices() {
            if i > 0 && (c.is_ascii_uppercase() || c.is_ascii_digit()) {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        }
        out + ".svg"
    }

    /// 画面で使うアイコンは、すべて素材に入っている（登録を忘れると、何も描かれない）
    #[test]
    fn every_icon_used_has_a_picture() {
        let mut code = String::new();
        sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/view"), &mut code);
        let word = |s: &str| s.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default().to_string();
        let used: std::collections::BTreeSet<String> = code.split("Ic::").skip(1).map(word).filter(|w| !w.is_empty()).collect();
        assert!(used.len() > 30, "{used:?}");
        let missing: Vec<&String> = used.iter().filter(|n| !matches!(AppAssets.load(&icon_file(n)), Ok(Some(_)))).collect();
        assert!(missing.is_empty(), "main.rs の icon_assets! に足してください: {missing:?}");
    }
}
