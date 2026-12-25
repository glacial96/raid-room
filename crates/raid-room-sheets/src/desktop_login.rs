//! デスクトップアプリ向けの Google ログイン（ブラウザでログイン → ループバックで受け取る、PKCE つき）。
//! リフレッシュトークンをファイルに保存して、次回からはログイン不要。
//!
//! 受け取り用のポートを開く・ファイルに保存する・乱数を使うので、デスクトップだけ（`desktop` 機能）。
//! Web 版のログインは別に作る（docs/specs/web.md）。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use raid_room_net::{BoxFuture, SharedHttp, loopback};
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::auth::{Cached, ClientSecret, TokenSource, USER_SCOPE, form_encode, post_token};

const AUTH_URI: &str = "https://accounts.google.com/o/oauth2/v2/auth";

#[derive(Serialize, Deserialize)]
struct SavedToken {
    refresh_token: String,
    /// ログインしたときのスコープ（スコープを変えた版では、もう一度ログインしてもらう）
    #[serde(default)]
    scope: String,
}

/// ログイン済みの利用者（リフレッシュトークンを保存して使い回す）
pub struct InstalledApp {
    client: ClientSecret,
    token_path: PathBuf,
    http: SharedHttp,
    refresh_token: Mutex<Option<String>>,
    cache: Mutex<Cached>,
}

/// ブラウザでのログインを始めた状態（`url` をブラウザで開く）
pub type PendingLogin = loopback::Pending;

impl InstalledApp {
    /// 保存済みのリフレッシュトークンがあれば読み込む。
    pub fn new(client: ClientSecret, token_path: impl Into<PathBuf>, http: SharedHttp) -> Self {
        let token_path = token_path.into();
        let saved = std::fs::read_to_string(&token_path)
            .ok()
            .and_then(|s| serde_json::from_str::<SavedToken>(&s).ok())
            .filter(|t| t.scope == USER_SCOPE)
            .map(|t| t.refresh_token);
        Self { client, token_path, http, refresh_token: Mutex::new(saved), cache: Mutex::new(Cached::default()) }
    }

    pub fn is_logged_in(&self) -> bool {
        self.refresh_token.lock().expect("refresh token").is_some()
    }

    /// ログインを始める。返り値の `url` をブラウザで開き、`finish_login` で完了を待つ。
    ///
    /// `sheet`（スプレッドシートの ID）を渡すと、許可のあとに Google の「ファイルを選ぶ画面」が、そのシートだけに絞って出る。
    /// ほかの人が作ったシートは、ここで本人が選ぶまでアプリから触れない。
    /// <https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker>
    pub fn start_login(&self, sheet: Option<&str>) -> Result<PendingLogin, Error> {
        let mut params =
            vec![("client_id", self.client.client_id.as_str()), ("scope", USER_SCOPE), ("access_type", "offline"), ("prompt", "consent")];
        if let Some(id) = sheet {
            params.extend([("trigger_onepick", "true"), ("file_ids", id)]);
        }
        loopback::start(AUTH_URI, None, "", &params).map_err(Error::Auth)
    }

    /// ブラウザからのリダイレクトを待ってトークンを取得・保存する（待つ間はブロックするので、裏のスレッドで呼ぶ）。
    /// 返すのは、ブラウザで選んだファイルの ID。
    pub async fn finish_login(&self, pending: PendingLogin, timeout: Duration) -> Result<Vec<String>, Error> {
        let back = pending.wait(timeout).map_err(Error::Auth)?;
        let body = form_encode(&[
            ("grant_type", "authorization_code"),
            ("code", &back.code),
            ("client_id", &self.client.client_id),
            ("client_secret", &self.client.client_secret),
            ("redirect_uri", &pending.redirect_uri),
            ("code_verifier", &pending.verifier),
        ]);
        let r = post_token(self.http.as_ref(), &body).await?;
        let refresh = r.refresh_token.ok_or_else(|| Error::Auth("リフレッシュトークンが返されませんでした".into()))?;
        save_token(&self.token_path, &refresh)?;
        *self.refresh_token.lock().expect("refresh token") = Some(refresh);
        self.cache.lock().expect("token cache").set(r.access_token, r.expires_in);
        Ok(back.param("picked_file_ids").map(|ids| ids.split(',').map(str::to_string).collect()).unwrap_or_default())
    }

