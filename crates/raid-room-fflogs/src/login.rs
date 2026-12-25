//! FF Logs へのログイン（ブラウザでログイン → このパソコンで受け取る。OAuth の PKCE、シークレットなし）。
//!
//! 使う人がそれぞれ FF Logs で「Public Client」を作り、その ID をアプリに貼ってログインする（docs/decisions.md）。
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

use crate::{Error, LOGIN_EXPIRED};

pub const AUTHORIZE_URI: &str = "https://www.fflogs.com/oauth/authorize";
pub const TOKEN_URI: &str = "https://www.fflogs.com/oauth/token";
/// 受け取り先のポート。FF Logs は受け取り先の URL を完全一致で照合するので、固定にする。
/// 使う人は、クライアントの Redirect URLs に [`REDIRECT_URI`] をそのまま登録する
const LOGIN_PORT: u16 = 53135;
/// クライアントに登録する受け取り先（最後の `/` まで同じでないと、FF Logs が断る）
pub const REDIRECT_URI: &str = "http://127.0.0.1:53135/";
/// 許可してもらうこと。非公開のレポートを読むのに要る
const SCOPE: &str = "view-private-reports";

#[derive(Clone, Serialize, Deserialize)]
struct SavedToken {
    /// どのクライアントでログインしたか。ID を替えたら、前のトークンは使わない
    #[serde(default)]
    client_id: String,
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
    /// このクライアントでログインしたときのトークンが保存してあれば読み込む
    pub fn new(client_id: impl Into<String>, token_path: impl Into<PathBuf>, http: SharedHttp) -> Self {
        let (client_id, token_path) = (client_id.into(), token_path.into());
        let saved = std::fs::read_to_string(&token_path)
            .ok()
            .and_then(|s| serde_json::from_str::<SavedToken>(&s).ok())
            .filter(|t| t.client_id == client_id);
        Self { client_id, token_path, http, token: Mutex::new(saved) }
    }

    pub fn is_logged_in(&self) -> bool {
        self.token.lock().expect("token").is_some()
    }

    /// ログインを始める。返り値の `url` をブラウザで開き、`finish_login` で完了を待つ
    pub fn start_login(&self) -> Result<Pending, Error> {
        loopback::start(AUTHORIZE_URI, Some(LOGIN_PORT), "/", &[("client_id", &self.client_id), ("scope", SCOPE)]).map_err(Error::Auth)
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
            return Err(Error::Auth(LOGIN_EXPIRED.into()));
        };
        let body = form_encode(&[("grant_type", "refresh_token"), ("client_id", &self.client_id), ("refresh_token", &refresh)]);
        let t = self.post_token(&body).await.map_err(|e| match e {
            // ID は前に使えていたので、ID を疑わせない
            Error::Auth(_) => Error::Auth(LOGIN_EXPIRED.into()),
            e => e,
        })?;
        let token = t.access_token.clone();
        self.save(t)?;
        Ok(token)
    }

    async fn post_token(&self, body: &str) -> Result<TokenResponse, Error> {
        let res = self.http.send(Request::post(TOKEN_URI).form(body)).await.map_err(|e| Error::Http(e.to_string()))?;
        match res.status {
            200..300 => {}
            429 => return Err(Error::Limit),
            500.. => return Err(Error::Api(format!("{} {}", res.status, res.text().chars().take(300).collect::<String>()))),
            _ => {
                return Err(Error::Auth(
                    "FF Logs にログインできませんでした。Client ID が正しいか、クライアントの「Public Client」にチェックが入っているか確かめてください"
                        .into(),
                ));
            }
        }
        serde_json::from_slice(&res.body).map_err(|e| Error::Api(e.to_string()))
    }

    fn save(&self, t: TokenResponse) -> Result<(), Error> {
        let saved = SavedToken {
            client_id: self.client_id.clone(),
            access_token: t.access_token,
            refresh_token: t.refresh_token,
            expires_at: if t.expires_in > 0 { now_secs() + t.expires_in } else { 0 },
        };
        if let Some(dir) = self.token_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::Api(e.to_string()))?;
        }
        let json = serde_json::to_string(&saved).expect("token json");
        let tmp = self.token_path.with_extension("tmp");
        std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, &self.token_path)).map_err(|e| Error::Api(e.to_string()))?;
        *self.token.lock().expect("token") = Some(saved);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct Reply(u16, &'static str);

    impl raid_room_net::Http for Reply {
        fn send(&self, _: Request) -> raid_room_net::BoxFuture<'_, Result<raid_room_net::Response, raid_room_net::NetError>> {
            let res = raid_room_net::Response { status: self.0, body: self.1.as_bytes().to_vec() };
            Box::pin(async move { Ok(res) })
        }
    }

    fn token_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("raid-room-login-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("fflogs_token.json")
    }

    fn token(expires_in: u64) -> TokenResponse {
        TokenResponse { access_token: "a".into(), refresh_token: Some("r".into()), expires_in }
    }

    /// 案内に出す受け取り先と、実際に受け取るところが同じ。非公開のレポートを読む許可も求める
    #[test]
    fn asks_for_private_reports_at_the_registered_address() {
        let login = UserLogin::new("my-id", token_path("start"), Arc::new(Reply(200, "")));
        let p = login.start_login().unwrap();
        assert_eq!(p.redirect_uri, REDIRECT_URI);
        assert!(p.url.contains("client_id=my-id") && p.url.contains("scope=view-private-reports"));
    }

    /// 開き直してもログインしたまま。ほかの ID に替えたら、前のログインは使わない
    #[test]
    fn a_login_belongs_to_its_client() {
        let path = token_path("client");
        let http: SharedHttp = Arc::new(Reply(200, ""));
        UserLogin::new("one", &path, http.clone()).save(token(3600)).unwrap();
        assert!(UserLogin::new("one", &path, http.clone()).is_logged_in());
        assert!(!UserLogin::new("two", &path, http).is_logged_in());
    }

    /// 期限が切れて取り直せないとき、断られたのなら認証のエラー、FF Logs の不調ならそうではない
    #[test]
    fn a_refused_refresh_is_an_auth_error() {
        let refresh = |status| {
            let login = UserLogin::new("id", token_path(&format!("refresh-{status}")), Arc::new(Reply(status, "{}")));
            login.save(token(1)).unwrap();
            futures_lite::future::block_on(login.access_token()).unwrap_err()
        };
        assert!(matches!(refresh(401), Error::Auth(m) if m == LOGIN_EXPIRED));
        assert!(matches!(refresh(503), Error::Api(_)));
        assert!(matches!(refresh(429), Error::Limit));
    }
}
