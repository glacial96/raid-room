//! スキル定義（data/skills/<パッチ>.toml）の読み込み。
//!
//! 定義はパッチごとに1つのファイル（`SkillBook`）で、全部をまとめたものが `SkillLibrary`。
//! プランは、どのパッチの定義で作ったか（`Plan::game_version`）を持ち、その版の定義で読む（docs/runbooks/skills-update.md）。

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::job::role_of;

/// 同梱のスキル定義（パッチごと。並びは問わない）。新しいパッチのファイルを足したら、ここにも足す
pub const BUNDLED_SKILLS: &[&str] = &[include_str!("../data/skills/7.5.toml")];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Party,
    #[serde(rename = "self")]
    SelfOnly,
    Single,
    Enemy,
}

impl Target {
    /// パーティ全体の被ダメージに効くか。
    pub fn is_party_wide(self) -> bool {
        matches!(self, Target::Party | Target::Enemy)
    }

    pub fn label(self) -> &'static str {
        match self {
            Target::Party => "全体",
            Target::SelfOnly => "自分",
            Target::Single => "単体",
            Target::Enemy => "敵デバフ",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Mit,
    Barrier,
    Invuln,
    Heal,
    Buff,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Mit => "軽減",
            Kind::Barrier => "バリア",
            Kind::Invuln => "無敵",
            Kind::Heal => "回復",
            Kind::Buff => "バフ",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub id: String,
    pub job: String,
    pub name: String,
    /// ゲーム内アイコンID
    #[serde(default)]
    pub icon: Option<u32>,
    /// 同じアイコンのスキルを見分ける短い字（リミットブレイクの「LB1」など）。アイコンだけを並べるところで添える
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    pub recast: f32,
    /// 条件を満たすと短くなるリキャストの最短（例: テンペラコートはバリアを使い切ると60秒短縮）。
    /// リキャストの判定はこれを基準にする（短縮できる前提で計画できるように）
    #[serde(default)]
    pub recast_min: Option<f32>,
    /// 効果時間中にもう一度押すと発動するスキル（例: ホロスコープ）。ログでは2回目も同じ名前で出るので、
    /// 取り込みでは効果時間内の2回目を使用として数えない
    #[serde(default)]
    pub reactivates: bool,
    pub duration: f32,
    #[serde(default = "one")]
    pub charges: u32,
    #[serde(default)]
    pub group: Option<String>,
    pub target: Target,
    pub kind: Kind,
    #[serde(default)]
    pub physical: f32,
    #[serde(default)]
    pub magic: f32,
    #[serde(default)]
    pub gcd: bool,
    /// リミットブレイク（パーティで共有のゲージを使う。リキャストの判定と「この攻撃に使える軽減」から外す）
    #[serde(default)]
    pub limit_break: bool,
    /// 別のスキルを使ったあとだけ使えるスキル（例: コンソレイションはサモン・セラフィムの22秒の間だけ）。
    /// 先のスキルがなければ使えない（`analysis::missing_first`）
    #[serde(default)]
    pub after: Option<After>,
    /// 自分には使えない単体スキル（例: インターベンション）
    #[serde(default)]
    pub others_only: bool,
    /// バリアを張る別の名前（続けて押す技や、効果の名前）。FF Logs でバリアの量を測るときの照合に使う
    /// （例: インプロビゼーションのバリアは「インプロビゼーション・フィニッシュ」が張る）
    #[serde(default)]
    pub barrier_names: Vec<String>,
    /// 最大 HP が増える割合（%。スリル・オブ・バトルなど）。HP の判定で使う
    #[serde(default)]
    pub max_hp_pct: Option<f32>,
    /// バリアの量の目安（対象の最大 HP に対する %）。ログでバリアの量が分からないときに使う
    #[serde(default)]
    pub barrier_pct: Option<f32>,
    #[serde(default)]
    pub note: Option<String>,
    /// 前のパッチでの ID（名前が変わった・まとめられたスキル）。パッチを変えるとき、古い ID の配置をこのスキルに移す
    #[serde(default)]
    pub replaces: Vec<String>,
}

/// 先に使うスキルと、そのあと使える秒数
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct After {
    pub skill: String,
    pub within: f32,
}

impl After {
    /// 使える秒数より少しあとまで許す分（秒）。詠唱のあるもの（アクセッション）は、唱え始めが間に合えばよく、
    /// 公開ログ22本で、20秒の効果に21.5秒後の使用があった
    const SLACK: f32 = 1.6;

