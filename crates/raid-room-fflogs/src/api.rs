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
        let rest =
            url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("http://")).ok_or_else(|| Error::BadUrl(url.into()))?;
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
        let fight = query.split(['&', '#', '?']).find_map(|kv| kv.strip_prefix("fight=")).and_then(|v| v.parse().ok());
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
    /// 倒れた記録
    pub deaths: Vec<Value>,
}

/// レポートの見出し（戦闘の一覧・名前の表）
struct Meta(Value);

impl Meta {
    fn fights(&self) -> &[Value] {
        self.0["fights"].as_array().map_or(&[], Vec::as_slice)
    }

    /// URL が指す戦闘。指定がなければ最後の撃破、それもなければ最後の戦闘
    fn chosen(&self, r: &ReportRef) -> Result<&Value, Error> {
        let fights = self.fights();
        match r.fight {
            Some(id) => fights.iter().find(|f| f["id"].as_u64() == Some(id as u64)),
            None => fights.iter().rfind(|f| f["kill"].as_bool() == Some(true)).or_else(|| fights.last()),
        }
        .ok_or_else(|| Error::Api("指定の戦闘が見つかりません".into()))
    }

    /// イベントをまだ入れていない1戦闘
    fn raw(&self, fight: &Value) -> RawFight {
        let encounter = fight["encounterID"].as_i64();
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        RawFight {
            title: self.0["title"].as_str().unwrap_or_default().to_string(),
            report_start_ms: self.0["startTime"].as_f64().unwrap_or(0.0),
            fight_name: fight["name"].as_str().unwrap_or_default().to_string(),
            start: fight["startTime"].as_f64().unwrap_or(0.0),
            end: fight["endTime"].as_f64().unwrap_or(0.0),
            phase_transitions: list(&fight["phaseTransitions"])
                .iter()
                .filter_map(|p| Some((p["id"].as_u64()? as u32, p["startTime"].as_f64()?)))
                .collect(),
            phase_names: list(&self.0["phases"])
                .iter()
                .filter(|p| p["encounterID"].as_i64() == encounter)
                .flat_map(|p| list(&p["phases"]))
                .filter_map(|p| Some((p["id"].as_u64()? as u32, p["name"].as_str()?.to_string())))
                .collect(),
            friendly_players: list(&fight["friendlyPlayers"]).iter().filter_map(|v| v.as_i64()).collect(),
            actors: list(&self.0["masterData"]["actors"]),
            abilities: list(&self.0["masterData"]["abilities"]),
            player_casts: Vec::new(),
            enemy_casts: Vec::new(),
            damage_taken: Vec::new(),
            barrier_buffs: Vec::new(),
            barrier_absorbs: Vec::new(),
            deaths: Vec::new(),
        }
    }
}

/// まとめて照合するときに、短すぎる戦闘（すぐやり直したもの）を外す長さ（ミリ秒）
const MIN_PULL_MS: f64 = 30_000.0;

/// `chosen` と同じボス・同じ難度の戦闘（短すぎるものは除く）
fn same_boss<'a>(fights: &'a [Value], chosen: &Value) -> Vec<&'a Value> {
    fights
        .iter()
        .filter(|f| f["encounterID"] == chosen["encounterID"] && f["difficulty"] == chosen["difficulty"])
        .filter(|f| f["endTime"].as_f64().unwrap_or(0.0) - f["startTime"].as_f64().unwrap_or(0.0) >= MIN_PULL_MS)
        .collect()
}

/// いちばん多く挑んだボスの戦闘（同じ回数なら、あとに出てくる方）
fn most_tried(fights: &[Value]) -> Vec<&Value> {
    fights
        .iter()
        .filter(|f| f["encounterID"].as_i64().unwrap_or(0) != 0)
        .map(|f| same_boss(fights, f))
        .max_by_key(Vec::len)
        .unwrap_or_default()
}

/// これより短い戦闘は、すぐやり直したものとして「直前の回」にしない（ミリ秒）
const MIN_LATEST_MS: f64 = 10_000.0;

/// ログがすべて上がった、ボスとの戦闘（戦っている最中のものを除く）
fn finished(fights: &[Value]) -> impl DoubleEndedIterator<Item = &Value> {
    fights
        .iter()
        .filter(|f| f["encounterID"].as_i64().unwrap_or(0) != 0 && f["inProgress"].as_bool() != Some(true))
        .filter(|f| f["endTime"].as_f64().unwrap_or(0.0) - f["startTime"].as_f64().unwrap_or(0.0) >= MIN_LATEST_MS)
}

