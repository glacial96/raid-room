//! FF Logs へのログイン（ブラウザでログイン → このパソコンで受け取る。OAuth の PKCE、シークレットなし）。
//!
//! 配る人が FF Logs で「Public Client」を1つ作り、そのクライアント ID をアプリに入れておけば、
//! 使う人は「FF Logs でログイン」を押して許可するだけになる（各自でクライアントを作らなくてよい）。
//! ログインした人の権限で読むので、その人が見られる非公開のレポートも読める。
//!
//! 受け取り用のポートを開く・トークンをファイルに保存するので、デスクトップだけ（`desktop` 機能）。
//! Web 版では同じ PKCE をブラウザで行う（docs/specs/web.md）。

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use raid_room_net::loopback::{self, Pending, form_encode};
use raid_room_net::{Request, SharedHttp, now_secs};
use serde::{Deserialize, Serialize};

use crate::Error;

pub const AUTHORIZE_URI: &str = "https://www.fflogs.com/oauth/authorize";
pub const TOKEN_URI: &str = "https://www.fflogs.com/oauth/token";
/// 受け取り先のポート。FF Logs は受け取り先の URL を完全一致で照合するので、固定にする。
/// 配る人は、クライアントの Redirect URLs に [`redirect_uri`] をそのまま登録する
pub const LOGIN_PORT: u16 = 53135;

/// クライアントに登録する受け取り先
pub fn redirect_uri() -> String {
    format!("http://127.0.0.1:{LOGIN_PORT}/")
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedToken {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    /// UNIX 時間の秒。0 ならわからない（期限切れまで使う）
    #[serde(default)]
    expires_at: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: u64,
}

/// ログイン（トークンをファイルに保存して使い回す）
pub struct UserLogin {
    client_id: String,
    token_path: PathBuf,
    http: SharedHttp,
    token: Mutex<Option<SavedToken>>,
}

impl UserLogin {
    /// 保存済みのトークンがあれば読み込む
    pub fn new(client_id: impl Into<String>, token_path: impl Into<PathBuf>, http: SharedHttp) -> Self {
        let token_path = token_path.into();
        let saved = std::fs::read_to_string(&token_path).ok().and_then(|s| serde_json::from_str::<SavedToken>(&s).ok());
        Self { client_id: client_id.into(), token_path, http, token: Mutex::new(saved) }
    }

    pub fn is_logged_in(&self) -> bool {
        self.token.lock().expect("token").is_some()
    }

    /// ログインを始める。返り値の `url` をブラウザで開き、`finish_login` で完了を待つ
    pub fn start_login(&self) -> Result<Pending, Error> {
        loopback::start(AUTHORIZE_URI, Some(LOGIN_PORT), "/", &[("client_id", &self.client_id)]).map_err(Error::Auth)
    }

    /// ブラウザから戻ってくるのを待ってトークンを取り、保存する（待つ間はブロックするので、裏のスレッドで呼ぶ）
    pub async fn finish_login(&self, pending: Pending, timeout: Duration) -> Result<(), Error> {
        let code = pending.wait_for_code(timeout).map_err(Error::Auth)?;
        let body = form_encode(&[
            ("grant_type", "authorization_code"),
            ("client_id", &self.client_id),
            ("code", &code),
            ("redirect_uri", &pending.redirect_uri),
            ("code_verifier", &pending.verifier),
        ]);
        let t = self.post_token(&body).await?;
        self.save(t)
    }

    pub fn logout(&self) {
        *self.token.lock().expect("token") = None;
        let _ = std::fs::remove_file(&self.token_path);
    }

    /// 使えるアクセストークン。期限が近ければリフレッシュトークンで取り直す
    pub async fn access_token(&self) -> Result<String, Error> {
        let saved = self.token.lock().expect("token").clone().ok_or_else(|| Error::Auth("FF Logs にログインしていません".into()))?;
        let fresh = saved.expires_at == 0 || now_secs() + 60 < saved.expires_at;
        if fresh {
            return Ok(saved.access_token);
        }
        let Some(refresh) = saved.refresh_token else {
            return Err(Error::Auth("FF Logs のログインの期限が切れました。もう一度ログインしてください".into()));
        };
        let body = form_encode(&[("grant_type", "refresh_token"), ("client_id", &self.client_id), ("refresh_token", &refresh)]);
        let t = self.post_token(&body).await?;
        let token = t.access_token.clone();
        self.save(t)?;
        Ok(token)
    }

    async fn post_token(&self, body: &str) -> Result<TokenResponse, Error> {
        let res = self.http.send(Request::post(TOKEN_URI).form(body)).await.map_err(|e| Error::Http(e.to_string()))?;
        if !res.ok() {
            return Err(Error::Auth(format!("FF Logs のログインに失敗しました（{}）: {}", res.status, res.text())));
        }
        serde_json::from_slice(&res.body).map_err(|e| Error::Auth(e.to_string()))
    }

    fn save(&self, t: TokenResponse) -> Result<(), Error> {
        let saved = SavedToken {
            access_token: t.access_token,
            refresh_token: t.refresh_token,
            expires_at: if t.expires_in > 0 { now_secs() + t.expires_in } else { 0 },
        };
        if let Some(dir) = self.token_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::Auth(e.to_string()))?;
        }
        let json = serde_json::to_string(&saved).expect("token json");
        let tmp = self.token_path.with_extension("tmp");
        std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, &self.token_path)).map_err(|e| Error::Auth(e.to_string()))?;
        *self.token.lock().expect("token") = Some(saved);
        Ok(())
    }
}
