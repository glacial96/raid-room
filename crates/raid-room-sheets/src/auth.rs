//! Google の認証（トークンの取得）。
//!
//! - アプリの利用者: デスクトップアプリ向け OAuth（`desktop_login`。デスクトップだけ）
//! - 開発・自動テスト: サービスアカウントの鍵（JSON）で JWT を署名してトークンを取得
//!
//! 通信は `raid_room_net::Http` を通す（Web でも同じ処理が使えるように）。

use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use raid_room_net::{BoxFuture, Http, MaybeSend, Request, SharedHttp, now_secs};
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use serde::Deserialize;
use sha2::Sha256;

use crate::Error;

/// サービスアカウント（開発用）のスコープ: 共有されたシートとリンク共有のシートを読み書きする
pub const SCOPE: &str = "https://www.googleapis.com/auth/spreadsheets";
/// 利用者のログインのスコープ（空白区切り）。
/// - spreadsheets: 共有されたスプレッドシートを読み書きする（ほかの人が作ったシートも、複数人でアプリから編集できるように）
/// - drive.file: アプリで作ったシートに「リンクを知っている全員・編集者」の権限を付ける（ドライブのほかのファイルには触れない）
///
/// spreadsheets は Google の「センシティブなスコープ」。同意画面が「テスト」の間はテストユーザーなら使え、
/// 「本番環境」にするには Google の確認（審査）が要る。
/// 変えると、保存済みのログインは使わずにログインし直しになる（`SavedToken::scope` と比べる）。
pub const USER_SCOPE: &str = "https://www.googleapis.com/auth/spreadsheets https://www.googleapis.com/auth/drive.file";
pub(crate) const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

/// アクセストークンを返すもの
pub trait TokenSource: MaybeSend {
    fn token(&self) -> BoxFuture<'_, Result<String, Error>>;
}

/// 固定のトークン（環境のプロキシがトークンを差し込む場合など）
pub struct StaticToken(pub String);

impl TokenSource for StaticToken {
    fn token(&self) -> BoxFuture<'_, Result<String, Error>> {
        Box::pin(async move { Ok(self.0.clone()) })
    }
}

#[derive(Deserialize)]
pub(crate) struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub expires_in: u64,
    #[serde(default)]
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct ErrorResponse {
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

pub(crate) fn form_encode(pairs: &[(&str, &str)]) -> String {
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

/// 利用者のログイン（認可コード・リフレッシュトークン）でトークンを取る
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) async fn post_token(http: &dyn Http, body: &str) -> Result<TokenResponse, Error> {
    post_token_to(http, TOKEN_URI, body).await
}

async fn post_token_to(http: &dyn Http, uri: &str, body: &str) -> Result<TokenResponse, Error> {
    let resp = http.send(Request::post(uri).form(body)).await.map_err(|e| Error::Http(e.to_string()))?;
    let status = resp.status;
    let text = resp.text();
    if status != 200 {
        let detail = serde_json::from_str::<ErrorResponse>(&text)
            .map(|e| format!("{} {}", e.error, e.error_description))
            .unwrap_or(text);
        return Err(Error::Auth(format!("トークンの取得に失敗しました（{status}）: {detail}")));
    }
    serde_json::from_str(&text).map_err(|e| Error::Auth(e.to_string()))
}

/// 期限つきトークンのキャッシュ
#[derive(Default)]
pub(crate) struct Cached {
    token: String,
    expires_at: u64,
}

impl Cached {
    pub(crate) fn valid(&self) -> Option<String> {
        (!self.token.is_empty() && now_secs() + 60 < self.expires_at).then(|| self.token.clone())
    }

    pub(crate) fn set(&mut self, token: String, expires_in: u64) {
        self.token = token;
        self.expires_at = now_secs() + expires_in.max(60);
    }
}

// ─── サービスアカウント ───

#[derive(Deserialize)]
struct ServiceAccountKey {
    client_email: String,
    private_key: String,
    #[serde(default)]
    token_uri: Option<String>,
}

pub struct ServiceAccount {
    email: String,
    key: SigningKey<Sha256>,
    token_uri: String,
    http: SharedHttp,
    cache: Mutex<Cached>,
}

impl ServiceAccount {
    pub fn from_json(json: &str, http: SharedHttp) -> Result<Self, Error> {
        let k: ServiceAccountKey =
            serde_json::from_str(json).map_err(|e| Error::Auth(format!("サービスアカウントの鍵が読めません: {e}")))?;
        let pk = rsa::RsaPrivateKey::from_pkcs8_pem(&k.private_key)
            .map_err(|e| Error::Auth(format!("秘密鍵が読めません: {e}")))?;
        Ok(Self {
            email: k.client_email,
            key: SigningKey::<Sha256>::new(pk),
            token_uri: k.token_uri.unwrap_or_else(|| TOKEN_URI.into()),
            http,
            cache: Mutex::new(Cached::default()),
        })
    }

    /// base64 にした鍵 JSON（環境変数に入れやすい形）から。
    pub fn from_base64(b64: &str, http: SharedHttp) -> Result<Self, Error> {
        let bytes = STANDARD
            .decode(b64.trim())
            .map_err(|e| Error::Auth(format!("鍵の base64 が読めません: {e}")))?;
        Self::from_json(&String::from_utf8_lossy(&bytes), http)
    }

    pub fn email(&self) -> &str {
        &self.email
    }

    fn assertion(&self) -> String {
        let iat = now_secs();
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = serde_json::json!({
            "iss": self.email,
            "scope": SCOPE,
            "aud": self.token_uri,
            "iat": iat,
            "exp": iat + 3600,
        });
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let input = format!("{header}.{payload}");
        let sig = self.key.sign(input.as_bytes());
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()))
    }
}

impl TokenSource for ServiceAccount {
    fn token(&self) -> BoxFuture<'_, Result<String, Error>> {
        Box::pin(async move {
            // ロックは await をまたいで持たない
            if let Some(t) = self.cache.lock().expect("token cache").valid() {
                return Ok(t);
            }
            let body = form_encode(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", &self.assertion()),
            ]);
            let r = post_token_to(self.http.as_ref(), &self.token_uri, &body).await?;
            self.cache.lock().expect("token cache").set(r.access_token.clone(), r.expires_in);
            Ok(r.access_token)
        })
    }
}

// ─── OAuth のクライアント ───

/// Google Cloud でダウンロードしたクライアントの JSON（"installed" 形式）
#[derive(Debug, Clone, Deserialize)]
pub struct ClientSecret {
    pub client_id: String,
    pub client_secret: String,
}

impl ClientSecret {
    /// `client_secret_xxx.json` の中身から。
    pub fn from_json(json: &str) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct File {
            installed: Option<ClientSecret>,
            web: Option<ClientSecret>,
        }
        let f: File = serde_json::from_str(json).map_err(|e| Error::Auth(format!("クライアントの JSON が読めません: {e}")))?;
        f.installed
            .or(f.web)
            .ok_or_else(|| Error::Auth("クライアントの JSON に installed がありません（デスクトップアプリで作成してください）".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_helpers() {
        assert_eq!(form_encode(&[("a", "x y/z")]), "a=x%20y%2Fz");
    }

    #[test]
    fn client_json() {
        let c = ClientSecret::from_json(r#"{"installed":{"client_id":"id","client_secret":"sec","redirect_uris":["http://localhost"]}}"#)
            .unwrap();
        assert_eq!(c.client_id, "id");
    }
}
