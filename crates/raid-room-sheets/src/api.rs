//! Google Sheets API v4 の最小限のクライアント。
//!
//! 要求を作って `raid_room_net::Http` で送り、応答を読む。送り方（デスクトップ / Web）は呼ぶ側が決める。

use std::sync::Arc;

use raid_room_net::{Request, Response, SharedHttp};
use serde_json::{Value, json};

use crate::Error;
use crate::auth::TokenSource;

const BASE: &str = "https://sheets.googleapis.com/v4/spreadsheets";
const DRIVE_FILES: &str = "https://www.googleapis.com/drive/v3/files";

/// スプレッドシートのURLかIDから、IDを取り出す。
pub fn spreadsheet_id(url_or_id: &str) -> Option<String> {
    let s = url_or_id.trim();
    if let Some(rest) = s.split("/spreadsheets/d/").nth(1) {
        let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
        return (!id.is_empty()).then_some(id);
    }
    (s.len() > 20 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then(|| s.to_string())
}

fn enc_range(r: &str) -> String {
    r.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'!' | b':' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// シート名を A1 表記の範囲に使える形に（'...'で囲む）
pub fn quote_sheet(title: &str) -> String {
    format!("'{}'", title.replace('\'', "''"))
}

#[derive(Clone)]
pub struct Sheets {
    id: String,
    auth: Arc<dyn TokenSource>,
    http: SharedHttp,
}

/// API の応答を結果にする（状態コードごとに、どうすればいいかが分かるエラーに）
pub(crate) fn read_response(resp: Response) -> Result<Value, Error> {
    let text = resp.text();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if resp.status != 200 {
        let msg = v["error"]["message"].as_str().unwrap_or(&text).to_string();
        return Err(match resp.status {
            401 => Error::Auth(format!("認証に失敗しました: {msg}")),
            403 => Error::Api(format!("このスプレッドシートへのアクセス権がありません（編集者として共有してください）: {msg}")),
            404 => Error::Api(format!("スプレッドシートが見つかりません: {msg}")),
            s => Error::Api(format!("{s}: {msg}")),
        });
    }
    Ok(v)
}

impl Sheets {
    pub fn new(spreadsheet_id: impl Into<String>, auth: Arc<dyn TokenSource>, http: SharedHttp) -> Self {
        Self { id: spreadsheet_id.into(), auth, http }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// 新しいスプレッドシートをログインした人のドライブに作り、「リンクを知っている全員」が編集できるようにする。
    /// メンバーはそのリンクをブラウザで開いて、ログインなしで書き込める
    pub async fn create_shared(auth: Arc<dyn TokenSource>, http: SharedHttp, title: &str) -> Result<Self, Error> {
        let tmp = Self::new(String::new(), auth, http);
        let v = tmp.call(Request::post(BASE), Some(&json!({ "properties": { "title": title, "locale": "ja_JP" } }))).await?;
        let id =
            v["spreadsheetId"].as_str().ok_or_else(|| Error::Api("作ったスプレッドシートの ID が返ってきませんでした".into()))?.to_string();
        let sheets = Self { id, ..tmp };
        sheets
            .call(
                Request::post(format!("{DRIVE_FILES}/{}/permissions", sheets.id)),
                Some(&json!({ "role": "writer", "type": "anyone", "allowFileDiscovery": false })),
            )
            .await?;
        Ok(sheets)
    }

    /// ブラウザで開く URL
    pub fn url(&self) -> String {
        format!("https://docs.google.com/spreadsheets/d/{}/edit", self.id)
    }

    /// 待つ（続けて断られないように、読み直す前に）
    pub(crate) async fn wait(&self, secs: f32) {
        self.http.wait(secs).await;
    }

    async fn call(&self, req: Request, body: Option<&Value>) -> Result<Value, Error> {
        let token = self.auth.token().await?;
        let mut req = req.bearer(&token);
        if let Some(b) = body {
            req = req.json(&b.to_string());
        }
        let resp = self.http.send(req).await.map_err(|e| Error::Http(e.to_string()))?;
        read_response(resp)
    }

    /// スプレッドシートの情報（fields で絞り込み）
    pub async fn get(&self, fields: &str) -> Result<Value, Error> {
        self.call(Request::get(format!("{BASE}/{}?fields={}", self.id, enc_range(fields))), None).await
    }

    /// 範囲のセルの、値以外（書式・メモなど。`fields` はセルの中の項目）。タブごとに、`sheets` の1つの形で返す
    pub async fn cells(&self, ranges: &[String], fields: &str) -> Result<Vec<Value>, Error> {
        if ranges.is_empty() {
            return Ok(Vec::new());
        }
        let q: Vec<String> = ranges.iter().map(|r| format!("ranges={}&", enc_range(r))).collect();
        let fields = enc_range(&format!("sheets(properties(sheetId),data(rowData(values({fields}))))"));
        let mut v = self.call(Request::get(format!("{BASE}/{}?{}fields={fields}", self.id, q.concat())), None).await?;
        Ok(v["sheets"].as_array_mut().map(std::mem::take).unwrap_or_default())
    }

    pub async fn batch_update(&self, requests: Vec<Value>) -> Result<Value, Error> {
        if requests.is_empty() {
            return Ok(Value::Null);
        }
        self.call(Request::post(format!("{BASE}/{}:batchUpdate", self.id)), Some(&json!({ "requests": requests }))).await
    }

    /// いくつかの範囲の値をまとめて（数値や真偽値はそのままの型で）。範囲の順に返す
    pub async fn values_batch(&self, ranges: &[String]) -> Result<Vec<Vec<Vec<Value>>>, Error> {
        self.read_batch(ranges, "UNFORMATTED_VALUE").await
    }

    /// `values_batch` と同じ。ただし式のセルは、計算した値でなく式のまま。計算を待たないので、書いた直後でもすぐ返る
    /// （軽減表を書いた直後に計算した値を読むと、10秒ほど待たされる）
    pub async fn raw_batch(&self, ranges: &[String]) -> Result<Vec<Vec<Vec<Value>>>, Error> {
        self.read_batch(ranges, "FORMULA").await
    }

    async fn read_batch(&self, ranges: &[String], render: &str) -> Result<Vec<Vec<Vec<Value>>>, Error> {
        if ranges.is_empty() {
            return Ok(Vec::new());
        }
        let q: Vec<String> = ranges.iter().map(|r| format!("ranges={}", enc_range(r))).collect();
        let url = format!("{BASE}/{}/values:batchGet?{}&valueRenderOption={render}", self.id, q.join("&"));
        let v = self.call(Request::get(url), None).await?;
        Ok(v["valueRanges"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|vr| {
                vr["values"]
                    .as_array()
                    .map(|rows| rows.iter().map(|r| r.as_array().cloned().unwrap_or_default()).collect())
                    .unwrap_or_default()
            })
            .collect())
    }

    /// タブの表の下に、1行を足す。同時に足されても、どれも残り、だれから見ても同じ順に並ぶ（本物の API で確かめた）
    pub async fn append_row(&self, range: &str, row: &[&str]) -> Result<Value, Error> {
        let url = format!("{BASE}/{}/values/{}:append?valueInputOption=RAW&insertDataOption=INSERT_ROWS", self.id, enc_range(range));
        self.call(Request::post(url), Some(&json!({ "values": [row] }))).await
    }

    /// 範囲に、人がブラウザで打ち込んだのと同じように値を書く（`TRUE` はチェック、`1:23` は時刻になる）。確かめる用
    pub async fn type_values(&self, range: &str, rows: Vec<Vec<String>>) -> Result<Value, Error> {
        let url = format!("{BASE}/{}/values:batchUpdate", self.id);
        self.call(Request::post(url), Some(&json!({ "valueInputOption": "USER_ENTERED", "data": [{ "range": range, "values": rows }] })))
            .await
    }

    /// 範囲の値（数値や真偽値はそのままの型で）
    pub async fn values(&self, range: &str) -> Result<Vec<Vec<Value>>, Error> {
        let url = format!("{BASE}/{}/values/{}?valueRenderOption=UNFORMATTED_VALUE", self.id, enc_range(range));
        let v = self.call(Request::get(url), None).await?;
        Ok(v["values"].as_array().map(|rows| rows.iter().map(|r| r.as_array().cloned().unwrap_or_default()).collect()).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(
            spreadsheet_id("https://docs.google.com/spreadsheets/d/1AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdEf/edit?usp=sharing")
                .as_deref(),
            Some("1AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdEf")
        );
        assert!(spreadsheet_id("hello").is_none());
        assert!(enc_range("'軽減表'!A1:B2").starts_with("%27%E8"));
    }

    #[test]
    fn errors_by_status() {
        let r = |status: u16, body: &str| read_response(Response { status, body: body.as_bytes().to_vec() });
        assert!(r(200, r#"{"a":1}"#).is_ok());
        assert!(matches!(r(401, "{}"), Err(Error::Auth(_))));
        let e = r(403, r#"{"error":{"message":"denied"}}"#).unwrap_err().to_string();
        assert!(e.contains("アクセス権") && e.contains("denied"), "{e}");
    }
}