    /// `first` に先のスキルを使ったとき、`time` に使えるか
    pub fn allows(&self, first: f32, time: f32) -> bool {
        first <= time + 0.05 && time <= first + self.reach()
    }

    /// 先のスキルから何秒後まで使えるか（ゆるめた分を含む）
    pub fn reach(&self) -> f32 {
        self.within + Self::SLACK
    }
}

fn one() -> u32 {
    1
}

impl Skill {
    /// FF Logs の画像配信で使われるファイル名（例: "000000-000801.png"）。
    pub fn icon_file(&self) -> Option<String> {
        self.icon.map(|id| format!("{:06}-{:06}.png", id / 1000 * 1000, id))
    }

    /// 名前（ログの技・効果の名前）がこのスキルのバリアにあたるか
    pub fn is_barrier_named(&self, name: &str) -> bool {
        self.name == name || self.barrier_names.iter().any(|n| n == name)
    }

    /// ログで同じスキルが続けて出たとき、同じ1回の使用とみなす間隔（秒）。
    /// - 効果中にもう一度押して発動するもの（ホロスコープ・リタージー・オブ・ベル）: リキャストより前の2回目はすべて発動の押下
    /// - チャージが1つのもの: リキャストの半分（10秒まで）より前の2回目は、押し直し（フェアリーが動かなかった、など）。
    ///   本当に使えるのはリキャストのあと
    /// - それ以外（チャージのあるもの・リキャストのないもの）: 1回の使用で何度も出る分だけ（1.5秒）
    pub fn same_use_window(&self) -> f32 {
        let recast = self.recast_min.unwrap_or(self.recast);
        if self.reactivates && recast > 1.0 {
            recast - 1.0
        } else if self.charges <= 1 && recast > 0.0 {
            (recast / 2.0).clamp(1.5, 10.0)
        } else {
            1.5
        }
    }

    /// リキャストのない回復魔法（メディガなど）か。1戦で何十回も使うので、表示・取り込み・シートの列で、
    /// 回復のアビリティと分けて扱う。バリアを張る魔法（意気軒昂の策など）は軽減として扱うので、含まない
    pub fn is_heal_spell(&self) -> bool {
        self.gcd && self.kind == Kind::Heal
    }

