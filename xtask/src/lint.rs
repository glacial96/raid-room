//! 構成の決まりを確かめる。メッセージには、どう直すかまで書く（読んだ人・AI がそのまま直せるように）。

use std::fs;
use std::path::{Path, PathBuf};

/// クレートと、依存してよいこのリポジトリのクレート（docs/architecture.md の「層」）
const LAYERS: [(&str, &[&str]); 6] = [
    ("raid-room-core", &[]),
    ("raid-room-net", &[]),
    ("raid-room-store", &["raid-room-core"]),
    ("raid-room-fflogs", &["raid-room-core", "raid-room-net"]),
    ("raid-room-sheets", &["raid-room-core", "raid-room-net"]),
    ("raid-room-app", &["raid-room-core", "raid-room-net", "raid-room-store", "raid-room-fflogs", "raid-room-sheets"]),
];

/// OS に触れる処理
const OS_CALLS: [&str; 10] =
    ["std::fs", "std::env", "std::process", "std::thread", "SystemTime::now", "Instant::now", "ureq::", "jiff::", "dirs::", "getrandom::"];

/// OS に触れてよいファイル（デスクトップだけのもの）。足すときは、本当に画面・計算から分けられないかを先に考える
const OS_ALLOWED: [&str; 8] = [
    "crates/raid-room-app/src/platform/",
    "crates/raid-room-net/src/lib.rs",
    "crates/raid-room-net/src/loopback.rs",
    "crates/raid-room-store/src/store.rs",
    "crates/raid-room-fflogs/src/login.rs",
    "crates/raid-room-fflogs/src/bin/",
    "crates/raid-room-sheets/src/desktop_login.rs",
    "crates/raid-room-sheets/src/bin/",
];

/// 1ファイルの行数の上限（末尾のテストは数えない）
const MAX_LINES: usize = 800;
/// いつも読み込まれる CLAUDE.md の行数の上限
const MAX_CLAUDE_LINES: usize = 80;

pub fn run(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    layers(root, &mut out);
    for path in files(&root.join("crates"), "rs") {
        let rel = relative(root, &path);
        if rel.contains("/src/") {
            source(&rel, &fs::read_to_string(&path).unwrap_or_default(), &mut out);
        }
    }
    docs(root, &mut out);
    out.extend(crate::licenses::stale(root));
    out
}

fn layers(root: &Path, out: &mut Vec<String>) {
    let mut names: Vec<String> =
        fs::read_dir(root.join("crates")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        let Some((_, allowed)) = LAYERS.iter().find(|(n, _)| *n == name) else {
            out.push(format!(
                "crates/{name}: 層が決まっていません。xtask/src/lint.rs の LAYERS と docs/architecture.md の「層」に足してください"
            ));
            continue;
        };
        let manifest = fs::read_to_string(root.join("crates").join(&name).join("Cargo.toml")).unwrap_or_default();
        for dep in internal_deps(&manifest) {
            if dep != name && !allowed.contains(&dep.as_str()) {
                out.push(format!(
                    "crates/{name}/Cargo.toml: {dep} に依存できません。共通で使うものは下の層（raid-room-core など）へ移すか、app でつないでください（docs/architecture.md の「層」）"
                ));
            }
        }
    }
}

fn internal_deps(manifest: &str) -> Vec<String> {
    let Ok(table) = manifest.parse::<toml::Table>() else { return Vec::new() };
    ["dependencies", "dev-dependencies", "build-dependencies"]
        .iter()
        .filter_map(|k| table.get(*k)?.as_table())
        .flat_map(|t| t.keys().filter(|k| k.starts_with("raid-room-")).cloned())
        .collect()
}

fn source(rel: &str, text: &str, out: &mut Vec<String>) {
    let is_test_file = rel.ends_with("/tests.rs");
    // 末尾のテストは対象にしない
    let body: Vec<&str> = text.lines().take_while(|l| *l != "#[cfg(test)]" || is_test_file).collect();
    // `#[cfg(test)] mod tests;` のように途中にあるときは、残りも見る
    let body = if text.contains("\n#[cfg(test)]\nmod tests;") { text.lines().collect() } else { body };
    if !is_test_file && body.len() > MAX_LINES {
        out.push(format!(
            "{rel}: {} 行あります（上限 {MAX_LINES} 行、末尾のテストは数えない）。役割ごとにファイルを分けてください（例: raid-room-sheets の sync/）",
            body.len()
        ));
    }
    if is_test_file || OS_ALLOWED.iter().any(|a| rel.starts_with(a)) {
        return;
    }
    for (i, line) in body.iter().enumerate() {
        let code = line.split("//").next().unwrap_or_default();
        if let Some(call) = OS_CALLS.iter().find(|c| code.contains(**c)) {
            let how = if rel.starts_with("crates/raid-room-app/") {
                "crates/raid-room-app/src/platform/ に関数を作って、それを呼んでください"
            } else {
                "必要な値（今の時刻など）は引数で受け取り、保存は raid-room-store、通信は raid_room_net::Http を通してください"
            };
            out.push(format!("{rel}:{}: ここでは {call} を使えません。{how}（docs/architecture.md の「OS に触れる場所」）", i + 1));
        }
        if rel.starts_with("crates/raid-room-app/src/view/") && ["rgb(0x", "rgba(0x", "hsla("].iter().any(|c| code.contains(c)) {
            out.push(format!("{rel}:{}: 色は theme.rs に関数を作って使ってください（ライト / ダークの両方の色を持つため）", i + 1));
        }
    }
}

