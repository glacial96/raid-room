//! プランとスプレッドシートの表（チェック表。よく使われている軽減表の形）の相互変換。
//!
//! 表は「1行 = ボスの攻撃（すべて）か、攻撃と関係ない時刻」「1列 = メンバーのスキル」。
//! セルはチェックボックスで、**使い始める行**にチェックを入れる（効果が続く行はシートの条件付き書式で塗る）。
//! 対象を選ぶスキル（インターベンションなど）の列は、チェックの代わりに対象のメンバーを選ぶ。
//! シートでは秒単位の時刻は表せない。アプリで置いた時刻は、チェックの行が変わらない限りそのまま残す。
//! 手で入れたチェックは、攻撃の行なら攻撃の1秒前、時刻だけの行ならその時刻に置く。
//! 攻撃の名前・時刻・種類（物理 / 魔法）・区分（全体 / T強）もシートで直せる。行を足すと攻撃が増え、名前を消すと攻撃が消える。
//! フェーズは、始まる行のフェーズの欄に名前を書く。
//!
//! 通信には依存しないので、ここだけでテストできる。

use std::collections::{BTreeMap, HashMap};

use raid_room_core::job::Role;
use raid_room_core::{BossEvent, Comment, CommentTarget, DamageType, Kind, Phase, Plan, SkillBook, Target, format_time};
use serde::{Deserialize, Serialize};

mod comments;
mod edits;
mod kept;
mod whose;

pub use comments::*;
pub use edits::*;
use kept::merge_rows;
pub(crate) use kept::rescue_cells;
pub(crate) use whose::{Line, rehomed, whose};

/// 表の見出し行数。見えるのは上の3行（メンバー名 / アイコン / スキル名）。
/// 4行目からは非表示: 列キー / 効果時間 / 物理の軽減率 / 魔法の軽減率 / 効く相手 / メンバーID（軽減率の式が使う）
pub const HEADER_ROWS: usize = 9;
/// 見えている見出しの行数（固定する行）
pub const VISIBLE_HEADER_ROWS: usize = 3;
/// 列キーの行（0始まり）
pub const KEY_ROW: usize = 3;
/// 左の固定列: ID（非表示） / 書き出したときの値（非表示） / フェーズ / 時間 / ボスの攻撃 / 種類（アイコン） / 種類（物理・魔法のプルダウン） /
/// 区分（全体・T強） / ダメージ / 軽減
pub const FIXED_COLS: usize = 10;
pub const COL_ID: usize = 0;
pub const COL_SNAP: usize = 1;
pub const COL_PHASE: usize = 2;
pub const COL_TIME: usize = 3;
pub const COL_NAME: usize = 4;
pub const COL_TYPE_ICON: usize = 5;
pub const COL_TYPE: usize = 6;
pub const COL_TAG: usize = 7;
pub const COL_DAMAGE: usize = 8;
pub const COL_MITIGATION: usize = 9;
/// 固定列の印（非表示の列キーの行に書く）。人が列を消したり動かしたりしても、印で列を見つける
pub const FIXED_KEYS: [&str; FIXED_COLS] = ["key", "snap", "phase", "time", "name", "type_icon", "type", "tag", "damage", "mitigation"];
/// 手で入れたチェックを攻撃の何秒前に置くか
pub const CHECK_LEAD: f32 = 1.0;
/// 使った直後この秒数以内に攻撃があれば、その攻撃の行に書く
pub const CAST_SNAP: f32 = 1.5;
/// 読み取れなかった行の写しに付ける印（フェーズの欄）
pub const KEPT_ROW_LABEL: &str = "（読み取れなかった行）";
/// 時刻だけの行のID接頭辞
const FREE_PREFIX: &str = "t:";
/// 時刻だけの行の「ボスの攻撃」の欄
pub const FREE_LABEL: &str = "（時刻のみ）";
/// 戦闘前の時刻だけの行の「ボスの攻撃」の欄
pub const PREPULL_LABEL: &str = "（戦闘前）";
/// 戦闘前に使ったものがないときにも出す、戦闘前の行の時刻（カウントダウンの5秒前。シートでチェックを入れられるように）
pub const PREPULL_TIME: f32 = -5.0;

/// 時刻だけの行の「ボスの攻撃」の欄に出す文字
pub fn free_label(time: f32) -> &'static str {
    if time < 0.0 { PREPULL_LABEL } else { FREE_LABEL }
}
/// 区分の欄の値（プルダウン）。空は区分なし
pub const TAG_RAIDWIDE: &str = "全体";
pub const TAG_TANKBUSTER: &str = "T強";
pub const TAG_BOTH: &str = "全体・T強";
pub const TAGS: [&str; 3] = [TAG_RAIDWIDE, TAG_TANKBUSTER, TAG_BOTH];
/// 種類の欄の値（プルダウン）。空は未定
pub const TYPE_PHYSICAL: &str = "物理";
pub const TYPE_MAGIC: &str = "魔法";
pub const TYPE_UNIQUE: &str = "特殊";
pub const TYPES: [&str; 3] = [TYPE_PHYSICAL, TYPE_MAGIC, TYPE_UNIQUE];
/// 「効く相手」の行の値（軽減率の式が使う）
pub const REACH_SELF: u8 = 0;
pub const REACH_PARTY: u8 = 1;
pub const REACH_TARGET: u8 = 2;

#[derive(Debug, Clone)]
pub struct SkillColumn {
    pub member_id: String,
    pub skill_id: String,
    /// 列キー（非表示の3行目に書く）
    pub key: String,
    pub member_label: String,
    pub skill_name: String,
    pub role: Option<Role>,
    /// アイコンのファイル名（FF Logs の画像配信）
    pub icon: Option<String>,
    pub duration: f32,
    pub physical: f32,
    pub magic: f32,
    /// 効く相手（`REACH_*`）
    pub reach: u8,
}

impl SkillColumn {
    /// 対象を選ぶ列（セルはチェックでなく、対象のメンバーの名前）
    pub fn targeted(&self) -> bool {
        self.reach == REACH_TARGET
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Event(String),
    /// 攻撃に結びつかない時刻だけの行
    Free,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub id: String,
    pub time: f32,
    pub kind: RowKind,
}

/// 表のセル
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Checked,
    /// 対象を選ぶ列: 対象のメンバーの名前
    Target(String),
}

