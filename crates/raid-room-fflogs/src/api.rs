//! FF Logs V2 (GraphQL) API クライアント。
//!
//! 要求を作って `raid_room_net::Http` で送り、応答を読む（デスクトップでも Web でも同じ処理）。

use base64::Engine;
use raid_room_net::{Request, SharedHttp};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;

const TOKEN_URL: &str = "https://www.fflogs.com/oauth/token";

/// API の送り先。返ってくる技やスキルの名前の言語は、送り先のホストで決まる（www なら英語）。
/// スキルは日本語の名前で照合するので、貼られた URL がどの言語のものでも、いつも日本語のホストに送る
const API_HOST: &str = "ja.fflogs.com";

/// レポートURL（例: https://ja.fflogs.com/reports/ABC123?fight=6）の中身。
#[derive(Debug, Clone, PartialEq)]
pub struct ReportRef {
    /// 貼られた URL のホスト（"www.fflogs.com" など）。API の送り先には使わない（`API_HOST`）
    pub host: String,
    pub code: String,
    /// 戦闘の番号。URL になければ None（どれのことか分からないので、選んでもらう）
    pub fight: Option<u64>,
}

impl ReportRef {
    /// この戦闘を指す URL
    pub fn url(&self) -> String {
        let fight = self.fight.map(|n| format!("?fight={n}")).unwrap_or_default();
        format!("https://{}/reports/{}{fight}", self.host, self.code)
    }

