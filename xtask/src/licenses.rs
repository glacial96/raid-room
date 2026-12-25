//! exe に入れる「使っている部品のライセンス」（`FILE`）を作り、古くなっていないかを確かめる。
//!
//! 集めるのは cargo-about（設定は `about.toml`）。1〜2分かかり通信も要るので、作ったものをコミットしておき、
//! ふだんは部品の一覧（`Cargo.lock`）の印が合うかだけを見る。

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const FILE: &str = "crates/raid-room-app/assets/third-party-licenses.txt";
/// どの `Cargo.lock` から作ったかの印の行
const MARK: &str = "部品の一覧の印: ";
/// 一覧の作り方の版。集め方・書き方を直したら上げる（作り直し忘れを `stale` で見つけるため）
const FORMAT: &str = "2";
const RULE: &str = "────────────────────────────────────────";

/// 今の部品の一覧と合っていなければ、直し方を返す
pub fn stale(root: &Path) -> Option<String> {
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap_or_default();
    let text = fs::read_to_string(root.join(FILE)).unwrap_or_default();
    let mark = text.lines().find_map(|l| l.strip_prefix(MARK));
    (mark.map(str::trim) != Some(fingerprint(&lock).as_str())).then(|| {
        format!("{FILE}: 部品（Cargo.lock）が変わったのに、ライセンスの一覧が古いままです。`cargo xtask licenses` で作り直してください")
    })
}

/// 一覧を作り直す
pub fn write(root: &Path) -> Result<(), String> {
    let out = Command::new("cargo")
        .args(["about", "generate", "--fail", "--locked", "--format", "json", "-m", "crates/raid-room-app/Cargo.toml", "-c", "about.toml"])
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "cargo about が失敗しました（入っていなければ `cargo install cargo-about --locked --features cli`）\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let about: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let lock = fs::read_to_string(root.join("Cargo.lock")).map_err(|e| e.to_string())?;
    fs::write(root.join(FILE), render(&about, &fingerprint(&lock))).map_err(|e| e.to_string())
}

fn render(about: &Value, mark: &str) -> String {
    let mut out = format!(
        "レイドルームが使っている部品のライセンス\n\n\
         レイドルーム自体は MIT ライセンスです。下の部品を使っています。部品の元のコードは https://crates.io/crates/<名前> にあります。\n\
         Rust の標準ライブラリ（The Rust Project Contributors）は Apache License 2.0 で使っています（全文は下にあります）。\n\n\
         {MARK}{mark}\n"
    );
    for license in list(&about["licenses"]) {
        let used: Vec<&Value> = list(&license["used_by"]).iter().map(|u| &u["crate"]).filter(|c| !c["source"].is_null()).collect();
        if used.is_empty() {
            continue;
        }
        let _ = write!(out, "\n{RULE}\n{}\n", str(&license["name"]));
        for c in used {
            // 部品にライセンスの文がなく、ひな形で補ったものは、だれの著作物かが文に出ないので作者を書く
            let authors: Vec<&str> = list(&c["authors"]).iter().map(|a| str(a).split(" <").next().unwrap_or_default()).collect();
            let by = if license["source_path"].is_null() && !authors.is_empty() {
                format!("（{}）", authors.join(", "))
            } else {
                String::new()
            };
            let _ = writeln!(out, "- {} {}{by}", str(&c["name"]), str(&c["version"]));
        }
        let _ = write!(out, "\n{}\n", tidy(str(&license["text"])));
    }
    for (title, text) in extra_notices(about) {
        let _ = write!(out, "\n{RULE}\n{title}\n\n{}\n", tidy(&text));
    }
    out
}

