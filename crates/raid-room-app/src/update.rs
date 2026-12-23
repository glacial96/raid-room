//! 新しい版の知らせ。起動時に GitHub Releases の最新版を確かめ、今の版より新しければツールバーで知らせる。
//! 自動で入れ替えはしない（ダウンロードのページを開くだけ）。
//!
//! 確かめる先のリポジトリはビルドのときに入れる（環境変数 RAID_ROOM_UPDATE_REPO = "持ち主/名前"）。
//! 入っていない版（開発中など）は確かめない。通信に失敗しても何も出さない。
//! 通信は `raid_room_net::Http` を通すので、判定の処理は Web 版でも使える。

use raid_room_net::{Http, Request};

/// 確かめる先（"持ち主/名前"）
pub fn repo() -> Option<&'static str> {
    option_env!("RAID_ROOM_UPDATE_REPO").map(str::trim).filter(|s| s.contains('/'))
}

/// 今の版
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// 新しい版
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// 版の名前（タグ。例: "v0.2.0"）
    pub version: String,
    /// ダウンロードのページ
    pub url: String,
}

/// 版の文字列を数の並びにする（"v1.2.3" → [1, 2, 3]。"-beta" などの後ろは無視）
fn parse_version(v: &str) -> Option<Vec<u64>> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let core = v.split(['-', '+']).next()?;
    let nums: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    nums.filter(|n| !n.is_empty())
}

/// `latest` が `current` より新しいか（読めない版は新しいとみなさない）
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_version(current), parse_version(latest)) {
        (Some(mut c), Some(mut l)) => {
            let n = c.len().max(l.len());
            c.resize(n, 0);
            l.resize(n, 0);
            l > c
        }
        _ => false,
    }
}

/// GitHub の「最新のリリース」を聞く要求
pub fn latest_request(repo: &str) -> Request {
    Request::get(format!("https://api.github.com/repos/{repo}/releases/latest"))
        // GitHub の API は User-Agent がないと断る
        .header("User-Agent", "raid-room-update-check")
        .header("Accept", "application/vnd.github+json")
}

/// 応答から、今の版より新しいリリースを取り出す（なければ None）
pub fn parse_latest(status: u16, body: &[u8], current: &str) -> Option<Release> {
    if status != 200 {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return None;
    }
    let version = v["tag_name"].as_str()?.to_string();
    let url = v["html_url"].as_str()?.to_string();
    is_newer(current, &version).then_some(Release { version, url })
}

/// 最新版を確かめる
pub async fn check(http: &dyn Http, repo: &str, current: &str) -> Option<Release> {
    let res = http.send(latest_request(repo)).await.ok()?;
    parse_latest(res.status, &res.body, current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.1.0", "v0.2.0"));
        assert!(is_newer("0.1.0", "0.1.1"));
        assert!(is_newer("0.9.0", "1.0"));
        assert!(!is_newer("0.2.0", "v0.2.0"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("0.10.0", "0.9.0"), "文字の順ではなく数で比べる");
        assert!(!is_newer("0.1.0", "nightly"));
        assert!(is_newer("0.1.0", "v0.2.0-beta"));
    }

    #[test]
    fn reads_github_release() {
        let body = br#"{"tag_name":"v0.2.0","html_url":"https://github.com/o/r/releases/tag/v0.2.0","draft":false,"prerelease":false}"#;
        assert_eq!(
            parse_latest(200, body, "0.1.0"),
            Some(Release { version: "v0.2.0".into(), url: "https://github.com/o/r/releases/tag/v0.2.0".into() })
        );
        assert_eq!(parse_latest(200, body, "0.2.0"), None, "同じ版なら知らせない");
        assert_eq!(parse_latest(404, b"{}", "0.1.0"), None, "リリースがない・リポジトリがない");
        let pre = br#"{"tag_name":"v0.3.0","html_url":"u","prerelease":true}"#;
        assert_eq!(parse_latest(200, pre, "0.1.0"), None, "試験版は知らせない");
        let req = latest_request("o/r");
        assert_eq!(req.url, "https://api.github.com/repos/o/r/releases/latest");
        assert!(req.headers.iter().any(|(k, _)| k == "User-Agent"));
    }

    /// GitHub の代わりに決まった応答を返す送り方で、確かめる処理を通しで動かす
    #[test]
    fn check_end_to_end_with_fake_github() {
        use raid_room_net::{BoxFuture, NetError, Response};
        struct Fake(u16, &'static str);
        impl Http for Fake {
            fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
                assert!(req.url.ends_with("/repos/o/r/releases/latest"));
                Box::pin(async move { Ok(Response { status: self.0, body: self.1.as_bytes().to_vec() }) })
            }
        }
        let newer = Fake(200, r#"{"tag_name":"v0.2.0","html_url":"https://example.com/r"}"#);
        let got = futures_lite::future::block_on(check(&newer, "o/r", "0.1.0"));
        assert_eq!(got.map(|r| r.version).as_deref(), Some("v0.2.0"));
        let none = Fake(404, r#"{"message":"Not Found"}"#);
        assert_eq!(futures_lite::future::block_on(check(&none, "o/r", "0.1.0")), None);
    }
}