    pub fn parse(url: &str) -> Result<Self, Error> {
        let rest =
            url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("http://")).ok_or_else(|| Error::BadUrl(url.into()))?;
        let (host, path) = rest.split_once('/').ok_or_else(|| Error::BadUrl(url.into()))?;
        // FF Logs のほかの URL は受け付けない
        let plain = host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
        if !plain || !(host == "fflogs.com" || host.ends_with(".fflogs.com")) {
            return Err(Error::BadUrl(url.into()));
        }
        let path = path.strip_prefix("reports/").ok_or_else(|| Error::BadUrl(url.into()))?;
        let (code, query) = match path.split_once(['?', '#']) {
            Some((c, q)) => (c, q),
            None => (path, ""),
        };
        let code = code.trim_end_matches('/');
        // 名前を伏せたレポートは、番号の前に「a:」が付く
        let bare = code.strip_prefix("a:").unwrap_or(code);
        if bare.is_empty() || !bare.chars().all(|c| c.is_ascii_alphanumeric()) {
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

    /// URL が指す戦闘。番号がない・その番号の戦闘がないなら None
    fn chosen(&self, r: &ReportRef) -> Option<&Value> {
        self.fights().iter().find(|f| f["id"].as_u64().is_some() && f["id"].as_u64() == r.fight)
    }

    /// 選べる戦闘（新しい順）と、出す戦闘。`r.fight` か、なければいちばん新しいもの。
    /// 戦っている最中のものは、途中までしか読めないので選ばない
    fn listed(&self, r: &ReportRef) -> (Vec<Fight>, Option<u64>) {
        let mut fights = finished_fights(&self.0);
        let chosen = self.chosen(r).filter(|f| f["inProgress"].as_bool() != Some(true)).and_then(|f| fight_of(&self.0, f));
        let id = chosen.as_ref().or(fights.first()).map(|f| f.id);
        // 一覧に出さない戦闘（ボスでない敵など）でも、URL が指していれば出す
        if let Some(f) = chosen.filter(|f| !fights.iter().any(|o| o.id == f.id)) {
            fights.push(f);
            fights.sort_by_key(|f| std::cmp::Reverse(f.id));
        }
        (fights, id)
    }

    /// どの戦闘のことかを選んでもらうための一覧
    fn choices(&self, r: &ReportRef) -> Result<Choices, Error> {
        // 同じボスをまとめる（最後に挑んだボスから。中は新しい順）
        let mut groups: Vec<Vec<&Value>> = Vec::new();
        for f in finished(self.fights()).rev() {
            match groups.iter_mut().find(|g| is_same_boss(g[0], f)) {
                Some(g) => g.push(f),
                None => groups.push(vec![f]),
            }
        }
        let bosses: Vec<BossFights> = groups
            .into_iter()
            .map(|g| BossFights {
                name: boss_name(&self.0, g[0]),
                pulls: same_boss(self.fights(), g[0]).len(),
                fights: g.into_iter().filter_map(|f| fight_of(&self.0, f)).collect(),
            })
            .collect();
        if bosses.is_empty() {
            return Err(Error::Api("このレポートには、終わったボスとの戦闘がありません".into()));
        }
        Ok(Choices { report: r.clone(), bosses })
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

/// `chosen` と同じボス・同じ難度の、終わった戦闘（短すぎるものは除く）
fn same_boss<'a>(fights: &'a [Value], chosen: &Value) -> Vec<&'a Value> {
    finished(fights)
        .filter(|f| is_same_boss(f, chosen))
        .filter(|f| f["endTime"].as_f64().unwrap_or(0.0) - f["startTime"].as_f64().unwrap_or(0.0) >= MIN_PULL_MS)
        .collect()
}

/// 同じボス・同じ難度か（前半と後半で名前が同じボスも、番号は違う）
fn is_same_boss(a: &Value, b: &Value) -> bool {
    a["encounterID"] == b["encounterID"] && a["difficulty"] == b["difficulty"]
}

/// 番号のない URL で、レポートのボスが1種類だけなら、その戦闘。何種類もあれば None（どれのことか分からない）
fn only_boss(fights: &[Value]) -> Option<Vec<&Value>> {
    let mut bosses = fights.iter().filter(|f| f["encounterID"].as_i64().unwrap_or(0) != 0);
    let first = bosses.next()?;
    bosses.all(|f| is_same_boss(f, first)).then(|| same_boss(fights, first))
}

/// ボスの名前。前半・後半と難度は、戦闘の名前では分からないので、レポートのコンテンツの一覧から付ける
fn boss_name(report: &Value, f: &Value) -> String {
    let named = |list: &Value, id: &Value| list.as_array()?.iter().find(|e| e["id"] == *id)?["name"].as_str().map(str::to_string);
    let zone = &report["zone"];
    match named(&zone["encounters"], &f["encounterID"]) {
        Some(name) => match named(&zone["difficulties"], &f["difficulty"]) {
            Some(d) if zone["difficulties"].as_array().is_some_and(|d| d.len() > 1) => format!("{name}（{d}）"),
            _ => name,
        },
        None => crate::convert::clean_fight_name(f["name"].as_str().unwrap_or_default()),
    }
}

/// これより短い戦闘は、すぐやり直したものとして最新の回や戦闘の一覧に出さない（ミリ秒）
const MIN_LATEST_MS: f64 = 10_000.0;

/// ログがすべて上がった、ボスとの戦闘（戦っている最中のものを除く）
fn finished(fights: &[Value]) -> impl DoubleEndedIterator<Item = &Value> {
    fights
        .iter()
        .filter(|f| f["encounterID"].as_i64().unwrap_or(0) != 0 && f["inProgress"].as_bool() != Some(true))
        .filter(|f| f["endTime"].as_f64().unwrap_or(0.0) - f["startTime"].as_f64().unwrap_or(0.0) >= MIN_LATEST_MS)
}

/// 1つの戦闘の見出し
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fight {
    /// 戦闘の番号（URL の `fight`）
    pub id: u64,
    /// ボスの名前
    pub boss: String,
    /// 同じボス・同じ難度の何回目か
    pub number: usize,
    /// 戦闘の長さ（秒）
    pub secs: f32,
    pub kill: bool,
    /// 残りの割合（%）。撃破なら 0 に近い
    pub remaining: Option<f32>,
}

impl RawFight {
    /// 戦闘の長さ（秒）
    pub fn secs(&self) -> f32 {
        ((self.end - self.start) / 1000.0) as f32
    }
}

impl Fight {
    /// 「ボスの名前　3回目　5:20　残り 41.0%」
    pub fn label(&self) -> String {
        format!("{}　{}", self.boss, self.short_label())
    }

