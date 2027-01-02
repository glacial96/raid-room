//! 軽減プラン（1つのコンテンツに対する作戦データ）。
//!
//! 時刻はすべて「戦闘開始からの通し秒数」。フェーズは見出しとしてだけ持つ。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DamageType {
    Physical,
    Magic,
    Unique,
    #[default]
    Unknown,
}

impl DamageType {
    pub fn label(self) -> &'static str {
        match self {
            DamageType::Physical => "物理",
            DamageType::Magic => "魔法",
            DamageType::Unique => "特殊",
            DamageType::Unknown => "-",
        }
    }
}

/// メンバーの枠。人数は決め打ちしない（8人・4人などのひな形は [`party_template`]）。
///
/// 枠は「ジョブまで決まっている」「ロールだけ決まっている（`slot_role`）」「空き（どちらもなし）」のどれか。
/// 軽減の割り当て（`Placement::member_id`）は枠に付くので、ジョブが決まっても割り当ては残る（docs/specs/party-slots.md）。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    /// 列の呼び名（「忍者」。同じジョブが2つあれば「忍者」「忍者2」）。ジョブと並びから決まる（[`Plan::label_members`]）。
    /// 軽減表に人の名前は持たない（docs/specs/party-slots.md）
    #[serde(default)]
    pub name: String,
    /// ジョブの略称（PLD など）。決まっていなければ空
    #[serde(default)]
    pub job: String,
    /// ジョブが決まっていないときの、枠のロール（None でジョブもなければ空き枠）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_role: Option<SlotRole>,
    /// 最大 HP（FF Logs から取り込んだとき）。HP の判定に使う（docs/specs/hp-check.md）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_hp: Option<u32>,
    /// ジョブを変えて外れたスキル。使えるジョブに戻すと、元の場所に戻る
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parked: Vec<Parked>,
}

/// ジョブを変えて外れたスキル1つ
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parked {
    pub placement: Placement,
    /// 結び付いていた攻撃からの秒数（攻撃があとで動いても、一緒に動いたことになる）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f32>,
    /// そのスキルに付いていたコメント
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
}

/// ジョブが決まっていない枠のロール
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotRole {
    Tank,
    Healer,
    Melee,
    Ranged,
    Caster,
    /// DPS ならどれでも
    Dps,
}

impl SlotRole {
    pub const ALL: [SlotRole; 6] = [SlotRole::Tank, SlotRole::Healer, SlotRole::Melee, SlotRole::Ranged, SlotRole::Caster, SlotRole::Dps];

    pub fn label(self) -> &'static str {
        match self {
            SlotRole::Tank => "タンク",
            SlotRole::Healer => "ヒーラー",
            SlotRole::Melee => "近接",
            SlotRole::Ranged => "遠隔",
            SlotRole::Caster => "キャスター",
            SlotRole::Dps => "DPS",
        }
    }

    /// ジョブのロールにあてはまるもの（DPS はどれでもないので None）
    pub fn role(self) -> Option<crate::job::Role> {
        use crate::job::Role;
        match self {
            SlotRole::Tank => Some(Role::Tank),
            SlotRole::Healer => Some(Role::Healer),
            SlotRole::Melee => Some(Role::Melee),
            SlotRole::Ranged => Some(Role::Ranged),
            SlotRole::Caster => Some(Role::Caster),
            SlotRole::Dps => None,
        }
    }
}

impl Member {
    /// ジョブまで決まっている枠
    pub fn with_job(id: impl Into<String>, name: impl Into<String>, job: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), job: job.into(), ..Default::default() }
    }

    /// ジョブのロール。ジョブが決まっていなければ枠のロール
    pub fn role(&self) -> Option<crate::job::Role> {
        crate::job::role_of(&self.job).or_else(|| self.slot_role.and_then(SlotRole::role))
    }

    pub fn is_tank(&self) -> bool {
        self.role() == Some(crate::job::Role::Tank)
    }

    /// ジョブが決まっているか
    pub fn has_job(&self) -> bool {
        crate::job::role_of(&self.job).is_some()
    }

    /// 呼び名のもと。ジョブか、枠のロールか、「空き」
    pub(crate) fn label(&self) -> &'static str {
        crate::job::job_name(&self.job).or(self.slot_role.map(SlotRole::label)).unwrap_or("空き")
    }

    /// ジョブの名前。決まっていなければ「タンク（未定）」「空き」
    pub fn job_label(&self) -> String {
        match (crate::job::job_name(&self.job), self.slot_role) {
            (Some(n), _) => n.to_string(),
            (None, Some(r)) => format!("{}（未定）", r.label()),
            (None, None) => "空き".to_string(),
        }
    }
}

/// 新しいプランの枠のひな形（ロール）。人数は自由に変えられ、あとから足す・消すこともできる
pub fn party_template(size: usize) -> Vec<SlotRole> {
    use SlotRole::{Dps, Healer, Tank};
    match size {
        // ライトパーティ
        4 => vec![Tank, Healer, Dps, Dps],
        _ => vec![Tank, Tank, Healer, Healer, Dps, Dps, Dps, Dps],
    }
}

/// 新しい空のプランの名前
const BLANK_TITLE: &str = "新しい軽減表";