impl Cell {
    pub fn is_on(&self) -> bool {
        *self != Cell::Empty
    }
}

/// 行ごとの「書き出したときの値」（隠し列に JSON で書く）。人の編集は、今の値とこれを比べて取り出す
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowSnap {
    /// 列キー → その行に書いた配置
    #[serde(rename = "c", default)]
    pub cells: BTreeMap<String, CellSnap>,
    /// 攻撃の行: 書いたときの攻撃の項目
    #[serde(rename = "e", default, skip_serializing_if = "Option::is_none")]
    pub event: Option<EventSnap>,
    /// フェーズの欄。None は、この項目を持つ前の版が書いた行（フェーズの編集は読まない）
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<PhaseSnap>,
}

/// フェーズの欄に書いたもの。フェーズの始まりでない行は、どちらも空
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseSnap {
    #[serde(rename = "p", default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(rename = "n", default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellSnap {
    /// 配置の ID
    #[serde(rename = "p")]
    pub placement: String,
    /// 対象を選ぶ列: 書いたときの対象（メンバーID）
    #[serde(rename = "t", default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventSnap {
    #[serde(rename = "t")]
    pub time: f32,
    #[serde(rename = "n")]
    pub name: String,
    /// 区分の欄に書いた値
    #[serde(rename = "g", default)]
    pub tag: String,
    /// 種類の隠し列に書いた値
    #[serde(rename = "y", default)]
    pub damage_type: String,
}

/// 書き出す表の中身
#[derive(Debug, Clone)]
pub struct Table {
    pub columns: Vec<SkillColumn>,
    pub rows: Vec<Row>,
    /// rows × columns のセル
    pub cells: Vec<Vec<Cell>>,
    /// 配置ID → (行ID, 列キー)
    pub placement_cell: HashMap<String, (String, String)>,
    /// 行ごとの、そこから始まるフェーズ（始まりでない行は空）
    pub phases: Vec<PhaseSnap>,
    /// 行ごとの「書き出したときの値」（`RowSnap` の JSON）
    pub snapshots: Vec<String>,
}

pub fn column_key(member_id: &str, skill_id: &str) -> String {
    format!("{member_id}|{skill_id}")
}

pub fn member_label(plan: &Plan, member_id: &str) -> String {
    plan.member(member_id).map(|m| format!("{} {}", m.name, m.job_label())).unwrap_or_default()
}

fn free_row_id(t: f32) -> String {
    format!("{FREE_PREFIX}{}", (t * 10.0).round() / 10.0)
}

fn tenth(t: f32) -> f32 {
    (t * 10.0).round() / 10.0
}

/// 区分の欄の値
pub fn tag_text(raidwide: bool, tankbuster: bool) -> &'static str {
    match (raidwide, tankbuster) {
        (true, true) => TAG_BOTH,
        (true, false) => TAG_RAIDWIDE,
        (false, true) => TAG_TANKBUSTER,
        (false, false) => "",
    }
}

/// 区分の欄の値を（全体, T強）に。読めなければ None
pub fn parse_tag(s: &str) -> Option<(bool, bool)> {
    let s = s.trim();
    match s {
        "" => Some((false, false)),
        _ if s == TAG_BOTH || s == "T強・全体" => Some((true, true)),
        _ if s == TAG_RAIDWIDE => Some((true, false)),
        _ if s == TAG_TANKBUSTER => Some((false, true)),
        _ => None,
    }
}

/// 種類の欄の値
pub fn damage_type_key(t: DamageType) -> &'static str {
    match t {
        DamageType::Physical => TYPE_PHYSICAL,
        DamageType::Magic => TYPE_MAGIC,
        DamageType::Unique => TYPE_UNIQUE,
        DamageType::Unknown => "",
    }
}

/// 種類の欄の値を読む。読めなければ None
pub fn parse_damage_type(s: &str) -> Option<DamageType> {
    match s.trim() {
        TYPE_PHYSICAL => Some(DamageType::Physical),
        TYPE_MAGIC => Some(DamageType::Magic),
        TYPE_UNIQUE => Some(DamageType::Unique),
        "" => Some(DamageType::Unknown),
        _ => None,
    }
}

fn event_snap(e: &BossEvent) -> EventSnap {
    EventSnap {
        time: e.time,
        name: e.name.clone(),
        tag: tag_text(e.raidwide, e.tankbuster).into(),
        damage_type: damage_type_key(e.damage_type).into(),
    }
}

/// 配置を書く行（使い始める行）を決める。
///
/// シートでは、チェックを入れた行の時刻に使ったものとして、効果が続く行を塗り、軽減率を計算する。
/// そこで、**効果がかかる全体攻撃・T強の組がアプリと同じになる行**を選ぶ（シートの軽減率がアプリと一致する）。
/// 候補は順に、使った直後（`CAST_SNAP` 秒以内）の攻撃の行、使った時刻より前の最後の攻撃の行、次の攻撃の行。
/// どれも組が変わってしまうときは None（その時刻だけの行を作る）。
fn cast_row<'a>(events: &[&'a BossEvent], strong: &[f32], t: f32, duration: f32) -> Option<&'a BossEvent> {
    let covered = |t0: f32| -> Vec<i64> {
        strong
            .iter()
            .filter(|e| **e >= t0 - 0.05 && **e < t0 + duration + raid_room_core::analysis::APPLY_DELAY)
            .map(|e| (e * 10.0).round() as i64)
            .collect()
    };
    let actual = covered(t);
    let next = events.iter().find(|e| e.time >= t - 0.05);
    let prev = events.iter().rev().find(|e| e.time <= t + 0.05);
    let snap = next.filter(|e| e.time - t <= CAST_SNAP);
    [snap, prev, next].into_iter().flatten().find(|e| covered(e.time) == actual).copied()
}