    /// リキャストを共有する単位。
    pub fn recast_group(&self) -> &str {
        self.group.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SkillError {
    #[error("スキル定義の読み込みに失敗しました: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("スキルIDが重複しています: {0}")]
    DuplicateId(String),
    #[error("スキル定義に、どのパッチの定義か（game_version）が書かれていません")]
    MissingVersion,
}

/// 1つのパッチのスキル定義
#[derive(Debug, Clone)]
pub struct SkillBook {
    skills: Vec<Skill>,
    /// どのパッチの定義か（例: "7.5"）。上書き用のファイルでは空のこともある（そのときは最新の版に重ねる）
    pub game_version: String,
    /// そのパッチが始まった日（"2027-06-15"）。ログの日付から定義を選ぶときに使う。最初の版はなくてよい
    pub since: Option<String>,
    /// 読めなかったスキル（ID と理由）。知らない種類・書き間違いがあっても、ほかのスキルは読む
    pub skipped: Vec<String>,
}

impl SkillBook {
    /// 同梱の最新のパッチの定義
    pub fn bundled() -> Self {
        SkillLibrary::bundled().latest().clone()
    }

    /// TOML を読む。スキルは1つずつ読み、読めないもの（知らない種類など）は飛ばして `skipped` に残す
    pub fn from_toml(src: &str) -> Result<Self, SkillError> {
        let table: toml::Table = toml::from_str(src)?;
        let text = |k: &str| table.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let mut skills = Vec::new();
        let mut skipped = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for v in table.get("skill").and_then(|v| v.as_array()).into_iter().flatten() {
            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("（ID なし）").to_string();
            match v.clone().try_into::<Skill>() {
                Ok(s) => {
                    if !seen.insert(s.id.clone()) {
                        return Err(SkillError::DuplicateId(s.id));
                    }
                    skills.push(s);
                }
                Err(e) => skipped.push(format!("{id}: {}", e.message())),
            }
        }
        Ok(Self { skills, game_version: text("game_version").unwrap_or_default(), since: text("since"), skipped })
    }

    pub fn get(&self, id: &str) -> Option<&Skill> {
        self.skills.iter().find(|s| s.id == id)
    }

    pub fn all(&self) -> &[Skill] {
        &self.skills
    }

    /// 枠で置けるスキル。ジョブが決まっていればジョブのスキル、ロールだけならロールアクションだけ、
    /// DPS（どれでも）・空き枠ならなし
    pub fn for_member(&self, m: &crate::plan::Member) -> Vec<&Skill> {
        if m.has_job() {
            return self.for_job(&m.job);
        }
        match m.slot_role.and_then(crate::plan::SlotRole::role) {
            Some(r) => self.skills.iter().filter(|s| s.job == r.key()).collect(),
            None => Vec::new(),
        }
    }

    /// ジョブが使えるスキル（ジョブ固有 → ロールアクションの順）。
    pub fn for_job(&self, job: &str) -> Vec<&Skill> {
        let role_key = role_of(job).map(|r| r.key());
        let mut out: Vec<&Skill> = self.skills.iter().filter(|s| s.job == job).collect();
        out.extend(self.skills.iter().filter(|s| Some(s.job.as_str()) == role_key));
        out
    }
}

/// 版の比べ方（"7.5" < "7.55" < "8.0" < "8.1"）。数字の並びとして比べる。
/// FF14 のパッチ番号は「7.5 → 7.51 → 7.55」のように小数として増えるので、小数点の後ろは小数として比べる
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let parse = |v: &str| -> (u32, f64) {
        let (major, minor) = v.split_once('.').unwrap_or((v, ""));
        (major.trim().parse().unwrap_or(0), format!("0.{}", minor.trim()).parse().unwrap_or(0.0))
    };
    let (a, b) = (parse(a), parse(b));
    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
}

/// パッチごとのスキル定義の一覧（古い順）
#[derive(Debug, Clone)]
pub struct SkillLibrary {
    books: Vec<SkillBook>,
}

impl SkillLibrary {
    /// 同梱の定義すべて
    pub fn bundled() -> Self {
        let books = BUNDLED_SKILLS.iter().map(|s| SkillBook::from_toml(s).expect("同梱のスキル定義が壊れています")).collect();
        Self::from_books(books).expect("同梱のスキル定義に版がありません")
    }

    /// 版の書かれた定義から作る（古い順に並べる）
    pub fn from_books(mut books: Vec<SkillBook>) -> Result<Self, SkillError> {
        if books.is_empty() || books.iter().any(|b| b.game_version.is_empty()) {
            return Err(SkillError::MissingVersion);
        }
        books.sort_by(|a, b| compare_versions(&a.game_version, &b.game_version));
        Ok(Self { books })
    }

    pub fn latest(&self) -> &SkillBook {
        self.books.last().expect("定義が1つ以上ある")
    }

    pub fn oldest(&self) -> &SkillBook {
        &self.books[0]
    }

    /// 版の定義。空の版（版を持たない古いプラン）は最初の版
    pub fn get(&self, version: &str) -> Option<&SkillBook> {
        if version.is_empty() {
            return Some(self.oldest());
        }
        self.books.iter().find(|b| b.game_version == version)
    }