    /// ボスの名前を除いた見出し
    pub fn short_label(&self) -> String {
        format!("{}回目　{}　{}", self.number, raid_room_core::format_time(self.secs), self.result())
    }

    /// 「撃破」「残り 41.0%」
    pub fn result(&self) -> String {
        match (self.kill, self.remaining) {
            (true, _) => "撃破".to_string(),
            (false, Some(r)) => format!("残り {r:.1}%"),
            (false, None) => "ワイプ".to_string(),
        }
    }
}

/// `f` の見出し（`report` は、全部の戦闘とコンテンツの一覧の入ったレポート）
fn fight_of(report: &Value, f: &Value) -> Option<Fight> {
    let fights = report["fights"].as_array().map_or(&[][..], Vec::as_slice);
    let id = f["id"].as_u64()?;
    let same = |o: &&Value| is_same_boss(o, f) && o["id"].as_u64() < Some(id);
    Some(Fight {
        id,
        boss: boss_name(report, f),
        number: finished(fights).filter(same).count() + 1,
        secs: ((f["endTime"].as_f64().unwrap_or(0.0) - f["startTime"].as_f64().unwrap_or(0.0)) / 1000.0) as f32,
        kill: f["kill"].as_bool() == Some(true),
        remaining: f["fightPercentage"].as_f64().map(|v| v as f32),
    })
}

/// 終わったボスとの戦闘の見出し（新しい順）
fn finished_fights(report: &Value) -> Vec<Fight> {
    let fights = report["fights"].as_array().map_or(&[][..], Vec::as_slice);
    finished(fights).rev().filter_map(|f| fight_of(report, f)).collect()
}

/// どの戦闘のことか分からないときに、選んでもらう一覧（最後に挑んだボスから）
#[derive(Debug, Clone, PartialEq)]
pub struct Choices {
    /// URL が指していたもの。`fight` があれば、その番号の戦闘がなかった
    pub report: ReportRef,
    /// 1つ以上ある
    pub bosses: Vec<BossFights>,
}

/// レポートの中の、同じボス・同じ難度の戦闘
#[derive(Debug, Clone, PartialEq)]
pub struct BossFights {
    /// ボスの名前（違うボスでも同じ名前のことがある。1回ごとの戦闘の名前は、同じボスでも違うことがある）
    pub name: String,
    /// まとめて照合で読む戦闘の数（短すぎるものは除く）
    pub pulls: usize,
    /// 新しい順。1つ以上ある
    pub fights: Vec<Fight>,
}

/// URL から読んだ結果
#[derive(Debug, Clone)]
pub enum Fetched<T> {
    Done(T),
    /// URL だけでは、どの戦闘か決められなかった（勝手に決めると、関係のない戦闘を読んでしまう）
    Choose(Choices),
}

impl<T> Fetched<T> {
    /// 選んでもらえない場面（コマンド）では、番号の一覧をエラーにする
    pub fn done(self) -> Result<T, Error> {
        match self {
            Fetched::Done(v) => Ok(v),
            Fetched::Choose(c) => {
                let list: Vec<String> =
                    c.bosses.iter().flat_map(|b| &b.fights).map(|f| format!("  fight={} {} {}回目", f.id, f.boss, f.number)).collect();
                Err(Error::Api(format!("URL に戦闘の番号（?fight=N）を付けてください\n{}", list.join("\n"))))
            }
        }
    }
}

/// レポートの戦闘の一覧と、そのうちの1つ
#[derive(Debug, Clone, Default)]
pub struct Listed<T> {
    /// 終わったボスとの戦闘（新しい順）
    pub fights: Vec<Fight>,
    /// 出す戦闘の番号。終わった戦闘がまだなければ None
    pub picked: Option<u64>,
    /// その中身。もう読んだものなら None
    pub log: Option<T>,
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
    if resp.status == 429 {
        return Err(Error::Limit);
    }
    if resp.status == 401 {
        return Err(Error::Auth(crate::LOGIN_EXPIRED.into()));
    }
    if !resp.ok() {
        // HTML のページは、使う人には読めないので出さない
        let body = resp.text();
        let body = if body.trim_start().starts_with('<') { "" } else { &body };
        return Err(Error::Api(format!("{} {}", resp.status, body.chars().take(300).collect::<String>()).trim_end().into()));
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
            return Err(Error::Auth(format!(
                "FF Logs の認証に失敗しました（Client ID / Secret を確認してください）: {} {}",
                res.status,
                res.text()
            )));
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
        return "古いレポートで、FF Logs の保管庫に移されています。読めるのは、FF Logs の有料会員のアカウントでログインしているときだけです".into();
    }
    if msgs.iter().any(|m| m.contains("permission") || m.contains("private")) {
        return "非公開（Private）のレポートで、ログインしている FF Logs のアカウントでは見られません。見られるアカウントでログインし直すか、持ち主に Unlisted にしてもらってください".into();
    }
    if msgs.iter().any(|m| m.contains("does not exist")) {
        return "そのレポートはありません。URL が途中で切れていないか確かめてください".into();
    }
    if msgs.is_empty() { errs.to_string() } else { msgs.join(" / ") }
}

/// アイコンの画像の場所。ジョブとロール（062 で始まる）は FF Logs の画像配信にないので、XIVAPI から
fn icon_url(file: &str) -> String {
    match file.strip_suffix(".png").and_then(|f| f.split_once('-')) {
        Some((dir @ "062000", image)) => format!("https://xivapi.com/i/{dir}/{image}_hr1.png"),
        _ => format!("https://assets.rpglogs.com/img/ff/abilities/{file}"),
    }
}

/// アイコンの画像を取ってくる。保存は呼ぶ側で
pub async fn fetch_icon(http: &SharedHttp, file: &str) -> Result<Vec<u8>, Error> {
    let url = icon_url(file);
    let res = http.send(Request::get(&url)).await.map_err(|e| Error::Http(e.to_string()))?;
    if !res.ok() {
        return Err(Error::Api(format!("アイコン取得に失敗: {} {url}", res.status)));
    }
    Ok(res.body)
}

impl Client {
    async fn gql(&self, query: &str, variables: Value) -> Result<Value, Error> {
        let url = format!("https://{API_HOST}/api/v2/{}", self.endpoint);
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

    pub async fn fetch_fight(&self, r: &ReportRef) -> Result<Fetched<(Fight, RawFight)>, Error> {
        let meta = self.fetch_meta(r).await?;
        let Some((fight, info)) = meta.chosen(r).and_then(|f| Some((f, fight_of(&meta.0, f)?))) else {
            return meta.choices(r).map(Fetched::Choose);
        };
        Ok(Fetched::Done((info, self.fetch_raw(r, &meta, fight).await?)))
    }

    /// 1つの戦闘のイベントを全部取る
    async fn fetch_raw(&self, r: &ReportRef, meta: &Meta, fight: &Value) -> Result<RawFight, Error> {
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

    /// URL が指す戦闘と同じボスの、レポートの中の全部の戦闘と、ボスの名前。照合に要るもの（使用・被弾・ボスの詠唱・倒れた記録）だけを、まとめて取る
    pub async fn fetch_pulls(&self, r: &ReportRef) -> Result<Fetched<(String, Vec<RawFight>)>, Error> {
        let meta = self.fetch_meta(r).await?;
        // 番号がなくても、ボスが1種類だけなら聞かない
        let chosen = meta.chosen(r);
        let same = chosen.map(|f| same_boss(meta.fights(), f)).or_else(|| only_boss(meta.fights()).filter(|_| r.fight.is_none()));
        let too_short = || Error::Api("30秒以上の戦闘がありません".into());
        let Some(fights) = same else {
            let mut choices = meta.choices(r)?;
            choices.bosses.retain(|b| b.pulls > 0);
            return if choices.bosses.is_empty() { Err(too_short()) } else { Ok(Fetched::Choose(choices)) };
        };
        if fights.is_empty() {
            return Err(too_short());
        }
        let boss = boss_name(&meta.0, fights[0]);
        let ids: Vec<u64> = fights.iter().filter_map(|f| f["id"].as_u64()).collect();
        let mut raws: Vec<RawFight> = fights.iter().map(|f| meta.raw(f)).collect();
        let start = raws.iter().map(|r| r.start).fold(f64::INFINITY, f64::min);
        let end = raws.iter().map(|r| r.end).fold(0.0, f64::max);
        let casts = self.events(r, &ids, start, end, "Casts", "Friendlies").await?;
        let enemy_casts = self.events(r, &ids, start, end, "Casts", "Enemies").await?;
        let damage = self.events(r, &ids, start, end, "DamageTaken", "Friendlies").await?;
        let deaths = self.events(r, &ids, start, end, "Deaths", "Friendlies").await?;
        for (raw, id) in raws.iter_mut().zip(&ids) {
            let of = |all: &[Value]| all.iter().filter(|e| e["fight"].as_u64() == Some(*id)).cloned().collect();
            raw.player_casts = of(&casts);
            raw.enemy_casts = of(&enemy_casts);
            raw.damage_taken = of(&damage);
            raw.deaths = of(&deaths);
        }
        Ok(Fetched::Done((boss, raws)))
    }

    /// `r.fight` の戦闘か、なければレポートの中でいちばん新しい終わった戦闘と、選べる戦闘の一覧（新しい順）。
    /// いちばん新しい戦闘が `known`（もう読んだもの）にあれば、中身は取らない（先に一覧だけを問い合わせる）
    pub async fn fetch_listed(&self, r: &ReportRef, known: &[u64]) -> Result<Listed<RawFight>, Error> {
        if r.fight.is_none() {
            let list = self
                .gql(
                    r#"query($code:String) { reportData { report(code:$code) {
                    fights { id name startTime endTime kill encounterID difficulty inProgress fightPercentage }
                    zone { difficulties { id name } encounters { id name } }
                }}}"#,
                    json!({ "code": r.code }),
                )
                .await?;
            if list.is_null() {
                return Err(Error::Api("レポートが見つかりません（非公開の可能性があります）".into()));
            }
            let fights = finished_fights(&list);
            let picked = fights.first().map(|f| f.id);
            if picked.is_none_or(|id| known.contains(&id)) {
                return Ok(Listed { fights, picked, log: None });
            }
        }
        let meta = self.fetch_meta(r).await?;
        let (fights, id) = meta.listed(r);
        let Some(fight) = meta.fights().iter().find(|f| f["id"].as_u64().is_some() && f["id"].as_u64() == id) else {
            return Ok(Listed { fights, picked: None, log: None });
        };
        let log = self.fetch_raw(r, &meta, fight).await?;
        Ok(Listed { fights, picked: id, log: Some(log) })
    }