/// プランから表を作る。行は攻撃すべてと、攻撃に結びつかない使用の時刻。
pub fn build_table(plan: &Plan, book: &SkillBook) -> Table {
    let mut columns = Vec::new();
    for m in &plan.members {
        let label = member_label(plan, &m.id);
        for s in book.for_member(m) {
            columns.push(SkillColumn {
                member_id: m.id.clone(),
                skill_id: s.id.clone(),
                key: column_key(&m.id, &s.id),
                member_label: label.clone(),
                skill_name: s.name.clone(),
                role: m.role(),
                icon: s.icon_file(),
                duration: s.duration,
                // シートの式で数える軽減率。アプリと同じく、軽減は数え、無敵は 100%、バリア・回復・バフは数えない
                physical: match s.kind {
                    Kind::Mit => s.physical,
                    Kind::Invuln => 100.0,
                    _ => 0.0,
                },
                magic: match s.kind {
                    Kind::Mit => s.magic,
                    Kind::Invuln => 100.0,
                    _ => 0.0,
                },
                reach: match s.target {
                    Target::Single => REACH_TARGET,
                    t if t.is_party_wide() => REACH_PARTY,
                    _ => REACH_SELF,
                },
            });
        }
    }
    let col_index: HashMap<&str, usize> = columns.iter().enumerate().map(|(i, c)| (c.key.as_str(), i)).collect();

    let mut events: Vec<&BossEvent> = plan.events.iter().collect();
    events.sort_by(|a, b| a.time.total_cmp(&b.time));
    let strong: Vec<f32> = events.iter().filter(|e| e.raidwide || e.tankbuster).map(|e| e.time).collect();

    // 行: 攻撃はすべて
    let mut rows: BTreeMap<(i64, String), Row> = BTreeMap::new();
    let key_of = |t: f32, id: &str| ((t * 10.0).round() as i64, id.to_string());
    for e in &plan.events {
        rows.insert(key_of(e.time, &e.id), Row { id: e.id.clone(), time: e.time, kind: RowKind::Event(e.id.clone()) });
    }
    // チェックの入るセル（行ID, 列キー）→ 配置。チェックボックスなので1つのセルに1回だけ。
    // 同じセルに2回目が来たら（チャージのあるスキルなど）、時刻だけの行に書く
    let mut taken: HashMap<(String, String), &raid_room_core::plan::Placement> = HashMap::new();
    let mut placement_cell = HashMap::new();
    let mut placements: Vec<_> = plan.placements.iter().collect();
    placements.sort_by(|a, b| a.time.total_cmp(&b.time));
    for p in placements {
        let key = column_key(&p.member_id, &p.skill_id);
        if !col_index.contains_key(key.as_str()) {
            continue;
        }
        let duration = book.get(&p.skill_id).map(|s| s.duration).unwrap_or(0.0);
        let on_event =
            cast_row(&events, &strong, p.time, duration).map(|e| e.id.clone()).filter(|id| !taken.contains_key(&(id.clone(), key.clone())));
        let row_id = match on_event {
            Some(id) => id,
            None => {
                let id = free_row_id(p.time);
                rows.entry(key_of(p.time, &id)).or_insert_with(|| Row { id: id.clone(), time: p.time, kind: RowKind::Free });
                id
            }
        };
        taken.insert((row_id.clone(), key.clone()), p);
        placement_cell.insert(p.id.clone(), (row_id, key));
    }
    // 戦闘前の行（流行の形のカウントダウンの行）。戦闘前に使ったものがなければ、空の行を1つ出す
    if !rows.values().any(|r| r.time < 0.0) {
        let id = free_row_id(PREPULL_TIME);
        rows.insert(key_of(PREPULL_TIME, &id), Row { id, time: PREPULL_TIME, kind: RowKind::Free });
    }
    let rows: Vec<Row> = rows.into_values().collect();
    let name_of = |id: &str| plan.member(id).map(|m| m.name.clone()).unwrap_or_default();
    let cells = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|col| match taken.get(&(row.id.clone(), col.key.clone())) {
                    None => Cell::Empty,
                    Some(p) if col.targeted() => Cell::Target(name_of(p.target.as_deref().unwrap_or(&p.member_id))),
                    Some(_) => Cell::Checked,
                })
                .collect()
        })
        .collect();
    let mut current: Option<&str> = None;
    let phases: Vec<PhaseSnap> = rows
        .iter()
        .map(|r| {
            let phase = plan.phase_at(r.time);
            let started = phase.filter(|p| current != Some(p.id.as_str()));
            current = phase.map(|p| p.id.as_str());
            started.map(|p| PhaseSnap { id: p.id.clone(), name: p.name.clone() }).unwrap_or_default()
        })
        .collect();
    let snapshots = rows
        .iter()
        .zip(&phases)
        .map(|(r, phase)| {
            let mut snap = RowSnap { event: plan.event(&r.id).map(event_snap), phase: Some(phase.clone()), ..Default::default() };
            for col in &columns {
                if let Some(p) = taken.get(&(r.id.clone(), col.key.clone())) {
                    let target = col.targeted().then(|| p.target.clone().unwrap_or_else(|| p.member_id.clone()));
                    snap.cells.insert(col.key.clone(), CellSnap { placement: p.id.clone(), target });
                }
            }
            serde_json::to_string(&snap).unwrap_or_default()
        })
        .collect();
    Table { columns, rows, cells, placement_cell, phases, snapshots }
}

/// 「書き出したときの値」を読む。読めなければ None（空の行も JSON の `{}` で書くので、空の値は読めないとみなす）
pub fn parse_snapshot(s: &str) -> Option<RowSnap> {
    serde_json::from_str(s.trim()).ok()
}

// ─── 読み込み ───

/// スプレッドシートのセルの値（UNFORMATTED_VALUE で取得したもの）
pub type Grid = Vec<Vec<serde_json::Value>>;

pub fn cell_str(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.trim().to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '＋' => '+',
            '－' | '−' | 'ー' => '-',
            '．' => '.',
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            '：' => ':',
            _ => c,
        })
        .collect()
}