/// cargo-about が集めない、部品の中のほかの著作権表示（画面のアイコンの Lucide、部品がさらに取り込んでいるコードなど）
fn extra_notices(about: &Value) -> Vec<(String, String)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for c in list(&about["crates"]).iter().map(|c| &c["package"]).filter(|c| !c["source"].is_null()) {
        let Some(dir) = Path::new(str(&c["manifest_path"])).parent() else { continue };
        for path in notice_files(dir) {
            let name = path.strip_prefix(dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if let Ok(text) = fs::read_to_string(&path)
                && seen.insert(text.clone())
            {
                out.push((format!("{} {} の {name}", str(&c["name"]), str(&c["version"])), text));
            }
        }
    }
    out
}

/// 部品の直下の著作権表示と、`src/` の下に置かれたライセンス（取り込んだ表やコードに付くもの）
fn notice_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = entries(dir).into_iter().filter(|p| p.is_file() && is_extra_notice(&file_name(p))).collect();
    let mut dirs = vec![dir.join("src")];
    while let Some(d) = dirs.pop() {
        for p in entries(&d) {
            let name = file_name(&p);
            if p.is_dir() {
                dirs.extend((!["tests", "examples"].contains(&name.as_str())).then_some(p));
            } else if !name.ends_with(".rs") && (is_extra_notice(&name) || name.to_uppercase().starts_with("LICEN")) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn is_extra_notice(file: &str) -> bool {
    let upper = file.to_uppercase();
    if upper.ends_with(".JSON") {
        return false;
    }
    ["NOTICE", "COPYRIGHT", "LUCIDE", "THIRD-PARTY", "THIRD_PARTY", "THIRDPARTY"].iter().any(|k| upper.contains(k))
}

/// 行末の空白と改行の違いをならす
fn tidy(text: &str) -> String {
    text.trim_matches(['\n', '\r']).lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
}

/// 外から取ってくる部品の、名前と版の一覧の印（FNV-1a）。アプリ自身の版を上げても変わらない
fn fingerprint(lock: &str) -> String {
    let table = lock.parse::<toml::Table>().unwrap_or_default();
    let get = |p: &toml::Value, k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let mut packages: Vec<String> = table
        .get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
        .filter(|p| p.get("source").is_some())
        .map(|p| format!("{} {}\n", get(p, "name"), get(p, "version")))
        .collect();
    packages.sort();
    packages.push(FORMAT.into());
    let hash = packages.concat().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn str(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fingerprint_follows_external_packages_only() {
        let lock = |app: &str, serde: &str| {
            format!(
                "[[package]]\nname = \"raid-room-app\"\nversion = \"{app}\"\n\n[[package]]\nname = \"serde\"\nversion = \"{serde}\"\nsource = \"registry\"\n"
            )
        };
        assert_eq!(fingerprint(&lock("0.1.0", "1.0.0")), fingerprint(&lock("0.2.0", "1.0.0")));
        assert_ne!(fingerprint(&lock("0.1.0", "1.0.0")), fingerprint(&lock("0.1.0", "1.0.1")));
    }

    #[test]
    fn render_lists_external_crates_and_names_authors_when_the_text_is_a_template() {
        let krate = |name: &str, source: Value| json!({ "crate": { "name": name, "version": "1.0.0", "source": source, "authors": ["A <a@example.com>"] } });
        let about = json!({ "crates": [], "licenses": [
            { "name": "MIT License", "source_path": null, "text": "本文\r\n", "used_by": [krate("ours", Value::Null), krate("theirs", json!("registry"))] },
            { "name": "Zlib", "source_path": "/x", "text": "zlib", "used_by": [krate("found", json!("registry"))] },
        ] });
        let text = render(&about, "m");
        assert!(text.contains("- theirs 1.0.0（A）\n\n本文\n"));
        assert!(text.contains("- found 1.0.0\n"));
        assert!(!text.contains("ours"));
    }

    #[test]
    fn extra_notice_files_are_told_from_plain_licenses() {
        assert!(["LICENSE-LUCIDE", "NOTICE.txt", "COPYRIGHT", "LICENSE-THIRD-PARTY"].iter().all(|f| is_extra_notice(f)));
        assert!(!["LICENSE", "LICENSE-MIT", "README.md", "lucide.json"].iter().any(|f| is_extra_notice(f)));
    }
}