/// 直前の回の見出し
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LatestInfo {
    /// 戦闘の番号（URL の `fight`）
    pub fight: u64,
    /// 同じボス・同じ難度の何回目か
    pub number: usize,
    pub kill: bool,
    /// 残りの割合（%）。撃破なら 0 に近い
    pub remaining: Option<f32>,
}

fn latest_info(fights: &[Value]) -> Option<LatestInfo> {
    let f = finished(fights).next_back()?;
    let same = |o: &&Value| o["encounterID"] == f["encounterID"] && o["difficulty"] == f["difficulty"];
    Some(LatestInfo {
        fight: f["id"].as_u64()?,
        number: finished(fights).filter(same).count(),
        kill: f["kill"].as_bool() == Some(true),
        remaining: f["fightPercentage"].as_f64().map(|v| v as f32),
    })
}

/// 直前の回を確かめた結果
pub enum Latest<T> {
    /// 終わった戦闘がまだない
    None,
    /// もう取った回のまま
    Same,
    New(T),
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
    async fn events(
        &self,
        r: &ReportRef,
        fights: &[u64],
        start: f64,
        end: f64,
        data_type: &str,
        hostility: &str,
    ) -> Result<Vec<Value>, Error> {
        self.events_with(r, fights, start, end, data_type, hostility, false, None).await
    }