/// 時刻のセルの値を秒に。文字列は「1:23」形式、数値は秒。
/// スプレッドシートが「1:23」を時刻（1時間23分＝日の割合）として数値にした場合は、
/// 入力した人の意図（1分23秒）に戻す。
pub fn time_value(v: &serde_json::Value) -> Option<f32> {
    match v {
        serde_json::Value::Number(n) => {
            let f = n.as_f64()?;
            Some(if f.abs() < 1.0 && f.fract() != 0.0 { (f * 1440.0 * 10.0).round() / 10.0 } else { f } as f32)
        }
        _ => parse_time(&cell_str(v)),
    }
}

/// 「1:23.5」「-0:10」「83.5」を秒に。
pub fn parse_time(s: &str) -> Option<f32> {
    let s = normalize(s.trim());
    if s.is_empty() {
        return None;
    }
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b.to_string()),
        None => (false, s.clone()),
    };
    let v = match body.split_once(':') {
        Some((m, sec)) => m.parse::<f32>().ok()? * 60.0 + sec.parse::<f32>().ok()?,
        None => body.parse::<f32>().ok()?,
    };
    Some(if neg { -v } else { v })
}

// ─── 担当タブ（メンバーごとの使用順） ───

/// 担当タブの1行: 時刻、スキルの正式名称、そのスキルで受ける攻撃の名前（分かれば）
#[derive(Debug, Clone, PartialEq)]
pub struct DutyRow {
    pub time: f32,
    pub skill: String,
    pub attack: String,
}