fn docs(root: &Path, out: &mut Vec<String>) {
    let index = fs::read_to_string(root.join("docs/README.md")).unwrap_or_default();
    let mut md = files(&root.join("docs"), "md");
    md.extend(files(&root.join("crates"), "md"));
    md.extend(files(&root.join(".claude"), "md"));
    md.extend(["CLAUDE.md", "README.md", "CHANGELOG.md", "secrets/README.md"].map(|f| root.join(f)));
    for path in md {
        let rel = relative(root, &path);
        let Ok(text) = fs::read_to_string(&path) else {
            out.push(format!("{rel}: 読めません"));
            continue;
        };
        for link in links(&text) {
            if !path.parent().is_some_and(|d| d.join(&link).exists()) {
                out.push(format!("{rel}: リンク先 {link} がありません。移した先に直すか、リンクを消してください"));
            }
        }
        if let Some(name) = rel.strip_prefix("docs/")
            && name != "README.md"
            && !index.contains(&format!("({name})"))
        {
            out.push(format!("{rel}: docs/README.md の目次にありません。「いつ読むか」を1行で足してください"));
        }
        if rel.ends_with("CLAUDE.md") && text.lines().count() > MAX_CLAUDE_LINES {
            out.push(format!(
                "{rel}: {} 行あります（上限 {MAX_CLAUDE_LINES} 行）。コードを読めば分かることは消し、説明は docs/ へ移してください",
                text.lines().count()
            ));
        }
    }
    // コードのコメントから指している文書
    for path in files(&root.join("crates"), "rs") {
        let rel = relative(root, &path);
        for (i, line) in fs::read_to_string(&path).unwrap_or_default().lines().enumerate() {
            for doc in doc_paths(line) {
                if !root.join(&doc).exists() {
                    out.push(format!("{rel}:{}: {doc} がありません。文書の今の場所に直してください", i + 1));
                }
            }
        }
    }
}

/// Markdown の、リポジトリの中へのリンク（`#` より後ろは見ない）
fn links(text: &str) -> Vec<String> {
    text.split("](")
        .skip(1)
        .filter_map(|s| s.split(')').next())
        .map(|s| s.split('#').next().unwrap_or_default().to_string())
        .filter(|s| !s.is_empty() && !s.contains("://") && !s.starts_with("mailto:"))
        .collect()
}

/// 文の中の `docs/….md`
fn doc_paths(line: &str) -> Vec<String> {
    line.match_indices("docs/").filter_map(|(i, _)| line[i..].find(".md").map(|e| line[i..i + e + 3].to_string())).collect()
}

/// `dir` の下の、この拡張子のファイル（名前の順）
fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files(&p, ext));
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(rel: &str, text: &str) -> Vec<String> {
        let mut out = Vec::new();
        source(rel, text, &mut out);
        out
    }

    #[test]
    fn os_calls_are_only_allowed_at_the_edge() {
        let code = "fn a() {\n    let t = std::time::SystemTime::now();\n}\n";
        assert_eq!(check("crates/raid-room-core/src/plan.rs", code).len(), 1);
        assert_eq!(check("crates/raid-room-app/src/view/mod.rs", code).len(), 1);
        assert!(check("crates/raid-room-app/src/platform/mod.rs", code).is_empty());
        assert!(check("crates/raid-room-core/src/plan.rs", "// std::fs は使わない\n").is_empty(), "コメントは対象にしない");
        assert!(
            check("crates/raid-room-core/src/plan.rs", "#[cfg(test)]\nmod tests {\n    use std::fs;\n}\n").is_empty(),
            "テストは対象にしない"
        );
    }

    #[test]
    fn code_after_a_test_module_file_is_still_checked() {
        let code = "#[cfg(test)]\nmod x;\n\n#[cfg(test)]\nmod tests;\n\nfn a() { std::fs::read(\"\"); }\n";
        assert_eq!(check("crates/raid-room-app/src/view/mod.rs", code).len(), 1);
    }

    #[test]
    fn long_files_and_raw_colors_are_reported() {
        assert_eq!(check("crates/raid-room-core/src/a.rs", &"//\n".repeat(MAX_LINES + 1)).len(), 1);
        assert_eq!(check("crates/raid-room-app/src/view/a.rs", "let c = rgb(0xffffff);\n").len(), 1);
    }

    #[test]
    fn internal_dependencies_are_read_from_every_section() {
        let m = "[dependencies]\nraid-room-core.workspace = true\nserde = \"1\"\n[dev-dependencies]\nraid-room-net = { path = \"..\" }\n";
        assert_eq!(internal_deps(m), ["raid-room-core", "raid-room-net"]);
    }

    #[test]
    fn links_and_paths_are_found() {
        assert_eq!(links("[a](x.md#y) と [b](https://example.com) と [c](#z)"), ["x.md"]);
        assert_eq!(doc_paths("（docs/a.md の 3、docs/b/c.md）"), ["docs/a.md", "docs/b/c.md"]);
    }

    /// 今のリポジトリが決まりを守っているか（`cargo test` だけを回したときにも気づけるように）
    #[test]
    fn this_repository_follows_the_rules() {
        let problems = run(&crate::root());
        assert!(problems.is_empty(), "\n{}", problems.join("\n"));
    }
}