    async fn fetch_meta(&self, r: &ReportRef) -> Result<Meta, Error> {
        let meta = self
            .gql(
                r#"query($code:String) { reportData { report(code:$code) {
                title
                startTime
                zone { difficulties { id name } encounters { id name } }
                fights { id name startTime endTime kill encounterID difficulty inProgress fightPercentage friendlyPlayers phaseTransitions { id startTime } }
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
        let private = json!([{ "message": "You do not have permission to view this report." }]);
        assert!(explain_errors(&private).contains("Unlisted") && explain_errors(&private).contains("ログイン"));
        let expired = raid_room_net::Response { status: 401, body: Vec::new() };
        assert!(matches!(read_json(expired), Err(Error::Auth(_))), "ログインし直すと直る");
        assert_eq!(explain_errors(&json!([{ "message": "Something else" }])), "Something else");
        let limited = raid_room_net::Response { status: 429, body: b"Too Many Requests".to_vec() };
        assert!(matches!(read_json(limited), Err(Error::Limit)), "上限のときは、いつ戻るかを出す");
    }

    #[test]
    fn pulls_are_the_same_boss_and_not_too_short() {
        let f = |id: u64, boss: i64, diff: i64, secs: i64| json!({ "id": id, "encounterID": boss, "difficulty": diff, "startTime": 0, "endTime": secs * 1000 });
        let fights = [f(1, 5, 101, 90), f(2, 5, 101, 12), f(3, 5, 100, 90), f(4, 0, 101, 90), f(5, 5, 101, 300)];
        let ids: Vec<_> = same_boss(&fights, &fights[4]).iter().map(|f| f["id"].as_u64().unwrap()).collect();
        assert_eq!(ids, vec![1, 5]);
        // 番号のない URL でも、ボスが1種類だけなら決められる
        assert!(only_boss(&fights).is_none());
        assert_eq!(only_boss(&fights[3..]).unwrap().len(), 1, "ボスでない敵は数えない");
    }

    #[test]
    fn latest_skips_fights_still_going_and_quick_resets() {
        let f = |id: u64, boss: i64, secs: i64, going: bool| json!({ "id": id, "name": "ボス", "encounterID": boss, "difficulty": 101, "startTime": 0, "endTime": secs * 1000, "inProgress": going, "kill": false, "fightPercentage": 42.5 });
        let fights = [f(1, 5, 90, false), f(2, 6, 90, false), f(3, 5, 95, false), f(4, 5, 4, false), f(5, 0, 60, false), f(6, 5, 60, true)];
        let latest = Fight { id: 3, boss: "ボス".into(), number: 2, secs: 95.0, kill: false, remaining: Some(42.5) };
        let listed = finished_fights(&json!({ "fights": fights }));
        assert_eq!(listed.first(), Some(&latest));
        assert_eq!(listed.iter().map(|f| f.id).collect::<Vec<_>>(), vec![3, 2, 1], "新しい順。すぐやり直したもの・ボスでない敵は出さない");
        assert!(finished_fights(&json!({ "fights": fights[5..] })).is_empty(), "戦っている最中のものしかない");
        let picked =
            |fight| Meta(json!({ "fights": fights })).listed(&ReportRef { host: "ja.fflogs.com".into(), code: "abc".into(), fight }).1;
        assert_eq!((picked(Some(1)), picked(Some(4)), picked(None)), (Some(1), Some(4), Some(3)));
        assert_eq!(picked(Some(6)), Some(3), "URL が指していても、戦っている最中のものは途中までなので読まない");
    }

    #[test]
    fn halves_of_a_boss_have_different_names() {
        let zone = json!({ "difficulties": [{ "id": 101, "name": "零式" }, { "id": 100, "name": "ノーマル" }], "encounters": [{ "id": 5, "name": "ボス 前半" }, { "id": 6, "name": "ボス 後半" }] });
        let f = |boss: i64| json!({ "id": 1, "name": "ボス", "encounterID": boss, "difficulty": 101 });
        let name = |boss| boss_name(&json!({ "zone": zone }), &f(boss));
        assert_eq!((name(5), name(6), name(7)), ("ボス 前半（零式）".into(), "ボス 後半（零式）".into(), "ボス".to_string()));
    }

    #[test]
    fn unclear_urls_offer_the_fights_instead_of_guessing() {
        let f = |id: u64, boss: i64, secs: i64, kill: bool| json!({ "id": id, "name": format!("ボス{boss}"), "encounterID": boss, "difficulty": 101, "startTime": 0, "endTime": secs * 1000, "kill": kill });
        let meta =
            Meta(json!({ "fights": [f(1, 5, 90, false), f(2, 5, 4, false), f(3, 6, 300, true), f(4, 0, 60, true), f(5, 5, 120, false)] }));
        let at = |fight| ReportRef { host: "ja.fflogs.com".into(), code: "abc".into(), fight };
        assert_eq!(meta.chosen(&at(Some(3))).unwrap()["id"], 3);
        assert!(meta.chosen(&at(None)).is_none(), "倒した戦闘があっても、勝手に決めない");
        assert!(meta.chosen(&at(Some(9))).is_none());
        let c = meta.choices(&at(Some(9))).unwrap();
        let ids: Vec<_> = c.bosses.iter().flat_map(|b| &b.fights).map(|f| (f.id, f.number, f.boss.as_str())).collect();
        assert_eq!(
            ids,
            vec![(5, 2, "ボス5"), (1, 1, "ボス5"), (3, 1, "ボス6")],
            "同じボスをまとめて新しい順。短すぎるもの・ボスでない敵は出さない"
        );
        assert_eq!(c.bosses.iter().map(|b| b.pulls).collect::<Vec<_>>(), vec![2, 1]);
        assert_eq!(at(Some(5)).url(), "https://ja.fflogs.com/reports/abc?fight=5");
        assert!(Meta(json!({ "fights": [] })).choices(&at(None)).is_err());
    }

    /// 英語の URL を貼っても、日本語の名前で返ってくるホストに問い合わせる（英語の名前では、軽減が1つも照合できない）
    #[cfg(feature = "desktop")]
    #[test]
    fn any_url_is_read_in_japanese() {
        struct Urls(std::sync::Mutex<Vec<String>>);
        impl raid_room_net::Http for Urls {
            fn send(&self, req: Request) -> raid_room_net::BoxFuture<'_, Result<raid_room_net::Response, raid_room_net::NetError>> {
                self.0.lock().unwrap().push(req.url);
                let fight = json!({ "id": 1, "name": "ボス", "encounterID": 5, "startTime": 0, "endTime": 90_000 });
                let report = json!({ "fights": [fight], "events": { "data": [], "nextPageTimestamp": null } });
                let body = json!({ "data": { "reportData": { "report": report } } }).to_string().into_bytes();
                Box::pin(async move { Ok(raid_room_net::Response { status: 200, body }) })
            }
        }
        let http = std::sync::Arc::new(Urls(Default::default()));
        let client = Client::with_user_token(http.clone(), "t".into());
        let r = ReportRef::parse("https://www.fflogs.com/reports/abc?fight=1").unwrap();
        futures_lite::future::block_on(async {
            assert!(matches!(client.fetch_fight(&r).await, Ok(Fetched::Done(_))));
            assert!(matches!(client.fetch_pulls(&r).await, Ok(Fetched::Done(_))));
            assert!(matches!(client.fetch_listed(&r, &[]).await, Ok(Listed { picked: Some(1), log: Some(_), .. })));
        });
        let urls = http.0.lock().unwrap();
        assert!(urls.len() > 3 && urls.iter().all(|u| u == "https://ja.fflogs.com/api/v2/user"), "{urls:?}");
    }

    #[test]
    fn parse_urls() {
        let r = ReportRef::parse("https://ja.fflogs.com/reports/AbCd1234EfGh5678?fight=6").unwrap();
        assert_eq!(r, ReportRef { host: "ja.fflogs.com".into(), code: "AbCd1234EfGh5678".into(), fight: Some(6) });
        let r = ReportRef::parse("https://www.fflogs.com/reports/abc#fight=last&type=damage-done").unwrap();
        assert_eq!(r.fight, None);
        let r = ReportRef::parse("https://www.fflogs.com/reports/abc?type=x&fight=12").unwrap();
        assert_eq!(r.fight, Some(12));
        let r = ReportRef::parse("https://ja.fflogs.com/reports/a:AbCd1234?fight=2").unwrap();
        assert_eq!((r.code.as_str(), r.fight), ("a:AbCd1234", Some(2)));
        for other in ["example.com", "evilfflogs.com", "example.com?.fflogs.com", "example.com#.fflogs.com", "example.com\\.fflogs.com"] {
            assert!(ReportRef::parse(&format!("https://{other}/reports/abc")).is_err(), "{other}");
        }
    }
}
