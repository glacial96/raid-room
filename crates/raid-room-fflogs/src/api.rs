//! FF Logs V2 (GraphQL) API クライアント。
//!
//! 要求を作って `raid_room_net::Http` で送り、応答を読む（デスクトップでも Web でも同じ処理）。

use base64::Engine;
use raid_room_net::{Request, SharedHttp};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;

const TOKEN_URL: &str = "https://www.fflogs.com/oauth/token";

/// レポートURL（例: https://ja.fflogs.com/reports/ABC123?fight=6）の中身。
#[derive(Debug, Clone, PartialEq)]
pub struct ReportRef {
    /// "ja.fflogs.com" など。API もこのホストに投げる。
    pub host: String,
    pub code: String,
    /// 省略時は最後の撃破（無ければ最後の戦闘）
    pub fight: Option<u32>,
}

impl ReportRef {
    pub fn parse(url: &str) -> Result<Self, Error> {
        let rest = url
            .trim()
            .strip_prefix("https://")
            .or_else(|| url.trim().strip_prefix("http://"))
            .ok_or_else(|| Error::BadUrl(url.into()))?;
        let (host, path) = rest.split_once('/').ok_or_else(|| Error::BadUrl(url.into()))?;
        if !host.ends_with("fflogs.com") {
            return Err(Error::BadUrl(url.into()));
        }
        let path = path.strip_prefix("reports/").ok_or_else(|| Error::BadUrl(url.into()))?;
        let (code, query) = match path.split_once(['?', '#']) {
            Some((c, q)) => (c, q),
            None => (path, ""),
        };
        let code = code.trim_end_matches('/');
        if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::BadUrl(url.into()));
        }
        let fight = query
            .split(['&', '#', '?'])
            .find_map(|kv| kv.strip_prefix("fight="))
            .and_then(|v| v.parse().ok());
        Ok(Self { host: host.into(), code: code.into(), fight })
    }
}

/// 1戦闘ぶんの生データ。
#[derive(Debug, Clone)]
pub struct RawFight {
    pub title: String,
    /// レポートの始まった時刻（UNIX ミリ秒）。どのパッチのログかを決めるのに使う
    pub report_start_ms: f64,
    pub fight_name: String,
    pub start: f64,
    pub end: f64,
    pub phase_transitions: Vec<(u32, f64)>,
    pub phase_names: Vec<(u32, String)>,
    pub friendly_players: Vec<i64>,
    pub actors: Vec<Value>,
    pub abilities: Vec<Value>,
    pub player_casts: Vec<Value>,
    pub enemy_casts: Vec<Value>,
    /// 被弾（受けた人の HP・最大 HP 付き）
    pub damage_taken: Vec<Value>,
    /// バリアの付与（`absorb` がバリアの量、`extraAbilityGameID` が張ったスキル）
    pub barrier_buffs: Vec<Value>,
    /// バリアが攻撃を吸収した記録（`abilityGameID` がバリアの効果、`amount` が吸収した量）。
    /// 付与のときに量が出ないバリア（パンハイマなど）の量を測るのに使う
    pub barrier_absorbs: Vec<Value>,
}

pub struct Client {
    http: SharedHttp,
    token: String,
    /// API の入口。クライアントの権限なら "client"、ログインした人の権限なら "user"（その人の非公開レポートも読める）
    endpoint: &'static str,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

/// 応答の本文を JSON にする（失敗なら状態コードと本文の先頭をエラーに）
fn read_json(resp: raid_room_net::Response) -> Result<Value, Error> {
    if !resp.ok() {
        return Err(Error::Api(format!("{} {}", resp.status, resp.text().chars().take(300).collect::<String>())));
    }
    serde_json::from_slice(&resp.body).map_err(|e| Error::Api(e.to_string()))
}

impl Client {
    /// Client Credentials でアクセストークンを取得する。
    pub async fn connect(http: SharedHttp, client_id: &str, client_secret: &str) -> Result<Self, Error> {
        let basic = base64::engine::general_purpose::STANDARD.encode(format!("{client_id}:{client_secret}"));
        let req = Request::post(TOKEN_URL).header("Authorization", format!("Basic {basic}")).form("grant_type=client_credentials");
        let res = http.send(req).await.map_err(|e| Error::Http(e.to_string()))?;
        if !res.ok() {
            return Err(Error::Auth(format!("{} {}", res.status, res.text())));
        }
        let tok: TokenResponse = serde_json::from_slice(&res.body).map_err(|e| Error::Auth(e.to_string()))?;
        Ok(Self { http, token: tok.access_token, endpoint: "client" })
    }