/// 新しい空のプラン（攻撃なし、`size` 人の枠。ジョブは未定でロールだけ）
pub fn blank_plan(size: usize, game_version: &str) -> Plan {
    let mut plan = Plan { title: BLANK_TITLE.into(), game_version: game_version.into(), ..Default::default() };
    for role in party_template(size) {
        plan.add_member(Some(role));
    }
    plan
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Phase {
    pub id: String,
    pub name: String,
    /// 開始時刻（通し秒）
    pub start: f32,
    /// ログでの名前。None は、人が足したもの（この項目を持つ前に保存したものも）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logged: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BossEvent {
    pub id: String,
    pub time: f32,
    pub name: String,
    pub damage_type: DamageType,
    /// 全体攻撃
    #[serde(default)]
    pub raidwide: bool,
    /// タンク強攻撃
    #[serde(default)]
    pub tankbuster: bool,
    /// 自由記述のメモ
    #[serde(default)]
    pub memo: String,
    /// 命中した人数（ログから取り込んだとき）。0 なら被弾のない詠唱
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hits: Option<u32>,
    /// 1人あたりの最大ダメージ（ログから取り込んだとき）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_damage: Option<u64>,
    /// タンク以外が受けたダメージ（ログから取り込んだとき。軽減前の中央値）。HP の判定に使う。
    /// 1人だけ大きく受けた値（ギミックの失敗など）に引っぱられないように中央値にする
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party_damage: Option<u64>,
    /// タンクが受けたダメージ（ログから取り込んだとき。軽減前。T強は最大、全体攻撃は小さい側の中央値）。HP の判定に使う
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tank_damage: Option<u64>,
    /// T強（全体でない）を受けるタンク（メンバーの ID）。空なら決めていない。
    /// 判定には、いないメンバーなどを除く [`Plan::takers`] を使う（docs/specs/tankbuster-takers.md）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub takers: Vec<String>,
    /// オートアタックの続いている区間なら、その長さと回数（`autos.rs`）。`time` は区間の始まり
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autos: Option<crate::autos::Autos>,
    /// ログから取り込んだときの値。今の値と違えば、人が直したもの（`logged.rs`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logged: Option<crate::logged::Logged>,
}

impl BossEvent {
    /// ログから分かったこと（命中人数・最大ダメージ）を短い文で。スプレッドシートのメモなどに使う
    pub fn log_summary(&self) -> Option<String> {
        match (self.hits, self.max_damage) {
            (Some(0), _) => Some("詠唱（被弾なし）".into()),
            (Some(n), Some(d)) => Some(format!("{n}人に命中 / 最大 {}", group_digits(d))),
            (Some(n), None) => Some(format!("{n}人に命中")),
            (None, Some(d)) => Some(format!("最大 {}", group_digits(d))),
            (None, None) => None,
        }
    }
}

/// 3桁ごとにカンマを入れる
pub fn group_digits(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub id: String,
    pub member_id: String,
    pub skill_id: String,
    pub time: f32,
    /// 単体スキルの対象メンバー。だれに効くかは、ここをじかに見ずに `Plan::aimed_at` で決める
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 一緒に動く攻撃（`link.rs`）。None は「なし」で、正しい状態の1つ。
    /// 「なし」も書き出す（項目がなければ、この項目を持つ前の保存ファイル。`Plan::from_json` が付ける）
    #[serde(default)]
    pub event: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "lowercase")]
pub enum CommentTarget {
    Event(String),
    Placement(String),
    /// 特定の時刻そのもの（秒）
    Time(#[serde(with = "f32_as_str")] f32),
    /// メンバーへのメモ（その人の、その時刻への指示など）
    Member {
        member: String,
        #[serde(with = "f32_as_str")]
        time: f32,
    },
    /// プラン全体
    Plan,
}

mod f32_as_str {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &f32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub target: CommentTarget,
    pub author: String,
    pub body: String,
    /// 返信のとき、返信先のコメントの ID（対象は返信先と同じ）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// 解決済み（部屋のみんなで1つ）。返信ではなく、元のコメントに付ける。画面で付けられるのは、プラン全体へのコメントだけ
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolved: bool,
}

/// 返信の付いたコメントを消したあとに残す、元のコメントの本文（書いた人は空）。
/// 保存される値で、前の版もそのまま表示する。変えるなら、`is_removed` で前の文も認める
const REMOVED_BODY: &str = "（消されたコメント）";

impl Comment {
    /// 本文は消され、返信の置き場所としてだけ残っている（返信がなくなれば一緒に消える）
    pub fn is_removed(&self) -> bool {
        self.body == REMOVED_BODY && self.author.is_empty() && self.reply_to.is_none()
    }