    pub fn logout(&self) {
        *self.refresh_token.lock().expect("refresh token") = None;
        *self.cache.lock().expect("token cache") = Cached::default();
        let _ = std::fs::remove_file(&self.token_path);
    }
}

impl TokenSource for InstalledApp {
    fn token(&self) -> BoxFuture<'_, Result<String, Error>> {
        Box::pin(async move {
            // ロックは await をまたいで持たない
            if let Some(t) = self.cache.lock().expect("token cache").valid() {
                return Ok(t);
            }
            let refresh = self
                .refresh_token
                .lock()
                .expect("refresh token")
                .clone()
                .ok_or_else(|| Error::Auth("Google にログインしていません".into()))?;
            let body = form_encode(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
                ("client_id", &self.client.client_id),
                ("client_secret", &self.client.client_secret),
            ]);
            let r = post_token(self.http.as_ref(), &body).await?;
            self.cache.lock().expect("token cache").set(r.access_token.clone(), r.expires_in);
            Ok(r.access_token)
        })
    }
}

fn save_token(path: &Path, refresh: &str) -> Result<(), Error> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::Auth(e.to_string()))?;
    }
    let json =
        serde_json::to_string(&SavedToken { refresh_token: refresh.to_string(), scope: USER_SCOPE.to_string() }).expect("token json");
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| Error::Auth(e.to_string()))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::sync::Arc;

    use raid_room_net::{Http, NetError, Request, Response};

    use super::*;

    /// 認可コードをトークンに替えるところだけを答える
    struct TokenServer;

    impl Http for TokenServer {
        fn send(&self, _: Request) -> BoxFuture<'_, Result<Response, NetError>> {
            Box::pin(async {
                Ok(Response { status: 200, body: br#"{"access_token":"a","expires_in":3600,"refresh_token":"r"}"#.to_vec() })
            })
        }
    }

    fn app(dir: &Path) -> InstalledApp {
        let client = ClientSecret { client_id: "id".into(), client_secret: "sec".into() };
        InstalledApp::new(client, dir.join("google_token.json"), Arc::new(TokenServer))
    }

    /// シートを渡したときだけ、そのシートを選ぶ画面を頼む。選んだシートが分かり、次からはログインしたまま
    #[test]
    fn picks_a_sheet() {
        let dir = std::env::temp_dir().join(format!("raid-room-login-{}", std::process::id()));
        let a = app(&dir);
        assert!(!a.start_login(None).unwrap().url.contains("onepick"));
        let p = a.start_login(Some("sheet-1")).unwrap();
        assert!(p.url.contains("trigger_onepick=true") && p.url.contains("file_ids=sheet-1") && p.url.contains("prompt=consent"));
        // シートを選ぶ画面は、drive.file だけのときしか使えない
        assert!(p.url.contains("scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fdrive.file&"), "{}", p.url);

        let state = p.url.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string();
        let addr = p.redirect_uri.trim_start_matches("http://").to_string();
        let t = std::thread::spawn(move || {
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            write!(s, "GET /?picked_file_ids=sheet-1&code=c&state={state} HTTP/1.1\r\n\r\n").unwrap();
            let _ = s.read_to_string(&mut String::new());
        });
        let picked = futures_lite::future::block_on(a.finish_login(p, Duration::from_secs(5))).unwrap();
        t.join().unwrap();
        assert_eq!(picked, ["sheet-1"]);
        assert!(app(&dir).is_logged_in());
        // 前の版（広いスコープ）のログインは使わない
        std::fs::write(dir.join("google_token.json"), r#"{"refresh_token":"r","scope":"https://www.googleapis.com/auth/spreadsheets"}"#)
            .unwrap();
        assert!(!app(&dir).is_logged_in());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