    /// ログインした人のトークンで使う（`login::UserLogin::access_token`）
    pub fn with_user_token(http: SharedHttp, token: String) -> Self {
        Self { http, token, endpoint: "user" }
    }
}

/// API のエラーを、どうすればいいかが分かる文にする（分からないものはそのまま）
fn explain_errors(errs: &Value) -> String {
    let msgs: Vec<&str> = errs.as_array().into_iter().flatten().filter_map(|e| e["message"].as_str()).collect();
    if msgs.iter().any(|m| m.contains("archived")) {
        return "古いレポートで、FF Logs の保管庫に移されています。FF Logs の有料会員のアカウントで「FF Logs でログイン」していれば読めます".into();
    }
    if msgs.iter().any(|m| m.contains("permission") || m.contains("private")) {
        return "このレポートを読む権限がありません（非公開のレポートは、FF Logs でログインして、読める人のアカウントで取り込んでください）".into();
    }
    if msgs.is_empty() { errs.to_string() } else { msgs.join(" / ") }
}

/// スキルアイコン（FF Logs の画像配信）の画像を取ってくる。保存は呼ぶ側で
pub async fn fetch_icon(http: &SharedHttp, file: &str) -> Result<Vec<u8>, Error> {
    let url = format!("https://assets.rpglogs.com/img/ff/abilities/{file}");
    let res = http.send(Request::get(&url)).await.map_err(|e| Error::Http(e.to_string()))?;
    if !res.ok() {
        return Err(Error::Api(format!("アイコン取得に失敗: {} {url}", res.status)));
    }
    Ok(res.body)
}

impl Client {
    async fn gql(&self, host: &str, query: &str, variables: Value) -> Result<Value, Error> {
        let url = format!("https://{host}/api/v2/{}", self.endpoint);
        let req = Request::post(url).bearer(&self.token).json(&json!({ "query": query, "variables": variables }).to_string());
        let res = self.http.send(req).await.map_err(|e| Error::Http(e.to_string()))?;
        let v = read_json(res)?;
        if let Some(errs) = v.get("errors") {
            return Err(Error::Api(explain_errors(errs)));
        }
        Ok(v["data"]["reportData"]["report"].clone())
    }

    /// 1種類のイベントを、ページをたどって全部取る
    async fn events(&self, r: &ReportRef, fight_id: u64, start: f64, end: f64, data_type: &str, hostility: &str) -> Result<Vec<Value>, Error> {
        self.events_with(r, fight_id, start, end, data_type, hostility, false, None).await
    }

    /// `resources`: 受けた人の HP なども付ける。`filter`: FF Logs の絞り込みの式
    #[allow(clippy::too_many_arguments)]
    async fn events_with(
        &self,
        r: &ReportRef,
        fight_id: u64,
        start: f64,
        end: f64,
        data_type: &str,
        hostility: &str,
        resources: bool,
        filter: Option<&str>,
    ) -> Result<Vec<Value>, Error> {
        let mut out = Vec::new();
        let mut st = Some(start);
        while let Some(s) = st {
            let rep = self
                .gql(
                    &r.host,
                    r#"query($code:String,$f:[Int],$s:Float,$e:Float,$dt:EventDataType,$h:HostilityType,$res:Boolean,$x:String) {
                        reportData { report(code:$code) {
                          events(fightIDs:$f, startTime:$s, endTime:$e, dataType:$dt, hostilityType:$h, includeResources:$res, filterExpression:$x, limit:10000) { data nextPageTimestamp }
                    }}}"#,
                    json!({ "code": r.code, "f": [fight_id], "s": s, "e": end, "dt": data_type, "h": hostility, "res": resources, "x": filter }),
                )
                .await?;
            out.extend(rep["events"]["data"].as_array().cloned().unwrap_or_default());
            st = rep["events"]["nextPageTimestamp"].as_f64();
        }
        Ok(out)
    }

