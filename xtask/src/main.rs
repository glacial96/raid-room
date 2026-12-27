//! 開発用のコマンド。`cargo xtask <コマンド>`。
//!
//! - `lint`: 構成の決まり（クレートの依存の向き、書いてはいけない場所の処理、ファイルの大きさ、文書のリンク）を確かめる。1秒ほど
//! - `check --fast`: `lint` と、画面以外のクレートのテスト。直しながら何度も回す用
//! - `check`: 書式・clippy・すべてのテスト・Web 向けのコンパイル。PR の前に1回。CI も同じものを回す
//! - `licenses`: exe に入れる「使っている部品のライセンス」を作り直す（部品を足した・版を上げたとき。cargo-about が要る）

mod licenses;
mod lint;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// 画面に依存しないクレート（GPUI をコンパイルしないので、速く確かめられる）
const LOGIC: [&str; 5] = ["raid-room-core", "raid-room-net", "raid-room-store", "raid-room-fflogs", "raid-room-sheets"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let root = root();
    let ok = match args.as_slice() {
        ["lint"] => run_lint(&root),
        ["check", "--fast"] => run_lint(&root) && cargo(&root, &with_packages(&["test", "-q"])),
        ["check"] => {
            run_lint(&root)
                && cargo(&root, &["fmt", "--all", "--check"])
                && cargo(&root, &["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"])
                && cargo(&root, &["test", "-q", "--workspace"])
                && cargo(&root, &with_packages(&["check", "--lib", "--target", "wasm32-unknown-unknown"]))
        }
        ["licenses"] => licenses::write(&root).inspect_err(|e| eprintln!("✗ {e}")).is_ok(),
        _ => {
            eprintln!("使い方: cargo xtask lint | check [--fast] | licenses");
            false
        }
    };
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask はリポジトリ直下にある").to_path_buf()
}

fn with_packages<'a>(args: &[&'a str]) -> Vec<&'a str> {
    args.iter().copied().chain(LOGIC.iter().flat_map(|p| ["-p", p])).collect()
}

/// 出力は失敗したものだけにする（テストは `-q`。通ったテストの一覧は読まないので出さない）
fn cargo(root: &Path, args: &[&str]) -> bool {
    println!("\n▶ cargo {}", args.join(" "));
    let ok = Command::new("cargo").args(args).current_dir(root).status().is_ok_and(|s| s.success());
    if !ok {
        eprintln!("✗ 失敗: cargo {}", args.join(" "));
    }
    ok
}

fn run_lint(root: &Path) -> bool {
    let problems = lint::run(root);
    for p in &problems {
        eprintln!("✗ {p}");
    }
    if problems.is_empty() {
        println!("✓ 構成の決まり");
    }
    problems.is_empty()
}