/// メンバーごとの使用順（メンバーの並び順、各メンバーの中は時刻順）。
/// 攻撃は、スキルの効果中（短いものは3秒まで）に来る最初の攻撃。全体攻撃・T強を優先する
pub fn duty_rows(plan: &Plan, book: &SkillBook) -> Vec<(String, Vec<DutyRow>)> {
    plan.members
        .iter()
        .map(|m| {
            let mut uses: Vec<_> = plan.placements.iter().filter(|p| p.member_id == m.id).collect();
            uses.sort_by(|a, b| a.time.total_cmp(&b.time));
            let rows = uses
                .into_iter()
                .filter_map(|p| {
                    let skill = book.get(&p.skill_id)?;
                    let attack = raid_room_core::attack_for(plan, book, p).map(|e| e.name.clone()).unwrap_or_default();
                    Some(DutyRow { time: p.time, skill: skill.name.clone(), attack })
                })
                .collect();
            (m.id.clone(), rows)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use raid_room_core::{DamageType, Member};
    use serde_json::json;

    fn plan() -> Plan {
        let mut p = Plan {
            title: "t".into(),
            members: vec![Member::with_job("m1", "MT", "PLD"), Member::with_job("m2", "H1", "WHM")],
            ..Default::default()
        };
        p.events.push(BossEvent {
            id: "e1".into(),
            time: 20.0,
            name: "全体攻撃A".into(),
            damage_type: DamageType::Magic,
            raidwide: true,
            tankbuster: false,
            memo: String::new(),
            hits: None,
            max_damage: None,
            party_damage: None,
            tank_damage: None,
        });
        p.events.push(BossEvent {
            id: "e2".into(),
            time: 50.0,
            name: "小技".into(),
            damage_type: DamageType::Physical,
            raidwide: false,
            tankbuster: false,
            memo: String::new(),
            hits: None,
            max_damage: None,
            party_damage: None,
            tank_damage: None,
        });
        p.add_placement("m1", "rampart", 18.0);
        p.add_placement("m1", "rampart", 120.0);
        p.add_placement("m2", "whm_temperance", 20.0);
        p
    }

    /// 表をスプレッドシートのグリッドの形にする（テスト用。時刻はシートと同じく 秒/1440 の数値）
    fn to_grid(t: &Table) -> Grid {
        let mut g: Grid = vec![vec![json!(""); FIXED_COLS + t.columns.len()]; HEADER_ROWS];
        for (ci, k) in FIXED_KEYS.iter().enumerate() {
            g[KEY_ROW][ci] = json!(k);
        }
        for (ci, c) in t.columns.iter().enumerate() {
            g[KEY_ROW][FIXED_COLS + ci] = json!(c.key);
            g[KEY_ROW + 4][FIXED_COLS + ci] = json!(c.reach);
        }
        for (ri, r) in t.rows.iter().enumerate() {
            let mut row = vec![json!(""); FIXED_COLS];
            row[COL_ID] = json!(r.id);
            row[COL_SNAP] = json!(t.snapshots[ri]);
            row[COL_TIME] = json!(r.time as f64 / 1440.0);
            if let Some(e) = parse_snapshot(&t.snapshots[ri]).unwrap().event {
                row[COL_NAME] = json!(e.name);
                row[COL_TAG] = json!(e.tag);
                row[COL_TYPE] = json!(e.damage_type);
            } else {
                row[COL_NAME] = json!(free_label(r.time));
            }
            row[COL_PHASE] = json!(t.phases[ri].name);
            row.extend(t.cells[ri].iter().map(|v| match v {
                Cell::Empty => json!(false),
                Cell::Checked => json!(true),
                Cell::Target(n) => json!(n),
            }));
            g.push(row);
        }
        g
    }

    fn col(t: &Table, key: &str) -> usize {
        t.columns.iter().position(|c| c.key == key).unwrap()
    }

    /// 書き出してそのまま読むと、何も変わらない
    fn unchanged(p: &Plan) {
        let book = SkillBook::bundled();
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &to_grid(&build_table(p, &book))).unwrap();
        assert_eq!(e, SheetEdits::default());
        assert_eq!(q.to_json(), p.to_json());
    }

    #[test]
    fn builds_rows_and_cells() {
        let p = plan();
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        // 攻撃はすべて行になる（小技 e2 も）。
        // 18秒のランパート（20秒）は 20秒の全体攻撃にかかるので、その行に書いても同じ（次の攻撃の行）。
        // 120秒のランパートは、前の攻撃（50秒）の行に書いても、かかる全体攻撃は同じ（なし）
        let ids: Vec<&str> = t.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["t:-5", "e1", "e2"], "戦闘前の行が先頭に1つ");
        let rampart = col(&t, "m1|rampart");
        assert!(t.cells[1][rampart].is_on());
        assert!(t.cells[2][rampart].is_on());
        assert!(t.cells[1][col(&t, "m2|whm_temperance")].is_on());
        let c = &t.columns[rampart];
        assert_eq!(c.duration, 20.0);
        assert_eq!(c.reach, REACH_SELF);
        assert!(c.icon.is_some());
        // 行ごとの「書き出したときの値」
        let s0 = parse_snapshot(&t.snapshots[1]).unwrap();
        assert_eq!(s0.cells.len(), 2);
        assert_eq!(s0.event.unwrap().tag, TAG_RAIDWIDE);
        let s1 = parse_snapshot(&t.snapshots[2]).unwrap();
        assert_eq!(s1.cells["m1|rampart"].placement, "p2");
        // JSON でない値は読めない
        assert!(parse_snapshot("m1|rampart=p2").is_none());
        unchanged(&p);
    }

    /// ジョブ未定の枠はロールアクションの列だけ、空き枠は列なし。往復しても変わらない
    #[test]
    fn undecided_slots() {
        let mut p = plan();
        let book = SkillBook::bundled();
        let tank = p.add_member("ST", Some(raid_room_core::SlotRole::Tank));
        p.add_member("D4", None);
        p.add_placement(&tank, "reprisal", 19.0);
        let t = build_table(&p, &book);
        let st_cols: Vec<&str> = t.columns.iter().filter(|c| c.member_id == tank).map(|c| c.skill_id.as_str()).collect();
        assert!(st_cols.contains(&"reprisal") && !st_cols.iter().any(|s| s.starts_with("pld_")));
        assert_eq!(t.columns.iter().find(|c| c.member_id == tank).unwrap().member_label, "ST タンク（未定）");
        assert!(!t.columns.iter().any(|c| p.member(&c.member_id).is_some_and(|m| m.name == "D4")));
        unchanged(&p);
    }

    /// 同じセルに2回目が来たら、時刻だけの行に書く（チェックボックスは1回しか表せない）
    #[test]
    fn second_use_in_the_same_cell_gets_its_own_row() {
        let mut p = plan();
        let book = SkillBook::bundled();
        p.add_placement("m1", "rampart", 55.0); // 120秒と同じ行（50秒の攻撃の行）になる
        let t = build_table(&p, &book);
        assert!(t.rows.iter().any(|r| r.id == "t:120" || r.id == "t:55"));
        unchanged(&p);
    }

    #[test]
    fn hand_edits_are_applied_once() {
        let p = plan();
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        let mut grid = to_grid(&t);
        let rampart = FIXED_COLS + col(&t, "m1|rampart");
        let temperance = FIXED_COLS + col(&t, "m2|whm_temperance");
        // 行: 0 = 戦闘前、1 = 全体攻撃（20秒）、2 = 小技（50秒）
        grid[HEADER_ROWS + 1][rampart] = json!(false); // 18秒のランパートを外す
        grid[HEADER_ROWS + 1][temperance] = json!(false);
        grid[HEADER_ROWS + 2][temperance] = json!(true); // 小技の行に足す → 49秒
        // 手で足した行（IDなし、時間あり。シートが「3:00」を 180/1440 にしたもの）
        let mut row = vec![json!(""); grid[0].len()];
        row[COL_TIME] = json!(180.0 / 1440.0);
        row[rampart] = json!(true);
        grid.push(row);
        // チェックしていない空行は無視する
        grid.push(
            vec![json!(false); grid[0].len()].into_iter().enumerate().map(|(i, v)| if i < FIXED_COLS { json!("") } else { v }).collect(),
        );
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert_eq!((e.added, e.removed), (2, 2));
        let times = |q: &Plan, s: &str| {
            let mut v: Vec<f32> = q.placements.iter().filter(|x| x.skill_id == s).map(|x| x.time).collect();
            v.sort_by(f32::total_cmp);
            v
        };
        assert_eq!(times(&q, "rampart"), vec![120.0, 180.0]);
        assert_eq!(times(&q, "whm_temperance"), vec![49.0]);
        // 同じ表をもう一度当てても、何も変わらない（同期が途中で止まったとき）
        let before = q.to_json();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!((e.added, e.removed), (0, 0));
        assert_eq!(q.to_json(), before);
    }

    #[test]
    fn rows_are_found_by_id_and_broken_views_are_refused() {
        let p = plan();
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        // 行を並べ替えても、列を足しても読める
        let mut grid = to_grid(&t);
        grid[HEADER_ROWS..].reverse();
        for r in grid.iter_mut() {
            r.push(json!("メモ"));
        }
        let mut q = p.clone();
        assert_eq!(apply_grid_edits(&mut q, &grid).unwrap(), SheetEdits::default());
        // スキルの列を消しても、外したとは数えない
        let rampart = FIXED_COLS + col(&t, "m1|rampart");
        let mut grid = to_grid(&t);
        for r in grid.iter_mut() {
            r.remove(rampart);
        }
        let mut q = p.clone();
        assert_eq!(apply_grid_edits(&mut q, &grid).unwrap().removed, 0);
        // 行ごとコピーして ID が2つ: 直していなければ、足さずに知らせる
        let mut grid = to_grid(&t);
        let dup = grid[HEADER_ROWS + 1].clone();
        grid.push(dup);
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!(e.warnings.len(), 1);
        assert_eq!(q.to_json(), p.to_json());
        // 隠し列を消した: 印が見つからず、タブごと読まない
        let mut grid = to_grid(&t);
        for r in grid.iter_mut() {
            r.remove(COL_SNAP);
        }
        assert!(apply_grid_edits(&mut p.clone(), &grid).is_err());
        // チェックボックスでない値は読まずに知らせる
        let mut grid = to_grid(&t);
        grid[HEADER_ROWS + 2][rampart] = json!("-2");
        let e = apply_grid_edits(&mut p.clone(), &grid).unwrap();
        assert_eq!(e.warnings.len(), 1);
        assert_eq!(e.removed, 0, "読めないセルは外したとは数えない");
    }

    /// 読み取れなかった書き込みは、取り込まずに「残すもの」として返す（作り直しても消さない）
    #[test]
    fn unreadable_input_is_kept() {
        let p = plan();
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        let rampart = FIXED_COLS + col(&t, "m1|rampart");
        let temperance = FIXED_COLS + col(&t, "m2|whm_temperance");
        let mut grid = to_grid(&t);
        // 攻撃の行のチェック欄に文字
        grid[HEADER_ROWS + 2][temperance] = json!("-2");
        // 時間が読めない行（人が足した）
        let mut row = vec![json!(""); grid[0].len()];
        row[COL_TIME] = json!("あとで");
        row[rampart] = json!(true);
        grid.push(row);
        // 時間は読めるが、文字の混じった行: チェックは取り込み、文字だけ残す
        let mut row = vec![json!(""); grid[0].len()];
        row[COL_TIME] = json!(200.0 / 1440.0);
        row[rampart] = json!(true);
        row[temperance] = json!("早め");
        grid.push(row);
        // 行ごとコピー
        let dup = grid[HEADER_ROWS + 1].clone();
        grid.push(dup);
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!(e.added, 1, "200秒のランパートだけ");
        assert_eq!(e.kept.len(), 4, "{:?}", e.kept);
        assert!(
            matches!(&e.kept[0], Kept::Cell { row_id, key, value, .. } if row_id == "e2" && key == "m2|whm_temperance" && value == "-2")
        );
        assert!(
            matches!(&e.kept[1], Kept::Row { time_text, cells, .. } if time_text == "あとで" && cells == &vec![("m1|rampart".to_string(), "TRUE".to_string())])
        );
        assert!(
            matches!(&e.kept[2], Kept::Row { time_text, cells, .. } if time_text.is_empty() && cells == &vec![("m2|whm_temperance".to_string(), "早め".to_string())])
        );
        // コピーの写しは時間を空にする（次の同期で足されないように）
        let Kept::Row { time_text, name, cells, .. } = &e.kept[3] else { panic!() };
        assert_eq!((time_text.as_str(), name), ("", &p.events[0].name));
        assert_eq!(cells.iter().filter(|c| c.0.contains('|')).count(), 2, "チェック。ほかに種類");
    }

    /// 対象を選ぶ列: セルは対象の名前。選び直すと対象が変わり、外すと消える
    #[test]
    fn targeted_skills_carry_their_target() {
        let mut p = plan();
        let book = SkillBook::bundled();
        let st = p.add_member("ST", None);
        p.members.iter_mut().find(|m| m.id == st).unwrap().job = "WAR".into();
        let aq = p.add_placement("m2", "whm_aquaveil", 19.0);
        p.placement_mut(&aq).unwrap().target = Some("m1".into());
        p.add_placement("m2", "whm_aquaveil", 48.0); // 対象なし（自分）
        let t = build_table(&p, &book);
        let c = col(&t, "m2|whm_aquaveil");
        assert!(t.columns[c].targeted());
        assert_eq!(t.cells[1][c], Cell::Target("MT".into()));
        assert_eq!(t.cells[2][c], Cell::Target("H1".into()));
        unchanged(&p);
        // 1つ目を ST に、2つ目を外す、3つ目（新しく）を MT に
        let mut grid = to_grid(&t);
        grid[HEADER_ROWS + 1][FIXED_COLS + c] = json!("ST");
        grid[HEADER_ROWS + 2][FIXED_COLS + c] = json!("");
        let mut row = vec![json!(""); grid[0].len()];
        row[COL_TIME] = json!(90.0 / 1440.0);
        row[FIXED_COLS + c] = json!("MT");
        grid.push(row);
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert_eq!((e.added, e.removed, e.changed), (1, 1, 1));
        let aqs: Vec<(f32, Option<&str>)> =
            q.placements.iter().filter(|x| x.skill_id == "whm_aquaveil").map(|x| (x.time, x.target.as_deref())).collect();
        assert_eq!(aqs, vec![(19.0, Some(st.as_str())), (90.0, Some("m1"))]);
        // もう一度当てても同じ
        let before = q.to_json();
        apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!(q.to_json(), before);
        // メンバーの名前でない値は読まずに残す
        let mut grid = to_grid(&t);
        grid[HEADER_ROWS + 1][FIXED_COLS + c] = json!("だれか");
        let e = apply_grid_edits(&mut p.clone(), &grid).unwrap();
        assert_eq!((e.warnings.len(), e.removed, e.kept.len()), (1, 0, 1));
    }

    /// 攻撃の名前・時刻・区分を直す、名前を消すと消える、行を足すと増える
    #[test]
    fn attack_edits_are_applied() {
        let p = plan();
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        let mut grid = to_grid(&t);
        // 全体攻撃A（20秒）: 名前と時刻（25秒）を直す。その行のランパート（18秒）・テンパランス（20秒）も 5秒動く
        grid[HEADER_ROWS + 1][COL_NAME] = json!("全体攻撃B");
        grid[HEADER_ROWS + 1][COL_TIME] = json!(25.0 / 1440.0);
        // 小技（50秒）: T強の魔法にする
        grid[HEADER_ROWS + 2][COL_TAG] = json!(TAG_TANKBUSTER);
        grid[HEADER_ROWS + 2][COL_TYPE] = json!(TYPE_MAGIC);
        // 新しい攻撃（1:30、全体）とチェック
        let rampart = FIXED_COLS + col(&t, "m1|rampart");
        let mut row = vec![json!(""); grid[0].len()];
        row[COL_TIME] = json!("1:30");
        row[COL_NAME] = json!("新しい攻撃");
        row[COL_TYPE] = json!(TYPE_PHYSICAL);
        row[COL_TAG] = json!(TAG_RAIDWIDE);
        row[rampart] = json!(true);
        grid.push(row);
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert_eq!((e.added, e.removed, e.changed), (2, 0, 2));
        let a = q.event("e1").unwrap();
        assert_eq!((a.name.as_str(), a.time), ("全体攻撃B", 25.0));
        let b = q.event("e2").unwrap();
        assert!(b.tankbuster && !b.raidwide && b.damage_type == DamageType::Magic);
        let n = q.events.iter().find(|e| e.name == "新しい攻撃").unwrap();
        assert!(n.raidwide && n.time == 90.0 && n.damage_type == DamageType::Physical);
        let times = |q: &Plan, s: &str| {
            let mut v = q.placements.iter().filter(|x| x.skill_id == s).map(|x| x.time).collect::<Vec<_>>();
            v.sort_by(f32::total_cmp);
            v
        };
        assert_eq!(times(&q, "rampart"), vec![23.0, 89.0, 120.0]);
        assert_eq!(times(&q, "whm_temperance"), vec![25.0]);
        // もう一度当てても同じ（同期が途中で止まったとき）
        let before = q.to_json();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!((e.added, e.removed, e.changed), (0, 0, 0));
        assert_eq!(q.to_json(), before);
        // 名前を消すと攻撃が消える。スキルは残る
        let mut grid = to_grid(&t);
        grid[HEADER_ROWS + 2][COL_NAME] = json!("");
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!(e.removed, 1);
        assert!(q.event("e2").is_none() && q.placements.len() == 3);
    }

    /// 戦闘前の行: 戦闘前に使ったものがなくても1行出し、チェックすると戦闘前（-5秒）に使ったことになる
    #[test]
    fn prepull_row_takes_checks() {
        let p = plan();
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        assert_eq!((t.rows[0].id.as_str(), t.rows[0].time), ("t:-5", PREPULL_TIME));
        let mut grid = to_grid(&t);
        assert_eq!(grid[HEADER_ROWS][COL_NAME], json!(PREPULL_LABEL));
        let rampart = FIXED_COLS + col(&t, "m1|rampart");
        grid[HEADER_ROWS][rampart] = json!(true);
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!((e.added, e.removed, e.changed), (1, 0, 0), "見出しの文字は攻撃にならない");
        assert!(q.placements.iter().any(|x| x.skill_id == "rampart" && x.time == PREPULL_TIME));
        // 戦闘前に使ったものがあれば、その時刻の行だけ（空の -5秒の行は足さない）
        let mut r = p.clone();
        r.add_placement("m1", "rampart", -12.0);
        let t = build_table(&r, &book);
        let pre: Vec<f32> = t.rows.iter().filter(|x| x.time < 0.0).map(|x| x.time).collect();
        assert_eq!(pre, vec![-12.0]);
        unchanged(&r);
    }

    /// 時刻だけの行に名前を書くと、その時刻の攻撃になる。時間の読めない攻撃の行は残す
    #[test]
    fn naming_a_time_only_row_adds_an_attack() {
        let mut p = plan();
        p.add_placement("m1", "rampart", 55.0); // 120秒と同じセルになるので、どちらかが時刻だけの行に
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        let free = t.rows.iter().position(|r| r.kind == RowKind::Free && r.time >= 0.0).unwrap();
        let free_time = t.rows[free].time;
        let mut grid = to_grid(&t);
        grid[HEADER_ROWS + free][COL_NAME] = json!("ギミック");
        let mut row = vec![json!(""); grid[0].len()];
        row[COL_TIME] = json!("あとで");
        row[COL_NAME] = json!("名前だけ");
        grid.push(row);
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        assert_eq!(e.added, 1);
        assert!(q.events.iter().any(|e| e.name == "ギミック" && e.time == free_time));
        assert!(matches!(&e.kept[0], Kept::Row { time_text, name, .. } if time_text == "あとで" && name == "名前だけ"));
    }

    /// フェーズの欄: 名前を直す・途中の行に書いて始める・消す・別の行に移す
    #[test]
    fn phase_edits_are_applied() {
        let mut p = plan();
        p.add_event("攻撃C", 80.0, DamageType::Magic);
        p.phases.push(Phase { id: "x1".into(), name: "P1".into(), start: 0.0 });
        p.phases.push(Phase { id: "x2".into(), name: "P2".into(), start: 45.0 });
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        // 行: 0 = 戦闘前、1 = 20秒、2 = 50秒、3 = 80秒
        let shown: Vec<&str> = t.phases.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(shown, ["", "P1", "P2", ""]);
        unchanged(&p);
        // 書いた内容を当てた結果（ID, 名前, 始まり）と件数。2回当てても同じことも確かめる
        let run = |edits: &[(usize, &str)]| {
            let mut grid = to_grid(&t);
            for (r, v) in edits {
                grid[HEADER_ROWS + r][COL_PHASE] = json!(v);
            }
            let mut q = p.clone();
            let e = apply_grid_edits(&mut q, &grid).unwrap();
            assert!(e.warnings.is_empty(), "{:?}", e.warnings);
            let once = q.to_json();
            let again = apply_grid_edits(&mut q, &grid).unwrap();
            assert_eq!((again.added, again.removed, again.changed), (0, 0, 0));
            assert_eq!(q.to_json(), once);
            let v: Vec<(String, String, f32)> = q.phases.iter().map(|x| (x.id.clone(), x.name.clone(), x.start)).collect();
            (v, (e.added, e.removed, e.changed))
        };
        let ph = |id: &str, name: &str, start: f32| (id.to_string(), name.to_string(), start);
        // 名前を直しても、始まり（攻撃の時刻とは違う 45秒）は変わらない
        assert_eq!(run(&[(2, "後半")]), (vec![ph("x1", "P1", 0.0), ph("x2", "後半", 45.0)], (0, 0, 1)));
        // 途中の行に書くと、そこから新しいフェーズ
        let (v, n) = run(&[(3, "P3")]);
        assert_eq!((v.len(), v[2].1.as_str(), v[2].2, n), (3, "P3", 80.0, (1, 0, 0)));
        // 消すと、前のフェーズに含まれる
        assert_eq!(run(&[(2, "")]), (vec![ph("x1", "P1", 0.0)], (0, 1, 0)));
        // 別の行に移す（ID は同じまま）。前の行に書き足しても、始まりが早まるだけ
        assert_eq!(run(&[(2, ""), (3, "P2")]), (vec![ph("x1", "P1", 0.0), ph("x2", "P2", 80.0)], (0, 0, 1)));
        assert_eq!(run(&[(1, ""), (0, "P1")]).0[0], ph("x1", "P1", -5.0));
        // 同じ名前で下まで埋めても、増えない
        assert_eq!(run(&[(3, "P2")]).1, (0, 0, 0));
    }

    /// フェーズ: 足した行にも書ける。直した時刻から始まる。前の版が書いた行のフェーズは読まない
    #[test]
    fn phases_on_new_rows_and_old_snapshots() {
        let mut p = plan();
        p.phases.push(Phase { id: "x1".into(), name: "P1".into(), start: 0.0 });
        let book = SkillBook::bundled();
        let t = build_table(&p, &book);
        let mut grid = to_grid(&t);
        grid[HEADER_ROWS + 2][COL_PHASE] = json!("P2");
        grid[HEADER_ROWS + 2][COL_TIME] = json!(55.0 / 1440.0);
        for (time, phase) in [("2:00", "P3"), ("あとで", "P4"), ("3:00", KEPT_ROW_LABEL)] {
            let mut row = vec![json!(""); grid[0].len()];
            row[COL_TIME] = json!(time);
            row[COL_PHASE] = json!(phase);
            grid.push(row);
        }
        let mut q = p.clone();
        let e = apply_grid_edits(&mut q, &grid).unwrap();
        let v: Vec<(&str, f32)> = q.phases.iter().map(|x| (x.name.as_str(), x.start)).collect();
        assert_eq!(v, [("P1", 0.0), ("P2", 55.0), ("P3", 120.0)]);
        assert!(matches!(&e.kept[..], [Kept::Row { phase, .. }, Kept::Row { time_text, .. }] if phase == "P4" && time_text == "3:00"));
        // 前の版の行
        let mut grid = to_grid(&t);
        for r in grid.iter_mut().skip(HEADER_ROWS) {
            let mut s = parse_snapshot(r[COL_SNAP].as_str().unwrap()).unwrap();
            s.phase = None;
            r[COL_SNAP] = json!(serde_json::to_string(&s).unwrap());
        }
        unchanged(&p);
        let mut q = p.clone();
        assert_eq!(apply_grid_edits(&mut q, &grid).unwrap(), SheetEdits::default());
        assert_eq!(q.to_json(), p.to_json());
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("1:23.5"), Some(83.5));
        assert_eq!(parse_time("-0:10"), Some(-10.0));
        // スプレッドシートが「3:00」を3時間（0.125日）にした場合
        assert_eq!(time_value(&json!(0.125)), Some(180.0));
        assert_eq!(time_value(&json!(95)), Some(95.0));
        assert_eq!(a1_col(0), "A");
        assert_eq!(a1_col(27), "AB");
    }

    /// コメントのタブの形（見出し・見えている列・隠し列）にする（テスト用）
    fn comment_grid(p: &Plan) -> Grid {
        let book = SkillBook::bundled();
        let mut g: Grid = vec![COMMENT_HEADERS.iter().chain(COMMENT_SNAP_HEADERS.iter()).map(|h| json!(h)).collect()];
        for c in &p.comments {
            let r = comment_row(p, &book, c);
            let mut row: Vec<serde_json::Value> = r.iter().map(|x| json!(x)).collect();
            row.extend([json!(r[1]), json!(r[2]), json!(r[4]), json!(r[5])]);
            g.push(row);
        }
        g
    }

    fn with_comments() -> Plan {
        let mut p = plan();
        p.add_comment(CommentTarget::Event("e1".into()), "A", "散開");
        let c = p.add_comment(CommentTarget::Member { member: "m2".into(), time: 30.0 }, "B", "ここでベル");
        p.add_reply(&c, "A", "了解");
        p.add_comment(CommentTarget::Plan, "A", "全体");
        p
    }

    #[test]
    fn comments_round_trip_unchanged() {
        let p = with_comments();
        let mut q = p.clone();
        assert_eq!(apply_comment_edits(&mut q, &comment_grid(&p)).unwrap(), SheetEdits::default());
        assert_eq!(q.to_json(), p.to_json());
    }

    #[test]
    fn comment_edits_are_applied() {
        let p = with_comments();
        let mut g = comment_grid(&p);
        // 1行目（散開）の内容を直す、2行目（ベル）のメンバーを MT に、3行目（返信）を消す、4行目（全体）を空にする
        g[1][4] = json!("散開は北");
        g[2][2] = json!("MT");
        g.remove(3);
        g[3][4] = json!("");
        // 新しい行
        g.push(vec![json!(""), json!("0:50"), json!("全体"), json!(""), json!("小技に注意"), json!("")]);
        let mut q = p.clone();
        let e = apply_comment_edits(&mut q, &g).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert_eq!((e.added, e.changed, e.removed), (1, 2, 2));
        assert_eq!(q.comments.iter().map(|c| c.body.as_str()).collect::<Vec<_>>(), ["散開は北", "ここでベル", "小技に注意"]);
        assert_eq!(q.comments[1].target, CommentTarget::Member { member: "m1".into(), time: 30.0 });
        assert_eq!(q.comments[2].target, CommentTarget::Event("e2".into()));
        assert_eq!(q.comments[2].author, SHEET_AUTHOR);
        // 見出しがなければ読まない
        assert!(apply_comment_edits(&mut p.clone(), &vec![vec![json!("x")]]).is_err());
    }

    /// 返信先の行だけを消すと、返信はふつうのコメントとして残る
    #[test]
    fn deleting_a_parent_row_keeps_its_replies() {
        let p = with_comments();
        let mut g = comment_grid(&p);
        g.remove(2); // ベル（返信先）
        let mut q = p.clone();
        apply_comment_edits(&mut q, &g).unwrap();
        let reply = q.comments.iter().find(|c| c.body == "了解").unwrap();
        assert!(reply.reply_to.is_none());
    }

    #[test]
    fn duty_rows_list_each_members_uses_with_the_attack() {
        let p = plan();
        let book = SkillBook::bundled();
        let rows = duty_rows(&p, &book);
        assert_eq!(rows.len(), 2);
        let (mt, mt_rows) = &rows[0];
        assert_eq!(mt, "m1");
        // ランパート 18秒 → 20秒の全体攻撃A、120秒 → 攻撃なし
        assert_eq!(mt_rows.len(), 2);
        assert_eq!(mt_rows[0].attack, "全体攻撃A");
        assert_eq!(mt_rows[1].attack, "");
        assert_eq!(rows[1].1[0].attack, "全体攻撃A");
    }
}