    /// 書いた人と本文を1行で
    pub fn line(&self) -> String {
        if self.author.is_empty() { self.body.clone() } else { format!("{}：{}", self.author, self.body) }
    }
}

/// プランの保存形式の版。形を変えたら上げて、`Plan::migrate` に古い版からの移し方を足す。
/// 足すだけの変更（`#[serde(default)]` の項目）なら上げなくてよい
///
/// - 1: 最初の版
pub const FORMAT_VERSION: u32 = 1;

/// JSON に書かれた保存形式の版（ない・読めなければ最初の版）
pub fn format_version_of(v: &serde_json::Value) -> u32 {
    v.get("format_version").and_then(|x| x.as_u64()).map(|x| x as u32).unwrap_or(1)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Plan {
    pub title: String,
    /// どのパッチのスキル定義で作ったか（例: "7.5"）。空は最初の版（版を持つ前に作ったプラン）。
    /// 変えるときは `patch::change_version` で、スキルを新しい版に移す
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub game_version: String,
    pub members: Vec<Member>,
    pub phases: Vec<Phase>,
    pub events: Vec<BossEvent>,
    pub placements: Vec<Placement>,
    #[serde(default)]
    pub comments: Vec<Comment>,
    /// バリアの量（スキル ID → 1人あたりの HP）。FF Logs のログで実際に張られた量の中央値。HP の判定に使う
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub barriers: std::collections::BTreeMap<String, u32>,
    /// ID採番用カウンタ
    #[serde(default)]
    pub next_id: u64,
    /// ID の末尾に付ける、この PC（この起動）だけの文字列。保存しない。
    /// 2人が別々のアプリで同時に足しても ID がぶつからないようにする（docs/specs/sheet-sync.md）。
    /// 乱数は core で作らず、アプリが `with_id_salt` で入れる。空なら通し番号だけ（テストなど）
    #[serde(skip)]
    pub id_salt: String,
}

impl Plan {
    /// アプリが部屋に作る空のプラン（8人の [`blank_plan`]）のまま、名前も中身も変えていないか。
    /// 黙って消してよいかを決めるので、迷うもの（パッチが `game_version` と違う、枠の数を変えたなど）は「変えた」とみなす
    pub fn is_untouched(&self, game_version: &str) -> bool {
        let roles: Vec<_> = self.members.iter().filter_map(|m| m.slot_role).collect();
        self.title == BLANK_TITLE
            && self.game_version == game_version
            && self.phases.is_empty()
            && self.events.is_empty()
            && self.placements.is_empty()
            && self.comments.is_empty()
            && self.members.iter().all(|m| m.job.is_empty() && m.parked.is_empty())
            && roles.len() == self.members.len()
            && roles == party_template(8)
    }

    pub fn new_id(&mut self, prefix: &str) -> String {
        loop {
            self.next_id += 1;
            let id = if self.id_salt.is_empty() {
                format!("{prefix}{}", self.next_id)
            } else {
                format!("{prefix}{}{}", self.next_id, self.id_salt)
            };
            if !self.has_id(&id) {
                return id;
            }
        }
    }

    /// ID の末尾に付ける文字列を入れる（`id_salt`）
    pub fn with_id_salt(mut self, salt: impl Into<String>) -> Self {
        self.id_salt = salt.into();
        self
    }

    /// その ID がプランのどこかで使われているか
    fn has_id(&self, id: &str) -> bool {
        self.members.iter().any(|m| m.id == id)
            || self.phases.iter().any(|p| p.id == id)
            || self.events.iter().any(|e| e.id == id)
            || self.placements.iter().any(|p| p.id == id)
            || self.comments.iter().any(|c| c.id == id)
    }

    pub fn member(&self, id: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }

    pub fn placement(&self, id: &str) -> Option<&Placement> {
        self.placements.iter().find(|p| p.id == id)
    }

    /// 単体スキルが効く人。選んでいなければ使う人自身。
    /// 自分には使えないスキル（`Skill::others_only`）は、選んでいなければ相方のタンク。相方が1人に決まらなければ None（だれにも効かない）
    pub fn aimed_at<'a>(&'a self, p: &'a Placement, skill: &crate::skill::Skill) -> Option<&'a str> {
        let chosen = p.target.as_deref().filter(|t| self.member(t).is_some());
        if !skill.others_only {
            return Some(chosen.unwrap_or(&p.member_id));
        }
        chosen.filter(|t| *t != p.member_id).or_else(|| {
            let mut tanks = self.members.iter().filter(|m| m.is_tank() && m.id != p.member_id);
            tanks.next().filter(|_| tanks.next().is_none()).map(|m| m.id.as_str())
        })
    }

    pub fn placement_mut(&mut self, id: &str) -> Option<&mut Placement> {
        self.placements.iter_mut().find(|p| p.id == id)
    }

    pub fn event(&self, id: &str) -> Option<&BossEvent> {
        self.events.iter().find(|e| e.id == id)
    }

    /// T強を受けるタンク（枠の並び順）。分からなければ None。
    /// 人が決めたもの・ログで受けていた人 → なければ、ログでタンク全員が受けた攻撃（命中した人数で分かる）は全員
    pub fn takers(&self, ev: &BossEvent) -> Option<Vec<&Member>> {
        if let Some(chosen) = self.chosen_takers(ev) {
            return Some(chosen);
        }
        let tanks = || self.members.iter().filter(|m| m.is_tank());
        let n = tanks().count();
        (n > 0 && ev.hits.is_some_and(|h| h as usize >= n.max(2))).then(|| tanks().collect())
    }

    /// 攻撃の `takers` のうち、判定に使えるもの（枠の並び順）。決めていないか、1人でもいない・タンクでない人が
    /// いれば None（残った人だけで判定すると、足りないのを見落とす）
    pub fn chosen_takers(&self, ev: &BossEvent) -> Option<Vec<&Member>> {
        let chosen: Vec<&Member> = self.members.iter().filter(|m| m.is_tank() && ev.takers.contains(&m.id)).collect();
        (!chosen.is_empty() && chosen.len() == ev.takers.len()).then_some(chosen)
    }

    /// `before` から枠やジョブが変わったために、受ける人が変わった・分からなくなった T強（全体でない）。
    /// 受ける人を選び直したものと、分からなかったものが分かるようになったものは除く
    pub fn takers_moved(&self, before: &Plan) -> Vec<&BossEvent> {
        let ids = |p: &Plan, e: &BossEvent| p.takers(e).map(|t| t.iter().map(|m| m.id.clone()).collect::<HashSet<_>>());
        let moved = |e: &&BossEvent| {
            let Some(old) = before.event(&e.id).filter(|o| o.takers == e.takers) else { return false };
            let had = ids(before, old);
            e.tankbuster && !e.raidwide && had.is_some() && ids(self, e) != had
        };
        self.events.iter().filter(moved).collect()
    }

    /// 攻撃を受ける人に、そのタンクを足す・外す。全員外すと、決めていないのと同じになる
    pub fn toggle_taker(&mut self, event_id: &str, member_id: &str) {
        let Some(e) = self.event(event_id) else { return };
        let now = self.takers(e).unwrap_or_default();
        // 枠の並び順に持つ（選んだ順の違いだけで、同期でぶつからないように）
        let takes = |m: &&Member| m.is_tank() && now.iter().any(|t| t.id == m.id) != (m.id == member_id);
        let ids = self.members.iter().filter(takes).map(|m| m.id.clone()).collect();
        if let Some(e) = self.event_mut(event_id) {
            e.takers = ids;
        }
    }

    pub fn event_mut(&mut self, id: &str) -> Option<&mut BossEvent> {
        self.events.iter_mut().find(|e| e.id == id)
    }

    /// 攻撃を足す（時刻順に並べ直す）
    pub fn add_event(&mut self, name: &str, time: f32, damage_type: DamageType) -> String {
        let id = self.new_id("e");
        self.events.push(BossEvent {
            id: id.clone(),
            time,
            name: name.to_string(),
            damage_type,
            raidwide: false,
            tankbuster: false,
            memo: String::new(),
            hits: None,
            max_damage: None,
            party_damage: None,
            tank_damage: None,
            takers: Vec::new(),
            autos: None,
            logged: None,
        });
        self.sort();
        id
    }

    /// 攻撃を消す。その攻撃へのコメントも消え、結び付けていたスキルは時刻を変えずに残る
    pub fn remove_event(&mut self, id: &str) -> bool {
        let before = self.events.len();
        self.events.retain(|e| e.id != id);
        self.comments.retain(|c| c.target != CommentTarget::Event(id.to_string()));
        self.clear_missing_links();
        self.events.len() != before
    }

    /// スキルを置く。攻撃に重ねて置いたら（前後1秒）、その攻撃に結び付ける
    pub fn add_placement(&mut self, member_id: &str, skill_id: &str, time: f32) -> String {
        let id = self.new_id("p");
        let event = self.event_at(time);
        self.placements.push(Placement {
            id: id.clone(),
            member_id: member_id.to_string(),
            skill_id: skill_id.to_string(),
            time,
            target: None,
            event,
        });
        id
    }

    pub fn remove_placement(&mut self, id: &str) {
        self.placements.retain(|p| p.id != id);
        self.comments.retain(|c| c.target != CommentTarget::Placement(id.to_string()));
    }

    pub fn add_comment(&mut self, target: CommentTarget, author: &str, body: &str) -> String {
        let id = self.new_id("c");
        self.comments.push(Comment {
            id: id.clone(),
            target,
            author: author.to_string(),
            body: body.to_string(),
            reply_to: None,
            resolved: false,
        });
        id
    }

    /// コメントを付ける先が、このプランにあるか
    pub fn has_target(&self, target: &CommentTarget) -> bool {
        match target {
            CommentTarget::Event(id) => self.event(id).is_some(),
            CommentTarget::Placement(id) => self.placement(id).is_some(),
            CommentTarget::Member { member, .. } => self.member(member).is_some(),
            CommentTarget::Time(_) | CommentTarget::Plan => true,
        }
    }

    /// コメントに返信する。返信先が見つからなければ None。解決済みなら、未解決に戻す
    pub fn add_reply(&mut self, parent: &str, author: &str, body: &str) -> Option<String> {
        // 返信への返信は、元のコメントへの返信にする（1段だけ）
        let p = self.comments.iter().find(|c| c.id == parent)?;
        let root = p.reply_to.clone().unwrap_or_else(|| p.id.clone());
        let target = p.target.clone();
        let id = self.add_comment(target, author, body);
        self.comments.last_mut().unwrap().reply_to = Some(root.clone());
        self.set_resolved(&root, false);
        Some(id)
    }

    /// コメントの本文を直す。変わったら true。解決済みのもの（と、その返信）なら、確かめてもらえるように未解決に戻す
    pub fn edit_comment(&mut self, id: &str, body: &str) -> bool {
        let Some(c) = self.comments.iter_mut().find(|c| c.id == id && c.body != body) else { return false };
        c.body = body.to_string();
        let root = c.reply_to.clone().unwrap_or_else(|| c.id.clone());
        self.set_resolved(&root, false);
        true
    }

    /// 元のコメントを、解決済みにする・未解決に戻す
    pub fn set_resolved(&mut self, id: &str, resolved: bool) {
        if let Some(c) = self.comments.iter_mut().find(|c| c.id == id && c.reply_to.is_none()) {
            c.resolved = resolved;
        }
    }

    /// プラン全体へのコメントのうち、解決済みでないものの数（返信は数えない）
    pub fn open_notes(&self) -> usize {
        self.comments_for(&CommentTarget::Plan).filter(|c| c.reply_to.is_none() && !c.resolved).count()
    }

    /// 2人の変更を合わせたあと、解決済みにした人が見ていない返信や直しがあるコメントを、未解決に戻す。
    /// 解決済みのまま残すのは、今の中身をすべて持つ `sides` のどれかが、解決済みにしているときだけ
    pub fn reopen_unseen(&mut self, sides: [&Plan; 2]) {
        let unseen = |root: &Comment| {
            let thread: Vec<&Comment> = std::iter::once(root).chain(self.replies_to(&root.id)).collect();
            !sides.iter().any(|side| {
                let same = |c: &&Comment| side.comments.iter().any(|x| x.id == c.id && x.body == c.body && (c.id != root.id || x.resolved));
                thread.iter().all(same)
            })
        };
        let open: Vec<String> = self.comments.iter().filter(|c| c.resolved && unseen(c)).map(|c| c.id.clone()).collect();
        for id in open {
            self.set_resolved(&id, false);
        }
    }

    pub fn replies_to<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Comment> {
        self.comments.iter().filter(move |c| c.reply_to.as_deref() == Some(id))
    }

    /// 表に出す1行。消されたコメントなら、残っている最初の返信
    pub fn comment_preview(&self, c: &Comment) -> String {
        match self.replies_to(&c.id).next().filter(|_| c.is_removed()) {
            Some(reply) => format!("↳ {}", reply.body),
            None => c.body.clone(),
        }
    }

    /// コメントを消す。返信が付いていれば、ほかの人の書いたものと会話のまとまりを残すため、本文と書いた人だけを消す
    pub fn remove_comment(&mut self, id: &str) {
        if self.replies_to(id).next().is_none() {
            self.comments.retain(|c| c.id != id);
        } else if let Some(c) = self.comments.iter_mut().find(|c| c.id == id) {
            c.body = REMOVED_BODY.into();
            c.author.clear();
        }
        self.drop_empty_threads();
    }

    /// 返信がなくなった「消されたコメント」を外す
    fn drop_empty_threads(&mut self) {
        let parents: std::collections::HashSet<String> = self.comments.iter().filter_map(|c| c.reply_to.clone()).collect();
        self.comments.retain(|c| !c.is_removed() || parents.contains(&c.id));
    }

    /// 返信の対象を返信先に合わせる。返信先がなくなった返信は、ふつうのコメントにする。
    /// 返信がなくなった「消されたコメント」は外す（最後の返信を2人が別々に消したとき、合わせたあとに残るため）
    pub fn fix_replies(&mut self) {
        let roots: Vec<(String, CommentTarget)> =
            self.comments.iter().filter(|c| c.reply_to.is_none()).map(|c| (c.id.clone(), c.target.clone())).collect();
        for c in &mut self.comments {
            if let Some(r) = &c.reply_to {
                match roots.iter().find(|(id, _)| id == r) {
                    Some((_, t)) => c.target = t.clone(),
                    None => c.reply_to = None,
                }
            }
        }
        self.drop_empty_threads();
    }

    /// 対象についたコメントを、返信をそれぞれの返信先のすぐ後ろに並べて返す（返信は true）
    pub fn comment_threads<'a>(&'a self, target: &'a CommentTarget) -> Vec<(&'a Comment, bool)> {
        let mut out = Vec::new();
        for c in self.comments_for(target).filter(|c| c.reply_to.is_none()) {
            out.push((c, false));
            for r in self.replies_to(&c.id) {
                out.push((r, true));
            }
        }
        out
    }

    pub fn comments_for<'a>(&'a self, target: &'a CommentTarget) -> impl Iterator<Item = &'a Comment> {
        self.comments.iter().filter(move |c| &c.target == target)
    }

    /// 時刻が属するフェーズ。
    pub fn phase_at(&self, time: f32) -> Option<&Phase> {
        self.phases.iter().filter(|p| p.start <= time).max_by(|a, b| a.start.total_cmp(&b.start))
    }

    /// 戦闘の終わり（最後のイベント時刻）。
    pub fn end_time(&self) -> f32 {
        let ev = self.events.iter().map(BossEvent::end).fold(0.0, f32::max);
        let pl = self.placements.iter().map(|p| p.time).fold(0.0, f32::max);
        ev.max(pl)
    }

    pub fn sort(&mut self) {
        self.events.sort_by(|a, b| a.time.total_cmp(&b.time));
        self.phases.sort_by(|a, b| a.start.total_cmp(&b.start));
    }

    /// 保存する形（JSON）。先頭に保存形式の版（`format_version`）を入れる
    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        struct Versioned<'a> {
            format_version: u32,
            #[serde(flatten)]
            plan: &'a Plan,
        }
        serde_json::to_string_pretty(&Versioned { format_version: FORMAT_VERSION, plan: self }).expect("plan serialize")
    }

    /// 保存した形（JSON）から読む。古い版は今の形に移す。今のアプリより新しい版で保存されたものは読まない
    /// （知らない項目を落としたまま保存し直すと、新しい版のデータを壊すため）
    pub fn from_json(s: &str) -> serde_json::Result<Self> {
        use serde::de::Error as _;
        let v: serde_json::Value = serde_json::from_str(s)?;
        let version = format_version_of(&v);
        if version > FORMAT_VERSION {
            return Err(serde_json::Error::custom(format!(
                "新しい版のアプリで保存された軽減表です（保存形式 {version}、このアプリは {FORMAT_VERSION} まで）。アプリを新しい版にしてください"
            )));
        }
        let unlinked = |p: &&serde_json::Value| p.get("event").is_none();
        let unlinked = v["placements"].as_array().into_iter().flatten().filter(unlinked);
        let unlinked: Vec<String> = unlinked.filter_map(|p| Some(p["id"].as_str()?.to_string())).collect();
        let mut plan: Self = serde_json::from_value(v)?;
        plan.link_overlapped(unlinked.iter().map(String::as_str));
        plan.migrate(version);
        plan.label_members();
        Ok(plan)
    }

    /// 古い保存形式から今の形に移す（版ごとに順に）。
    /// 形を変えて `FORMAT_VERSION` を上げたら、`if from < 2 { … }` のように移し方とテストを足す
    fn migrate(&mut self, from: u32) {
        let _ = from;
    }
}