    /// `resources`: 受けた人の HP なども付ける。`filter`: FF Logs の絞り込みの式
    #[allow(clippy::too_many_arguments)]
    async fn events_with(
        &self,
        r: &ReportRef,
        fights: &[u64],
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
                    json!({ "code": r.code, "f": fights, "s": s, "e": end, "dt": data_type, "h": hostility, "res": resources, "x": filter }),
                )
                .await?;
            out.extend(rep["events"]["data"].as_array().cloned().unwrap_or_default());
            st = rep["events"]["nextPageTimestamp"].as_f64();
        }
        Ok(out)
    }

    pub async fn fetch_fight(&self, r: &ReportRef) -> Result<RawFight, Error> {
        let meta = self.fetch_meta(r).await?;
        let fight = meta.chosen(r)?;
        let ids = [fight["id"].as_u64().unwrap_or(0)];
        let mut raw = meta.raw(fight);
        let (start, end) = (raw.start, raw.end);
        raw.player_casts = self.events(r, &ids, start, end, "Casts", "Friendlies").await?;
        raw.enemy_casts = self.events(r, &ids, start, end, "Casts", "Enemies").await?;
        raw.damage_taken = self.events_with(r, &ids, start, end, "DamageTaken", "Friendlies", true, None).await?;
        raw.barrier_buffs =
            self.events_with(r, &ids, start, end, "Buffs", "Friendlies", false, Some(r#"type in ("applybuff", "refreshbuff")"#)).await?;
        raw.barrier_absorbs = self.events_with(r, &ids, start, end, "Healing", "Friendlies", false, Some(r#"type = "absorbed""#)).await?;
        raw.deaths = self.events(r, &ids, start, end, "Deaths", "Friendlies").await?;
        Ok(raw)
    }

    /// URL が指す戦闘と同じボスの、レポートの中の全部の戦闘。照合に要るもの（使用・被弾・倒れた記録）だけを、まとめて取る
    pub async fn fetch_pulls(&self, r: &ReportRef) -> Result<Vec<RawFight>, Error> {
        let meta = self.fetch_meta(r).await?;
        // 戦闘の指定がなければ、いちばん多く挑んだボス（最後に倒したボスだと、練習したいボスと違うことがある）
        let fights = match r.fight {
            Some(_) => same_boss(meta.fights(), meta.chosen(r)?),
            None => most_tried(meta.fights()),
        };
        if fights.is_empty() {
            return Err(Error::Api("30秒以上の戦闘がありません".into()));
        }
        let ids: Vec<u64> = fights.iter().filter_map(|f| f["id"].as_u64()).collect();
        let mut raws: Vec<RawFight> = fights.iter().map(|f| meta.raw(f)).collect();
        let start = raws.iter().map(|r| r.start).fold(f64::INFINITY, f64::min);
        let end = raws.iter().map(|r| r.end).fold(0.0, f64::max);
        let casts = self.events(r, &ids, start, end, "Casts", "Friendlies").await?;
        let damage = self.events(r, &ids, start, end, "DamageTaken", "Friendlies").await?;
        let deaths = self.events(r, &ids, start, end, "Deaths", "Friendlies").await?;
        for (raw, id) in raws.iter_mut().zip(&ids) {
            let of = |all: &[Value]| all.iter().filter(|e| e["fight"].as_u64() == Some(*id)).cloned().collect();
            raw.player_casts = of(&casts);
            raw.damage_taken = of(&damage);
            raw.deaths = of(&deaths);
        }
        Ok(raws)
    }

    /// レポートの中で、いちばん新しい終わった戦闘。`known` と同じなら中身は取らない（繰り返し確かめるので、軽い問い合わせを先にする）
    pub async fn fetch_latest(&self, r: &ReportRef, known: Option<u64>) -> Result<Latest<(LatestInfo, RawFight)>, Error> {
        let rep = self
            .gql(
                &r.host,
                r#"query($code:String) { reportData { report(code:$code) {
                    fights { id startTime endTime kill encounterID difficulty inProgress fightPercentage }
                }}}"#,
                json!({ "code": r.code }),
            )
            .await?;
        if rep.is_null() {
            return Err(Error::Api("レポートが見つかりません（非公開の可能性があります）".into()));
        }
        let Some(info) = latest_info(rep["fights"].as_array().map_or(&[], Vec::as_slice)) else { return Ok(Latest::None) };
        if known == Some(info.fight) {
            return Ok(Latest::Same);
        }
        let meta = self.fetch_meta(r).await?;
        let fight = meta
            .fights()
            .iter()
            .find(|f| f["id"].as_u64() == Some(info.fight))
            .ok_or_else(|| Error::Api("指定の戦闘が見つかりません".into()))?;
        let mut raw = meta.raw(fight);
        let (ids, start, end) = ([info.fight], raw.start, raw.end);
        raw.player_casts = self.events(r, &ids, start, end, "Casts", "Friendlies").await?;
        raw.damage_taken = self.events(r, &ids, start, end, "DamageTaken", "Friendlies").await?;
        raw.deaths = self.events(r, &ids, start, end, "Deaths", "Friendlies").await?;
        Ok(Latest::New((info, raw)))
    }

    async fn fetch_meta(&self, r: &ReportRef) -> Result<Meta, Error> {
        let meta = self
            .gql(
                &r.host,
                r#"query($code:String) { reportData { report(code:$code) {
                title
                startTime
                fights { id name startTime endTime kill encounterID difficulty friendlyPlayers phaseTransitions { id startTime } }
                phases { encounterID phases { id name } }
                masterData { actors { id name type subType petOwner } abilities { gameID name type } }
            }}}"#,
                json!({ "code": r.code }),
            )
            .await?;
        if meta.is_null() {
            return Err(Error::Api("レポートが見つかりません（非公開の可能性があります）".into()));
        }
        Ok(Meta(meta))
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
    fn pulls_are_the_same_boss_and_not_too_short() {
        let f = |id: u64, boss: i64, diff: i64, secs: i64| json!({ "id": id, "encounterID": boss, "difficulty": diff, "startTime": 0, "endTime": secs * 1000 });
        let fights = [f(1, 5, 101, 90), f(2, 5, 101, 12), f(3, 5, 100, 90), f(4, 0, 101, 90), f(5, 5, 101, 300)];
        let ids: Vec<_> = same_boss(&fights, &fights[4]).iter().map(|f| f["id"].as_u64().unwrap()).collect();
        assert_eq!(ids, vec![1, 5]);
        // 指定がなければ、いちばん多く挑んだボス（ボスでない敵は数えない）
        assert_eq!(most_tried(&fights).len(), 2);
        assert!(most_tried(&fights[3..4]).is_empty());
    }

    #[test]
    fn latest_skips_fights_still_going_and_quick_resets() {
        let f = |id: u64, boss: i64, secs: i64, going: bool| json!({ "id": id, "encounterID": boss, "difficulty": 101, "startTime": 0, "endTime": secs * 1000, "inProgress": going, "kill": false, "fightPercentage": 42.5 });
        let fights = [f(1, 5, 90, false), f(2, 6, 90, false), f(3, 5, 95, false), f(4, 5, 4, false), f(5, 0, 60, false), f(6, 5, 60, true)];
        assert_eq!(latest_info(&fights), Some(LatestInfo { fight: 3, number: 2, kill: false, remaining: Some(42.5) }));
        assert_eq!(latest_info(&fights[5..]), None, "戦っている最中のものしかない");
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