    /// プランの定義。知らない版（このアプリより新しいパッチ）なら None
    pub fn for_plan(&self, plan: &crate::plan::Plan) -> Option<&SkillBook> {
        self.get(&plan.game_version)
    }

    /// 版の一覧（古い順）
    pub fn versions(&self) -> Vec<&str> {
        self.books.iter().map(|b| b.game_version.as_str()).collect()
    }

    pub fn books(&self) -> &[SkillBook] {
        &self.books
    }

    /// その日（"2027-06-15"）に使われていた定義。始まった日の分からない版は、いちばん古いとみなす
    pub fn for_date(&self, ymd: &str) -> &SkillBook {
        self.books.iter().rev().find(|b| b.since.as_deref().is_none_or(|s| s <= ymd)).unwrap_or(self.oldest())
    }

    /// 上書き用の定義（設定フォルダの skills.toml）を、スキル1つずつ重ねる。
    /// 版が書かれていなければ最新の版に重ねる。戻り値は知らせること（重ねた版、古い版への上書き、知らない版）
    pub fn with_override(mut self, over: SkillBook) -> (Self, String) {
        let latest = self.latest().game_version.clone();
        let version = if over.game_version.is_empty() { latest.clone() } else { over.game_version.clone() };
        let Some(book) = self.books.iter_mut().find(|b| b.game_version == version) else {
            return (self, format!("設定フォルダの skills.toml はパッチ {version} 用ですが、このアプリにその版の定義がないので使いません"));
        };
        let n = over.skills.len();
        for s in over.skills {
            match book.skills.iter_mut().find(|x| x.id == s.id) {
                Some(x) => *x = s,
                None => book.skills.push(s),
            }
        }
        book.skipped.extend(over.skipped);
        let mut msg = format!("スキル定義: 設定フォルダの skills.toml で、パッチ {version} の {n} 件を上書き");
        if version != latest {
            msg.push_str(&format!("（最新はパッチ {latest}。上書きが古いままかもしれません）"));
        }
        (self, msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_use_window_by_kind() {
        let book = SkillBook::bundled();
        let w = |id: &str| book.get(id).unwrap().same_use_window();
        assert_eq!(w("ast_horoscope"), 59.0, "もう一度押して発動: リキャストの前はすべて同じ使用");
        assert_eq!(w("whm_liturgy"), 179.0);
        assert_eq!(w("sch_fey_illumination"), 10.0, "チャージ1つ: 押し直しを1回に");
        assert_eq!(w("drk_lb3"), 1.5, "リキャストのないもの");
        assert!(book.get("pld_intervention").is_none_or(|s| s.charges > 1 || w("pld_intervention") <= 10.0));
    }

    #[test]
    fn versions_and_overrides() {
        assert_eq!(compare_versions("7.5", "7.55"), Ordering::Less);
        assert_eq!(compare_versions("7.55", "8.0"), Ordering::Less);
        assert_eq!(compare_versions("8.1", "8.05"), Ordering::Greater);
        let book = |v: &str, since: Option<&str>, extra: &str| {
            SkillBook::from_toml(&format!(
                "game_version = \"{v}\"\n{}[[skill]]\nid = \"a\"\njob = \"PLD\"\nname = \"A{v}\"\nrecast = 60\nduration = 10\ntarget = \"self\"\nkind = \"mit\"\n{extra}",
                since.map(|s| format!("since = \"{s}\"\n")).unwrap_or_default()
            ))
            .unwrap()
        };
        let lib = SkillLibrary::from_books(vec![book("8.0", Some("2027-06-01"), ""), book("7.5", None, "")]).unwrap();
        assert_eq!(lib.versions(), ["7.5", "8.0"]);
        assert_eq!(lib.for_date("2027-05-31").game_version, "7.5");
        assert_eq!(lib.for_date("2027-06-01").game_version, "8.0");
        assert_eq!(lib.get("").unwrap().game_version, "7.5", "版のない古いプランは最初の版");
        assert!(lib.get("9.0").is_none());
        // 知らない種類のスキルは、そのスキルだけ飛ばす
        let odd = SkillBook::from_toml("game_version = \"8.0\"\n[[skill]]\nid = \"x\"\njob = \"PLD\"\nname = \"X\"\nrecast = 1\nduration = 1\ntarget = \"self\"\nkind = \"newkind\"\n[[skill]]\nid = \"a\"\njob = \"PLD\"\nname = \"上書き\"\nrecast = 1\nduration = 1\ntarget = \"self\"\nkind = \"mit\"\n").unwrap();
        assert_eq!((odd.all().len(), odd.skipped.len()), (1, 1));
        // 上書きはスキル1つずつ重ねる
        let (lib, msg) = lib.with_override(odd);
        assert_eq!(lib.get("8.0").unwrap().get("a").unwrap().name, "上書き");
        assert_eq!(lib.get("7.5").unwrap().get("a").unwrap().name, "A7.5");
        assert!(msg.contains("8.0"));
    }

    #[test]
    fn heal_spells_are_apart_from_abilities_and_barriers() {
        let book = SkillBook::bundled();
        let spells = |job: &str| book.for_job(job).into_iter().filter(|s| s.is_heal_spell()).map(|s| s.name.as_str()).collect::<Vec<_>>();
        assert!(spells("WHM").starts_with(&["ハート・オブ・ラプチャー", "メディガ"]));
        for job in ["WHM", "SCH", "AST", "SGE"] {
            assert!(!spells(job).is_empty(), "{job}");
        }
        assert!(spells("PLD").is_empty());
        for id in ["whm_asylum", "sch_succor", "sge_eprognosis", "sch_manifestation"] {
            assert!(!book.get(id).unwrap().is_heal_spell(), "{id}");
        }
        // リキャストがないので、続けて置いても競合にしない
        assert!(book.all().iter().filter(|s| s.is_heal_spell()).all(|s| s.recast == 0.0));
    }

    /// ヒールワークを組むのに要る、回復のアビリティがそろっている。回復魔法とは分けて扱い、リキャストも判定する
    #[test]
    fn heal_abilities_can_be_placed() {
        let book = SkillBook::bundled();
        for (job, name) in [
            ("WHM", "テトラグラマトン"),
            ("WHM", "ベネディクション"),
            ("WHM", "アサイズ"),
            ("SCH", "生命活性法"),
            ("SCH", "フェイブレッシング"),
            ("AST", "ディグニティ"),
            ("AST", "クラウンレディ"),
            ("SGE", "ドルオコレ"),
            ("WAR", "エクリブリウム"),
        ] {
            let skills = book.for_job(job);
            let s = skills.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name}"));
            assert!(s.kind == Kind::Heal && !s.is_heal_spell() && s.recast > 0.0, "{name}");
        }
    }

    #[test]
    fn bundled_parses() {
        let lib = SkillLibrary::bundled();
        assert!(lib.books().iter().all(|b| b.skipped.is_empty()), "同梱の定義はすべて読めること");
        let book = SkillBook::bundled();
        assert!(book.all().len() > 50);
        let sch = book.for_job("SCH");
        assert!(sch.iter().any(|s| s.name == "野戦治療の陣"));
        assert!(book.all().iter().all(|s| s.icon.is_some()), "全スキルにアイコンIDがあること");
        assert_eq!(book.get("rampart").unwrap().icon_file().as_deref(), Some("000000-000801.png"));
        // 学者はヒーラー: ロールアクションに軽減は無い
        let gnb = book.for_job("GNB");
        assert!(gnb.iter().any(|s| s.id == "reprisal"));
        let drg = book.for_job("DRG");
        assert!(drg.iter().any(|s| s.id == "feint"));
    }
}
