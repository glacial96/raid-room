//! Google の認証（スプレッドシートの同期）。どの認証を使うかを選ぶのはここだけ。
//! 画面（`view/sheets.rs`）は `GoogleAuth` のメソッドだけを使う

use std::path::PathBuf;
use std::sync::Arc;

use raid_room_store::Storage;

use super::{config_dir, http};

/// ログイン後のリフレッシュトークンの保存先（デスクトップのログインがファイルに保存する）
fn token_path() -> PathBuf {
    config_dir().join("google_token.json")
}

/// Google の認証
pub enum GoogleAuth {
    /// 利用者のログイン（ブラウザ）
    User(Arc<raid_room_sheets::InstalledApp>),
    /// ログイン不要（サービスアカウント）。「リンクを知っている全員が編集できる」シートなら、URL を貼るだけで使える。
    /// 2つ目はサービスアカウントのメールアドレス（シートを個別に共有するとき用）
    Service(Arc<dyn raid_room_sheets::TokenSource>, String),
}

/// アプリに入れておく、デスクトップアプリ用の OAuth クライアント（ID とシークレット）。
/// Google は配布するデスクトップアプリのこの2つを秘密として扱わない（ソースに入れて配ってよい）。
/// ここに書くか、ビルドするときの環境変数 RAID_ROOM_GOOGLE_CLIENT_ID / RAID_ROOM_GOOGLE_CLIENT_SECRET で入れる。
/// 入っていれば、使う人は「Google でログイン」を押すだけでよい
const BUILT_IN_CLIENT_ID: &str = "";
const BUILT_IN_CLIENT_SECRET: &str = "";

fn built_in_client() -> Option<raid_room_sheets::ClientSecret> {
    let id = option_env!("RAID_ROOM_GOOGLE_CLIENT_ID").unwrap_or(BUILT_IN_CLIENT_ID);
    let secret = option_env!("RAID_ROOM_GOOGLE_CLIENT_SECRET").unwrap_or(BUILT_IN_CLIENT_SECRET);
    (!id.trim().is_empty()).then(|| raid_room_sheets::ClientSecret { client_id: id.trim().into(), client_secret: secret.trim().into() })
}

impl GoogleAuth {
    /// 通信に使う認証。ログインが要るのにまだなら、その旨のメッセージ
    pub fn token_source(&self) -> Result<Arc<dyn raid_room_sheets::TokenSource>, String> {
        match self {
            GoogleAuth::User(app) if !app.is_logged_in() => Err("先に Google にログインしてください".into()),
            GoogleAuth::User(app) => Ok(app.clone()),
            GoogleAuth::Service(src, _) => Ok(src.clone()),
        }
    }

    /// 利用者のログインのとき、そのログイン
    pub fn user(&self) -> Option<&Arc<raid_room_sheets::InstalledApp>> {
        match self {
            GoogleAuth::User(app) => Some(app),
            GoogleAuth::Service(..) => None,
        }
    }

    /// サービスアカウントのメールアドレス（シートを個別に共有するとき用。ないときは None）
    pub fn service_email(&self) -> Option<&str> {
        match self {
            GoogleAuth::Service(_, email) if !email.is_empty() => Some(email),
            _ => None,
        }
    }
}

/// Google の認証を選ぶ:
/// 1. 環境変数 GOOGLE_ACCESS_TOKEN / GOOGLE_SA_KEY_B64、設定フォルダの service_account.json（開発・上級者向け。ログイン不要）
/// 2. アプリに入れた OAuth クライアント（ふつうはこれ。「Google でログイン」を押すだけ）
/// 3. 設定フォルダの google_client.json（自分の OAuth クライアントを使いたいとき）
pub fn pick(storage: &Storage) -> Result<GoogleAuth, String> {
    let service = |sa: raid_room_sheets::ServiceAccount| {
        let email = sa.email().to_string();
        GoogleAuth::Service(Arc::new(sa), email)
    };
    if let Ok(t) = std::env::var("GOOGLE_ACCESS_TOKEN") {
        return Ok(GoogleAuth::Service(Arc::new(raid_room_sheets::StaticToken(t)), String::new()));
    }
    if let Ok(b64) = std::env::var("GOOGLE_SA_KEY_B64") {
        return raid_room_sheets::ServiceAccount::from_base64(&b64, http()).map(service).map_err(|e| e.to_string());
    }
    if let Some(json) = storage.config_text("service_account.json") {
        return raid_room_sheets::ServiceAccount::from_json(&json, http()).map(service).map_err(|e| e.to_string());
    }
    let client = match storage.config_text("google_client.json") {
        Some(json) => raid_room_sheets::ClientSecret::from_json(&json).map_err(|e| e.to_string())?,
        None => built_in_client().ok_or_else(|| {
            "このアプリには Google のログイン設定が入っていません（ビルドした人が docs/runbooks/release.md の手順で入れる必要があります）".to_string()
        })?,
    };
    Ok(GoogleAuth::User(Arc::new(raid_room_sheets::InstalledApp::new(client, token_path(), http()))))
}


#[cfg(test)]
mod tests {
    use super::GoogleAuth;
    use std::sync::Arc;

    #[test]
    fn service_accounts_need_no_login() {
        let token = |email: &str| GoogleAuth::Service(Arc::new(raid_room_sheets::StaticToken("t".into())), email.into());
        assert!(token("").token_source().is_ok());
        assert!(token("").user().is_none());
        assert_eq!(token("").service_email(), None, "トークンだけのときはメールアドレスがない");
        assert_eq!(token("sa@example.com").service_email(), Some("sa@example.com"));
    }
}