/// 人が書いた時刻「1:23.5」「-0:10」「83.5」を秒に。全角の数字・記号も読む
pub fn parse_time(s: &str) -> Option<f32> {
    let s: String = s
        .trim()
        .chars()
        .map(|c| match c {
            '＋' => '+',
            '－' | '−' | 'ー' => '-',
            '．' => '.',
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            '：' => ':',
            _ => c,
        })
        .collect();
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, s.as_str()),
    };
    let v = match body.split_once(':') {
        Some((m, sec)) => m.parse::<f32>().ok()? * 60.0 + sec.parse::<f32>().ok()?,
        None => body.parse::<f32>().ok()?,
    };
    // 「inf」「nan」も数として読めてしまうので除く
    v.is_finite().then_some(if neg { -v } else { v })
}

/// 秒数を「m:ss」表記に。負数は「-0:10」。
pub fn format_time(t: f32) -> String {
    // 先に 0.1 秒単位に丸めてから分と秒に分ける（59.97 秒が「0:60」にならないように）
    let tenths = (t.abs() * 10.0).round() as i64;
    let sign = if t < 0.0 && tenths > 0 { "-" } else { "" };
    let (m, s, frac) = (tenths / 600, tenths % 600 / 10, tenths % 10);
    if frac == 0 { format!("{sign}{m}:{s:02}") } else { format!("{sign}{m}:{s:02}.{frac}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_times() {
        for (text, t) in [("1:23.5", 83.5), ("-0:10", -10.0), ("83.5", 83.5), ("１：２３", 83.0), (" 0:05 ", 5.0)] {
            assert_eq!(parse_time(text), Some(t), "{text}");
        }
        for text in ["", "あとで", "1:2:3", "inf", "nan", "-"] {
            assert_eq!(parse_time(text), None, "{text}");
        }
    }

    #[test]
    fn time_format() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(75.0), "1:15");
        assert_eq!(format_time(-10.0), "-0:10");
        assert_eq!(format_time(61.5), "1:01.5");
        assert_eq!(format_time(59.97), "1:00");
        assert_eq!(format_time(-0.02), "0:00");
        assert_eq!(group_digits(1234567), "1,234,567");
        assert_eq!(group_digits(999), "999");
    }

    #[test]
    fn changing_a_job_parks_unusable_skills() {
        let book = crate::skill::SkillBook::bundled();
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "", "DRK"));
        p.members.push(Member::with_job("m2", "", "PLD"));
        let e = p.add_event("攻撃", 21.0, DamageType::Magic);
        p.add_placement("m1", "rampart", 10.0); // タンク共通: 残る
        let vigil = p.add_placement("m1", "drk_vigil", 20.0); // 暗黒騎士だけ: 外れる
        assert_eq!(p.placement(&vigil).unwrap().event.as_ref(), Some(&e));
        p.add_comment(CommentTarget::Placement(vigil.clone()), "あ", "早めに");
        assert_eq!(p.set_member_job(&book, "m1", "WAR"), 1);
        assert_eq!((p.placements.len(), p.comments.len()), (1, 0));
        assert_eq!(p.member("m1").unwrap().job, "WAR");
        // 保存しても忘れない。戻すと、動かした攻撃に付いて元の場所に戻る
        let mut p = Plan::from_json(&p.to_json()).unwrap();
        p.event_mut(&e).unwrap().time = 31.0;
        assert_eq!(p.set_member_job(&book, "m1", "GNB"), 0);
        assert_eq!(p.placements.len(), 1);
        assert_eq!(p.set_member_job(&book, "m1", "DRK"), 0);
        assert_eq!((p.placement(&vigil).unwrap().time, p.comments.len()), (30.0, 1));
        assert!(p.member("m1").unwrap().parked.is_empty());
        // 結び付いていた攻撃がなくなっていれば、時刻のまま
        p.set_member_job(&book, "m1", "WAR");
        p.remove_event(&e);
        p.set_member_job(&book, "m1", "DRK");
        assert_eq!((p.placement(&vigil).unwrap().time, &p.placement(&vigil).unwrap().event), (30.0, &None));
        p.move_member("m1", 1);
        assert_eq!(p.members[1].id, "m1");
        p.move_member("m1", 1); // 右端より先へは動かない
        assert_eq!(p.members[1].id, "m1");
    }

    #[test]
    fn seats_are_called_by_their_job() {
        let book = crate::skill::SkillBook::bundled();
        let mut p = blank_plan(4, "7.5");
        let names = |p: &Plan| p.members.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&p), ["タンク", "ヒーラー", "DPS", "DPS2"]);
        let ids: Vec<String> = p.members.iter().map(|m| m.id.clone()).collect();
        p.set_member_job(&book, &ids[2], "NIN");
        p.set_member_job(&book, &ids[3], "NIN");
        assert_eq!(names(&p), ["タンク", "ヒーラー", "忍者", "忍者2"]);
        p.remove_member(&ids[2]);
        assert_eq!(names(&p), ["タンク", "ヒーラー", "忍者"]);
        // 前に付けた人の名前は、読んだときにジョブになる
        let old = r#"{"title":"","members":[{"id":"m1","name":"だれか","job":"PLD"}],"phases":[],"events":[],"placements":[]}"#;
        assert_eq!(names(&Plan::from_json(old).unwrap()), ["ナイト"]);
    }

    #[test]
    fn json_roundtrip() {
        let mut p = Plan::default();
        p.members.push(Member::with_job("m1", "MT", "GNB"));
        let pid = p.add_placement("m1", "reprisal", 15.0);
        p.add_comment(CommentTarget::Placement(pid), "me", "早めに");
        p.add_comment(CommentTarget::Time(12.5), "me", "ここ散開");
        let mt = CommentTarget::Member { member: "m1".into(), time: 30.0 };
        p.add_comment(mt.clone(), "me", "挑発");
        let back = Plan::from_json(&p.to_json()).unwrap();
        assert_eq!(back.placements.len(), 1);
        assert_eq!(back.comments[1].target, CommentTarget::Time(12.5));
        assert_eq!(back.comments[2].target, mt);
    }

    #[test]
    fn replies() {
        let mut p = Plan::default();
        let a = p.add_comment(CommentTarget::Event("e1".into()), "MT", "散開");
        let r = p.add_reply(&a, "ST", "了解").unwrap();
        let rr = p.add_reply(&r, "H1", "OK").unwrap();
        assert_eq!(p.comments.iter().find(|c| c.id == rr).unwrap().reply_to.as_deref(), Some(a.as_str()));
        let t = CommentTarget::Event("e1".into());
        assert_eq!(
            p.comment_threads(&t).iter().map(|(c, r)| (c.body.as_str(), *r)).collect::<Vec<_>>(),
            vec![("散開", false), ("了解", true), ("OK", true)]
        );
        p.comments[0].target = CommentTarget::Time(3.0);
        p.fix_replies();
        assert!(p.comments.iter().all(|c| c.target == CommentTarget::Time(3.0)));
        // 返信の付いたコメントを消しても、返信と会話のまとまりは残る。返信がなくなれば、元のコメントも消える
        p.remove_comment(&a);
        assert!(p.comments[0].is_removed() && p.comments[0].line() == "（消されたコメント）");
        assert_eq!(p.comment_threads(&CommentTarget::Time(3.0)).iter().map(|(_, r)| *r).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(p.comment_preview(&p.comments[0]), "↳ 了解");
        assert_eq!(p.comment_preview(&p.comments[1]), "了解");
        p.remove_comment(&r);
        assert_eq!(p.comments.len(), 2);
        p.remove_comment(&rr);
        assert!(p.comments.is_empty());
    }

    /// 数えるのは、プラン全体への、解決済みでないコメントだけ。返信と直しで、未解決に戻る
    #[test]
    fn resolved_comments_reopen_on_replies_and_edits() {
        let mut p = Plan::default();
        p.add_comment(CommentTarget::Time(3.0), "MT", "散開");
        let a = p.add_comment(CommentTarget::Plan, "MT", "2層の後半から");
        let r = p.add_reply(&a, "H1", "了解").unwrap();
        let b = p.add_comment(CommentTarget::Plan, "D1", "南東でいい？");
        assert_eq!(p.open_notes(), 2);
        assert!(!p.to_json().contains("resolved"), "使わなければ、保存の形は前と同じ");
        p.set_resolved(&a, true);
        p.set_resolved(&b, true);
        assert_eq!(p.open_notes(), 0);
        assert_eq!(Plan::from_json(&p.to_json()).unwrap().comments, p.comments);
        assert!(!p.edit_comment(&a, "2層の後半から") && p.open_notes() == 0, "変わらなければ、そのまま");
        assert!(p.edit_comment(&r, "了解です"));
        assert_eq!(p.open_notes(), 1);
        p.set_resolved(&a, true);
        p.add_reply(&r, "MT", "よろしく");
        assert_eq!(p.open_notes(), 1);
        p.edit_comment(&b, "南西でいい？");
        assert_eq!(p.open_notes(), 2);
    }

    /// ロールだけの枠・空き枠・人数を変える（docs/specs/party-slots.md）
    #[test]
    fn slots() {
        let book = crate::skill::SkillBook::bundled();
        // ひな形: 8人・4人
        assert_eq!(party_template(8).len(), 8);
        assert_eq!(party_template(4).len(), 4);
        let mut p = Plan::default();
        let mt = p.add_member(Some(SlotRole::Tank));
        let d1 = p.add_member(Some(SlotRole::Dps));
        let caster = p.add_member(Some(SlotRole::Caster));
        let empty = p.add_member(None);
        let m = |p: &Plan, id: &str| p.member(id).unwrap().clone();
        // 置けるスキル: タンクの枠はロールアクション、DPS（どれでも）・空き枠はなし
        let tank_skills: Vec<_> = book.for_member(&m(&p, &mt)).iter().map(|s| s.id.clone()).collect();
        assert!(tank_skills.contains(&"reprisal".to_string()) && tank_skills.contains(&"rampart".to_string()));
        assert!(!tank_skills.iter().any(|s| s.starts_with("drk_")), "ジョブのスキルは出ない");
        assert!(book.for_member(&m(&p, &d1)).is_empty());
        assert!(book.for_member(&m(&p, &empty)).is_empty());
        assert!(book.for_member(&m(&p, &caster)).iter().any(|s| s.id == "addle"));
        assert!(m(&p, &mt).is_tank());
        assert_eq!(m(&p, &mt).job_label(), "タンク（未定）");
        assert_eq!(m(&p, &empty).job_label(), "空き");
        // ジョブが決まっても、ロールアクションの割り当ては残る
        p.add_placement(&mt, "reprisal", 10.0);
        assert_eq!(p.set_member_job(&book, &mt, "DRK"), 0);
        assert!(m(&p, &mt).slot_role.is_none());
        p.add_placement(&mt, "drk_vigil", 20.0);
        // 未定に戻すと、ジョブのスキルだけ消える
        assert_eq!(p.set_member_slot_role(&book, &mt, Some(SlotRole::Tank)), 1);
        assert_eq!(p.placements.len(), 1);
        // 枠を消すと割り当ても消える。最後の1枠は消せない
        p.add_comment(CommentTarget::Member { member: mt.clone(), time: 5.0 }, "A", "挑発");
        // ほかの人がその枠に向けていたスキルは残る
        let cover = p.add_placement(&d1, "whm_aquaveil", 20.0);
        p.placement_mut(&cover).unwrap().target = Some(mt.clone());
        assert!(p.remove_member(&mt));
        assert_eq!((p.placements.len(), &p.placements[0].target), (1, &None));
        assert!(p.comments.is_empty());
        assert!(p.remove_member(&d1) && p.remove_member(&caster));
        assert!(!p.remove_member(&empty), "最後の1枠");
        // slot_role のない書き方（ジョブが決まっている枠）も読める
        let decided: Member = serde_json::from_str(r#"{"id":"m1","name":"MT","job":"PLD"}"#).unwrap();
        assert!(decided.has_job() && decided.slot_role.is_none());
        let undecided: Member = serde_json::from_str(r#"{"id":"m2","name":"D3","job":"","slot_role":"ranged"}"#).unwrap();
        assert_eq!(undecided.role(), Some(crate::job::Role::Ranged));
    }

    /// 保存形式の版: 書くときに入れ、新しすぎる版は読まない
    #[test]
    fn format_version() {
        let p = Plan { title: "t".into(), ..Default::default() };
        let json = p.to_json();
        assert!(json.trim_start().starts_with("{\n  \"format_version\": 1"), "{json}");
        assert_eq!(Plan::from_json(&json).unwrap().title, "t");
        // 版の番号がなければ最初の版として読む
        assert_eq!(format_version_of(&serde_json::json!({ "title": "t" })), 1);
        // 新しすぎる版は読まない
        let newer = json.replacen("\"format_version\": 1", &format!("\"format_version\": {}", FORMAT_VERSION + 1), 1);
        let err = Plan::from_json(&newer).unwrap_err().to_string();
        assert!(err.contains("新しい版のアプリ"), "{err}");
    }

    /// 1つでも変えたら、手つかずではない
    #[test]
    fn only_the_blank_plan_as_made_is_untouched() {
        let blank = || blank_plan(8, "7.5");
        assert!(blank().is_untouched("7.5"));
        assert!(Plan::from_json(&blank().to_json()).unwrap().is_untouched("7.5"), "保存して読み直しても");
        assert!(!blank().is_untouched("7.6"), "別のパッチ");
        assert!(!blank_plan(4, "7.5").is_untouched("7.5"), "4人の枠は、人が作ったもの");
        let changes: [fn(&mut Plan); 4] = [
            |p| p.title = "1層".into(),
            |p| p.members[0].job = "PLD".into(),
            |p| p.members.swap(0, 2),
            // 8人から4人に減らす
            |p| p.members = [0, 2, 4, 5].map(|i| p.members[i].clone()).to_vec(),
        ];
        for change in changes {
            let mut p = blank();
            change(&mut p);
            assert!(!p.is_untouched("7.5"), "{:?}", p.title);
        }
    }
}
