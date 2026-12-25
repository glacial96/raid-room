//! FF Logs からの取り込み。

pub mod api;
pub mod audit;
pub mod convert;
#[cfg(feature = "desktop")]
pub mod login;

pub use api::{BossFights, Choices, Client, Fetched, Fight, Latest, RawFight, ReportRef, fetch_icon};
pub use audit::Audit;
pub use convert::{Options, Report, to_plan};

/// ログインの期限が切れた・取り消された
pub(crate) const LOGIN_EXPIRED: &str = "FF Logs のログインが切れました。もう一度ログインしてください";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("FF Logs のレポートURLではありません（https://ja.fflogs.com/reports/… の形のものを貼ってください）: {0}")]
    BadUrl(String),
    /// ログインし直す（つなぎ直す）と直るもの
    #[error("{0}")]
    Auth(String),
    /// 1時間の上限に達した（状態コード 429）
    #[error("FF Logs の1時間の上限に達しました。1時間以内に、また読めるようになります")]
    Limit,
    #[error("FF Logs API エラー: {0}")]
    Api(String),
    #[error("通信エラー: {0}")]
    Http(String),
}

/// URL から取り込みまでを一度に行う。
pub async fn import(
    http: raid_room_net::SharedHttp,
    url: &str,
    client_id: &str,
    client_secret: &str,
    skills: &raid_room_core::SkillLibrary,
    opts: &Options,
) -> Result<Fetched<(Fight, Report)>, Error> {
    let client = Client::connect(http, client_id, client_secret).await?;
    import_with(&client, url, skills, opts).await
}

/// 用意したクライアント（ログインした人のトークンなど）で取り込む。
/// スキル定義は、ログの日付のパッチの版を使う（取り込んだプランもその版になる）
pub async fn import_with(
    client: &Client,
    url: &str,
    skills: &raid_room_core::SkillLibrary,
    opts: &Options,
) -> Result<Fetched<(Fight, Report)>, Error> {
    let r = ReportRef::parse(url)?;
    let (fight, raw) = match client.fetch_fight(&r).await? {
        Fetched::Done(x) => x,
        Fetched::Choose(c) => return Ok(Fetched::Choose(c)),
    };
    let book = skills.for_date(&utc_date(raw.report_start_ms));
    let mut report = to_plan(&raw, book, opts);
    report.plan.game_version = book.game_version.clone();
    Ok(Fetched::Done((fight, report)))
}

/// 1つのレポートの、同じボスの戦闘すべて
#[derive(Debug, Clone, Default)]
pub struct Night {
    /// レポートのコード
    pub report: String,
    /// レポートの始まった時刻（UNIX ミリ秒）
    pub start_ms: f64,
    /// ボスの名前
    pub boss: String,
    pub pulls: Vec<raid_room_core::Pull>,
}

/// URL が指す戦闘と同じボスの、レポートの中の全部の戦闘を読む（1晩の練習をまとめて照合するため）。
/// 最大 HP・バリアの量は、照合に使わないので取らない
pub async fn pulls_with(
    client: &Client,
    url: &str,
    skills: &raid_room_core::SkillLibrary,
    opts: &Options,
) -> Result<Fetched<Night>, Error> {
    let r = ReportRef::parse(url)?;
    let (boss, raws) = match client.fetch_pulls(&r).await? {
        Fetched::Done(x) => x,
        Fetched::Choose(c) => return Ok(Fetched::Choose(c)),
    };
    let start_ms = raws.first().map_or(0.0, |raw| raw.report_start_ms);
    let pulls = raws
        .iter()
        .map(|raw| {
            let book = skills.for_date(&utc_date(raw.report_start_ms));
            let mut report = to_plan(raw, book, opts);
            report.plan.game_version = book.game_version.clone();
            raid_room_core::Pull { plan: report.plan, downs: report.downs }
        })
        .collect();
    Ok(Fetched::Done(Night { report: r.code, start_ms, boss, pulls }))
}

/// ログの1回分（「振り返り」と「ログから軽減を見る」に出す）
#[derive(Debug, Clone, Default)]
pub struct LatestPull {
    pub fight: Fight,
    pub pull: raid_room_core::Pull,
}

/// `report.fight` の戦闘か、なければレポートの中でいちばん新しい終わった戦闘を読む。`known`（もう表示している戦闘の番号）から変わっていなければ読まない
pub async fn latest_pull(
    client: &Client,
    report: &ReportRef,
    known: Option<u64>,
    skills: &raid_room_core::SkillLibrary,
    opts: &Options,
) -> Result<Latest<LatestPull>, Error> {
    Ok(match client.fetch_latest(report, known).await? {
        Latest::None => Latest::None,
        Latest::Same => Latest::Same,
        Latest::New((fight, raw)) => {
            let book = skills.for_date(&utc_date(raw.report_start_ms));
            let mut r = to_plan(&raw, book, opts);
            r.plan.game_version = book.game_version.clone();
            let pull = raid_room_core::Pull { plan: r.plan, downs: r.downs };
            Latest::New(LatestPull { fight, pull })
        }
    })
}

/// UNIX ミリ秒を UTC の日付（"2027-06-15"）に。パッチの始まった日と比べるだけなので、時差は気にしない
pub fn utc_date(ms: f64) -> String {
    // 1970-01-01 からの日数を、年月日に（Howard Hinnant の civil_from_days）
    let z = (ms / 86_400_000.0).floor() as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_dates() {
        assert_eq!(super::utc_date(0.0), "1970-01-01");
        assert_eq!(super::utc_date(1_798_761_600_000.0), "2027-01-01");
        assert_eq!(super::utc_date(1_709_164_800_000.0), "2024-02-29");
    }
}