    pub async fn fetch_fight(&self, r: &ReportRef) -> Result<RawFight, Error> {
        let meta = self.gql(
            &r.host,
            r#"query($code:String) { reportData { report(code:$code) {
                title
                startTime
                fights { id name startTime endTime kill encounterID friendlyPlayers phaseTransitions { id startTime } }
                phases { encounterID phases { id name } }
                masterData { actors { id name type subType petOwner } abilities { gameID name type } }
            }}}"#,
            json!({ "code": r.code }),
        ).await?;
        if meta.is_null() {
            return Err(Error::Api("レポートが見つかりません（非公開の可能性があります）".into()));
        }
        let fights = meta["fights"].as_array().cloned().unwrap_or_default();
        let fight = match r.fight {
            Some(id) => fights.iter().find(|f| f["id"].as_u64() == Some(id as u64)),
            None => fights
                .iter()
                .rfind(|f| f["kill"].as_bool() == Some(true))
                .or_else(|| fights.last()),
        }
        .cloned()
        .ok_or_else(|| Error::Api("指定の戦闘が見つかりません".into()))?;
        let fight_id = fight["id"].as_u64().unwrap_or(0);
        let start = fight["startTime"].as_f64().unwrap_or(0.0);
        let end = fight["endTime"].as_f64().unwrap_or(0.0);
        let encounter = fight["encounterID"].as_i64();
        let phase_names = meta["phases"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["encounterID"].as_i64() == encounter)
            .flat_map(|p| p["phases"].as_array().cloned().unwrap_or_default())
            .filter_map(|p| Some((p["id"].as_u64()? as u32, p["name"].as_str()?.to_string())))
            .collect();
        let phase_transitions = fight["phaseTransitions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p["id"].as_u64()? as u32, p["startTime"].as_f64()?)))
            .collect();

        Ok(RawFight {
            title: meta["title"].as_str().unwrap_or_default().to_string(),
            report_start_ms: meta["startTime"].as_f64().unwrap_or(0.0),
            fight_name: fight["name"].as_str().unwrap_or_default().to_string(),
            start,
            end,
            phase_transitions,
            phase_names,
            friendly_players: fight["friendlyPlayers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_i64())
                .collect(),
            actors: meta["masterData"]["actors"].as_array().cloned().unwrap_or_default(),
            abilities: meta["masterData"]["abilities"].as_array().cloned().unwrap_or_default(),
            player_casts: self.events(r, fight_id, start, end, "Casts", "Friendlies").await?,
            enemy_casts: self.events(r, fight_id, start, end, "Casts", "Enemies").await?,
            damage_taken: self.events_with(r, fight_id, start, end, "DamageTaken", "Friendlies", true, None).await?,
            barrier_buffs: self
                .events_with(r, fight_id, start, end, "Buffs", "Friendlies", false, Some(r#"type in ("applybuff", "refreshbuff")"#))
                .await?,
            barrier_absorbs: self.events_with(r, fight_id, start, end, "Healing", "Friendlies", false, Some(r#"type = "absorbed""#)).await?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_errors_are_explained() {
        let archived = json!([{ "message": "This report has been archived. Subscribing users can access the report content via the /user API endpoint." }]);
        assert!(explain_errors(&archived).contains("保管庫"));
        assert_eq!(explain_errors(&json!([{ "message": "Something else" }])), "Something else");
    }

    #[test]
    fn parse_urls() {
        let r = ReportRef::parse("https://ja.fflogs.com/reports/AbCd1234EfGh5678?fight=6").unwrap();
        assert_eq!(r, ReportRef { host: "ja.fflogs.com".into(), code: "AbCd1234EfGh5678".into(), fight: Some(6) });
        let r = ReportRef::parse("https://www.fflogs.com/reports/abc#fight=last&type=damage-done").unwrap();
        assert_eq!(r.fight, None);
        let r = ReportRef::parse("https://www.fflogs.com/reports/abc?type=x&fight=12").unwrap();
        assert_eq!(r.fight, Some(12));
        assert!(ReportRef::parse("https://example.com/reports/abc").is_err());
    }
}
