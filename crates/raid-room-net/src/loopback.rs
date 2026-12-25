//! ブラウザでログインして、結果をこのパソコンの `127.0.0.1` で受け取る（OAuth の PKCE ＋ ループバック）。
//! Google と FF Logs のログインで共通。ポートを開くのでデスクトップだけ（`native` 機能）。

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// URL に入れられる乱数の文字列
pub fn random_string(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| format!("乱数の取得に失敗: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// `application/x-www-form-urlencoded` の形にする（URL のクエリにも使える）
pub fn form_encode(pairs: &[(&str, &str)]) -> String {
    fn enc(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    }
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

/// ログインを始めた状態。`url` をブラウザで開き、[`Pending::wait_for_code`] で結果を待つ
pub struct Pending {
    listener: TcpListener,
    /// PKCE の検証用の文字列（トークンを取るときに送る）
    pub verifier: String,
    /// 受け取り先（トークンを取るときにも同じものを送る）
    pub redirect_uri: String,
    state: String,
    /// ブラウザで開く URL
    pub url: String,
    cancel: Cancel,
}

/// ブラウザから戻ってきたもの
#[derive(Debug, PartialEq)]
pub struct Returned {
    /// 認可コード
    pub code: String,
    query: String,
}

impl Returned {
    /// 認可コードと一緒に戻ってきた値（サービスごとのもの）
    pub fn param(&self, key: &str) -> Option<String> {
        query_param(&self.query, key)
    }
}

/// 待つのをやめるための印。`cancel` すると [`Pending::wait_for_code`] が終わり、ポートが空く
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// ログインを始める。
///
/// - `authorize_uri`: ログインの画面（例: Google・FF Logs の `/oauth/authorize`）
/// - `port`: 受け取るポート。`None` なら空いているポート（Google は任意のポートを許す）。
///   受け取り先を完全一致で登録する必要があるサービス（FF Logs）では固定にする
/// - `path`: 受け取り先のパス（`/` など）
/// - `params`: `client_id`・`scope` など、サービスごとの値（`redirect_uri`・PKCE・`state` はここで足す）
pub fn start(authorize_uri: &str, port: Option<u16>, path: &str, params: &[(&str, &str)]) -> Result<Pending, String> {
    let listener = TcpListener::bind(("127.0.0.1", port.unwrap_or(0))).map_err(|e| match port {
        Some(_) if e.kind() == std::io::ErrorKind::AddrInUse => {
            "ほかのレイドルームがログインを待っているようです。そちらを閉じて、もう一度押してください".into()
        }
        Some(p) => format!("受け取り用のポート {p} を開けません: {e}"),
        None => format!("受け取り用のポートを開けません: {e}"),
    })?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}{path}");
    let verifier = random_string(48)?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_string(16)?;
    let mut all: Vec<(&str, &str)> = params.to_vec();
    all.extend([
        ("redirect_uri", redirect_uri.as_str()),
        ("response_type", "code"),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", state.as_str()),
    ]);
    let url = format!("{authorize_uri}?{}", form_encode(&all));
    Ok(Pending { listener, verifier, redirect_uri, state, url, cancel: Cancel::default() })
}

impl Pending {
    pub fn canceler(&self) -> Cancel {
        self.cancel.clone()
    }

    /// ブラウザから戻ってくるのを待ち、認可コードを返す（待つ間はブロックするので、裏のスレッドで呼ぶ）
    pub fn wait_for_code(&self, timeout: Duration) -> Result<String, String> {
        self.wait(timeout).map(|r| r.code)
    }

    /// [`Pending::wait_for_code`] と同じ。一緒に戻ってきた値も読める
    pub fn wait(&self, timeout: Duration) -> Result<Returned, String> {
        let deadline = std::time::Instant::now() + timeout;
        self.listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        loop {
            if self.cancel.0.load(Ordering::Relaxed) {
                return Err("ログインをやめました".into());
            }
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    // ブラウザは、何も送らない接続を先に開いておくことがある。そこで止まらず、次の接続を待つ
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                    let mut line = String::new();
                    if BufReader::new(&stream).read_line(&mut line).is_err() {
                        continue;
                    }
                    // "GET /?code=...&state=... HTTP/1.1"
                    let path = line.split_whitespace().nth(1).unwrap_or("");
                    let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
                    let code = query_param(query, "code");
                    let state_ok = query_param(query, "state").as_deref() == Some(self.state.as_str());
                    let err = query_param(query, "error");
                    let (msg, result) = match (code, state_ok, err) {
                        (Some(c), true, _) => (
                            "許可しました。このタブを閉じて、アプリに戻ってください。",
                            Some(Ok(Returned { code: c, query: query.to_string() })),
                        ),
                        (_, _, Some(e)) if e == "access_denied" => (
                            "許可しませんでした。このタブを閉じて、アプリに戻ってください。",
                            Some(Err("ブラウザで許可されなかったので、ログインしていません".into())),
                        ),
                        (_, _, Some(e)) => ("ログインが中止されました。", Some(Err(format!("ログインが中止されました: {e}")))),
                        // やめたあとの、前のタブから戻ってきた
                        (Some(_), false, None) => {
                            ("このタブは古いログインのものです。閉じて、新しく開いたほうのタブで許可してください。", None)
                        }
                        _ => ("", None),
                    };
                    if msg.is_empty() {
                        // favicon などの関係ないリクエスト
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                        continue;
                    }
                    let html = format!("<!doctype html><meta charset=utf-8><p style=\"font-family:sans-serif\">{msg}</p>");
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{html}",
                        html.len()
                    );
                    if let Some(result) = result {
                        return result;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() > deadline {
                        return Err("ログインがタイムアウトしました".into());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(form_encode(&[("a", "x y/z")]), "a=x%20y%2Fz");
        assert_eq!(query_param("code=4%2F0Ab&state=s", "code").as_deref(), Some("4/0Ab"));
        assert_eq!(percent_decode("%E3%81%82"), "あ");
    }

    /// ブラウザの代わりに受け取り先へアクセスして、認可コードを受け取れる
    #[test]
    fn receives_code() {
        let p = start("https://example.com/oauth/authorize", None, "/", &[("client_id", "id")]).unwrap();
        assert!(p.url.contains("code_challenge_method=S256") && p.url.contains("client_id=id"));
        let state = query_param(p.url.split_once('?').unwrap().1, "state").unwrap();
        let addr = p.redirect_uri.trim_start_matches("http://").trim_end_matches('/').to_string();
        let t = std::thread::spawn(move || {
            // 古いタブからの戻りには、そう知らせて待ち続ける
            let mut old = std::net::TcpStream::connect(&addr).unwrap();
            write!(old, "GET /?code=old&state=old HTTP/1.1\r\n\r\n").unwrap();
            let mut reply = String::new();
            std::io::Read::read_to_string(&mut old, &mut reply).unwrap();
            assert!(reply.contains("古いログイン"));
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            write!(s, "GET /?code=abc&state={state}&picked=x%2Cy HTTP/1.1\r\n\r\n").unwrap();
        });
        let r = p.wait(Duration::from_secs(5)).unwrap();
        assert_eq!((r.code.as_str(), r.param("picked").as_deref(), r.param("none")), ("abc", Some("x,y"), None));
        t.join().unwrap();
    }

    /// 何も送らない接続があっても止まらない。やめると、待つのが終わる
    #[test]
    fn can_be_cancelled() {
        let p = start("https://example.com/oauth/authorize", None, "/", &[]).unwrap();
        let _idle = std::net::TcpStream::connect(p.redirect_uri.trim_start_matches("http://").trim_end_matches('/')).unwrap();
        let cancel = p.canceler();
        let t = std::thread::spawn(move || p.wait_for_code(Duration::from_secs(60)));
        cancel.cancel();
        assert_eq!(t.join().unwrap(), Err("ログインをやめました".into()));
    }
}
