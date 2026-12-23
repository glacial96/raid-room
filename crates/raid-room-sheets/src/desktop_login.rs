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
    pub fn start_login(&self) -> Result<PendingLogin, Error> {
        loopback::start(
            AUTH_URI,
            None,
            "",
            &[("client_id", &self.client.client_id), ("scope", USER_SCOPE), ("access_type", "offline"), ("prompt", "consent")],
        )
        .map_err(Error::Auth)
    }

    /// ブラウザからのリダイレクトを待ってトークンを取得・保存する（待つ間はブロックするので、裏のスレッドで呼ぶ）。
    pub async fn finish_login(&self, pending: PendingLogin, timeout: Duration) -> Result<(), Error> {
        let code = pending.wait_for_code(timeout).map_err(Error::Auth)?;
        let body = form_encode(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", &self.client.client_id),
            ("client_secret", &self.client.client_secret),
            ("redirect_uri", &pending.redirect_uri),
            ("code_verifier", &pending.verifier),
        ]);
        let r = post_token(self.http.as_ref(), &body).await?;
        let refresh = r
            .refresh_token
            .ok_or_else(|| Error::Auth("リフレッシュトークンが返されませんでした".into()))?;
        save_token(&self.token_path, &refresh)?;
        *self.refresh_token.lock().expect("refresh token") = Some(refresh);
        self.cache.lock().expect("token cache").set(r.access_token, r.expires_in);
        Ok(())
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
    let json = serde_json::to_string(&SavedToken { refresh_token: refresh.to_string(), scope: USER_SCOPE.to_string() })
        .expect("token json");
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| Error::Auth(e.to_string()))
}

