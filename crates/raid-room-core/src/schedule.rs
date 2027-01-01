//! 日程と出欠（docs/specs/schedule.md）。
//!
//! 部屋（スプレッドシート）に1つ。プランとは別に持つ。出欠はメンバーの名前ごと（部屋のプランで同じ名前を使う）。
//! 今日の日付は呼ぶ側から渡す（core は時計を読まない）。日付は "2027-01-08"、時刻は "21:00" の文字列。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 左の列で、まだ答えていない人を数える日数（今日から、ちょうど1週間後の同じ曜日まで）。どこまで先を埋めるかは人によって違うので、
/// 近い日だけを数える（作者の決定、docs/specs/rooms.md）
pub const SOON_DAYS: i64 = 7;

/// 出欠の答え
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Attend {
    Yes,
    Maybe,
    No,
}

impl Attend {
    /// シートとアプリで使う印
    pub fn mark(self) -> &'static str {
        match self {
            Attend::Yes => "○",
            Attend::Maybe => "△",
            Attend::No => "×",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Attend::Yes => "参加",
            Attend::Maybe => "未定・遅れる",
            Attend::No => "不参加",
        }
    }

    /// 印を読む（○◯〇o / △ / ×xX✕）
    pub fn from_mark(s: &str) -> Option<Self> {
        match s.trim() {
            "○" | "◯" | "〇" | "o" | "O" => Some(Attend::Yes),
            "△" | "▲" => Some(Attend::Maybe),
            "×" | "✕" | "x" | "X" => Some(Attend::No),
            _ => None,
        }
    }

    /// クリックで次の答えに（なし → ○ → △ → × → なし）
    pub fn cycle(cur: Option<Self>) -> Option<Self> {
        match cur {
            None => Some(Attend::Yes),
            Some(Attend::Yes) => Some(Attend::Maybe),
            Some(Attend::Maybe) => Some(Attend::No),
            Some(Attend::No) => None,
        }
    }
}

/// 1人の答え
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub status: Attend,
    /// 一言（「30分遅れます」など）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// 1回の練習日
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    /// "2027-01-08"
    pub date: String,
    /// "21:00"（空なら未定）
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub end: String,
    #[serde(default)]
    pub memo: String,
    /// メンバーの名前 → 答え
    #[serde(default)]
    pub replies: BTreeMap<String, Reply>,
}

impl Session {
    pub fn count(&self, status: Attend) -> usize {
        self.replies.values().filter(|r| r.status == status).count()
    }

    /// まだ答えていないメンバー（`members` の順）
    pub fn unanswered<'a>(&self, members: &'a [String]) -> Vec<&'a String> {
        members.iter().filter(|m| !self.replies.contains_key(*m)).collect()
    }

    /// 「1/8（金）21:00〜24:00」
    pub fn label(&self) -> String {
        let day = day_label(&self.date);
        match (self.start.is_empty(), self.end.is_empty()) {
            (true, _) => day,
            (false, true) => format!("{day} {}〜", self.start),
            (false, false) => format!("{day} {}〜{}", self.start, self.end),
        }
    }
}

/// 部屋の日程
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(default)]
    pub sessions: Vec<Session>,
}

/// 過ぎた練習日を、畳まずに出す数
const RECENT_PAST: usize = 2;

impl Schedule {
    /// 畳む練習日の数（先頭から。過ぎた日のうち、近いものは残す）。アプリの一覧とシートの「日程」で同じにする
    pub fn folded(&self, today: &str) -> usize {
        self.sessions.iter().take_while(|s| s.date.as_str() < today).count().saturating_sub(RECENT_PAST)
    }

    /// 日付・開始の順に並べる
    pub fn sort(&mut self) {
        self.sessions.sort_by(|a, b| (a.date.as_str(), a.start.as_str()).cmp(&(b.date.as_str(), b.start.as_str())));
    }

    /// 練習日を足す。`id_salt` は、2人が同時に足しても ID がぶつからないようにする文字列（呼ぶ側が作る）
    pub fn add(&mut self, date: &str, start: &str, end: &str, id_salt: &str) -> String {
        let mut n = self.sessions.len() + 1;
        let id = loop {
            let id = format!("s{n}{id_salt}");
            if self.sessions.iter().all(|s| s.id != id) {
                break id;
            }
            n += 1;
        };
        self.sessions.push(Session {
            id: id.clone(),
            date: date.into(),
            start: start.into(),
            end: end.into(),
            memo: String::new(),
            replies: BTreeMap::new(),
        });
        self.sort();
        id
    }

    /// 選んだ日をまとめて、同じ時刻で足す。同じ日・同じ開始の練習日がもうあれば足さない。足した ID を返す
    pub fn add_all<'a>(&mut self, dates: impl IntoIterator<Item = &'a String>, start: &str, end: &str, id_salt: &str) -> Vec<String> {
        let mut added = Vec::new();
        for date in dates {
            if !self.has(date, start) {
                added.push(self.add(date, start, end, id_salt));
            }
        }
        added
    }

    /// 同じ日・同じ開始の練習日があるか
    pub fn has(&self, date: &str, start: &str) -> bool {
        self.sessions.iter().any(|s| s.date == date && s.start == start)
    }

    /// 1週間に3日以上練習する週があるか（毎日の固定など。一覧を週ごとに区切る）
    pub fn is_dense(&self) -> bool {
        let mut days: Vec<(i64, &str)> = self.sessions.iter().filter_map(|s| Some((week_of(&s.date)?, s.date.as_str()))).collect();
        days.sort_unstable();
        days.dedup();
        days.windows(3).any(|w| w[0].0 == w[2].0)
    }

    /// 最後の練習日までの1週間（7日）の練習日を、同じ曜日・時刻で次の週に写す。
    /// 写した先が `today` より前になるときは、今日以降になるまで週を送る。
    /// 同じ日・同じ開始の練習日がもうあれば足さない。メモと出欠は写さない。足した ID を返す
    pub fn repeat_week(&mut self, today: &str, id_salt: &str) -> Vec<String> {
        let Some(last) = self.sessions.iter().map(|s| s.date.clone()).max() else { return Vec::new() };
        let Some(from) = add_days(&last, -6) else { return Vec::new() };
        let week: Vec<(String, String, String)> = self
            .sessions
            .iter()
            .filter(|s| s.date >= from && s.date <= last)
            .map(|s| (s.date.clone(), s.start.clone(), s.end.clone()))
            .collect();
        let first = week.iter().map(|w| w.0.clone()).min().unwrap_or(from);
        let mut shift = 7;
        while add_days(&first, shift).is_some_and(|d| d.as_str() < today) {
            shift += 7;
        }
        let mut added = Vec::new();
        for (date, start, end) in week {
            let Some(date) = add_days(&date, shift) else { continue };
            added.extend(self.add_all([&date], &start, &end, id_salt));
        }
        added
    }

    /// メンバーの名前が変わったので、出欠の名前も変える（(前の名前, 新しい名前)。入れ替えもできるように、まとめて変える）。
    /// 新しい名前の答えがもうある・2人が同じ名前になるなら、答えが1つに重なってしまうので、変えない。変わったら true
    pub fn rename_members(&mut self, renames: &[(String, String)]) -> bool {
        let mut changed = false;
        for s in &mut self.sessions {
            let mut moves: Vec<&(String, String)> = renames.iter().filter(|(old, _)| s.replies.contains_key(old)).collect();
            let twice = |(_, new): &(String, String)| moves.iter().filter(|r| r.1 == *new).count() > 1;
            let clash: Vec<bool> = moves.iter().map(|r| twice(r)).collect();
            let mut clash = clash.into_iter();
            moves.retain(|_| !clash.next().unwrap_or(false));
            // 行き先に、ここで動かない答えがあるものは外す（外すと、そこへ動くはずだったものも外れる）
            loop {
                let leaving: Vec<&String> = moves.iter().map(|r| &r.0).collect();
                let n = moves.len();
                moves.retain(|(_, new)| !s.replies.contains_key(new) || leaving.contains(&new));
                if moves.len() == n {
                    break;
                }
            }
            let answers: Vec<_> = moves.iter().filter_map(|(old, new)| Some((new.clone(), s.replies.remove(old)?))).collect();
            changed |= !answers.is_empty();
            s.replies.extend(answers);
        }
        changed
    }

    /// `today` からの練習日のうち、`other` にないもの。同じ日付・開始の日があっても、メモや答えが違えば入れる
    pub fn upcoming_not_in(&self, other: &Schedule, today: &str) -> Vec<Session> {
        let there = |s: &Session| {
            other.sessions.iter().any(|o| {
                (&o.date, &o.start) == (&s.date, &s.start)
                    && o.memo.contains(&s.memo)
                    && s.replies.iter().all(|(n, r)| o.replies.get(n) == Some(r))
            })
        };
        self.sessions.iter().filter(|s| *s.date >= *today && !there(s)).cloned().collect()
    }

    /// 別の日程の練習日を、メモと出欠ごと写す。同じ日付・開始の日がもうあれば、そこにないメモと答えだけを足す。
    /// 違う答えがもうある人は変えずに、その名前を返す
    pub fn add_copy(&mut self, s: &Session, id_salt: &str) -> Vec<String> {
        if let Some(o) = self.sessions.iter_mut().find(|o| (&o.date, &o.start) == (&s.date, &s.start)) {
            if !o.memo.contains(&s.memo) {
                o.memo = if o.memo.is_empty() { s.memo.clone() } else { format!("{} / {}", o.memo, s.memo) };
            }
            let mut kept = Vec::new();
            for (name, r) in &s.replies {
                if o.replies.entry(name.clone()).or_insert_with(|| r.clone()) != r {
                    kept.push(name.clone());
                }
            }
            return kept;
        }
        let id = self.add(&s.date, &s.start, &s.end, id_salt);
        if let Some(new) = self.get_mut(&id) {
            (new.memo, new.replies) = (s.memo.clone(), s.replies.clone());
        }
        Vec::new()
    }

    pub fn get(&self, id: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    pub fn remove(&mut self, id: &str) {
        self.sessions.retain(|s| s.id != id);
    }

    /// 次の練習日（今日を含む）
    pub fn next(&self, today: &str) -> Option<&Session> {
        self.sessions
            .iter()
            .filter(|s| s.date.as_str() >= today)
            .min_by(|a, b| (a.date.as_str(), a.start.as_str()).cmp(&(b.date.as_str(), b.start.as_str())))
    }

    /// 今日から [`SOON_DAYS`] 日後までの練習日で、まだ答えていない日がある人（`members` の順。1人は1回）
    pub fn waiting_soon<'a>(&self, today: &str, members: &'a [String]) -> Vec<&'a String> {
        let Some(end) = add_days(today, SOON_DAYS) else { return Vec::new() };
        let soon: Vec<&Session> = self.sessions.iter().filter(|s| s.date.as_str() >= today && s.date <= end).collect();
        members.iter().filter(|m| soon.iter().any(|s| !s.replies.contains_key(*m))).collect()
    }

    /// 答えを変える（None で取り消す）。一言は答えを変えても残す
    pub fn set_reply(&mut self, session: &str, member: &str, status: Option<Attend>) {
        let Some(s) = self.get_mut(session) else { return };
        match status {
            Some(st) => {
                let note = s.replies.get(member).map(|r| r.note.clone()).unwrap_or_default();
                s.replies.insert(member.to_string(), Reply { status: st, note });
            }
            None => {
                s.replies.remove(member);
            }
        }
    }
}

// ─── 日付 ───

/// "2027-01-08" / "2027/1/8" を (年, 月, 日) に。正しい日付でなければ None
pub fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let s = s.trim();
    let parts: Vec<&str> = s.split(['-', '/']).collect();
    let [y, m, d] = parts.as_slice() else { return None };
    let (y, m, d) = (y.parse::<i32>().ok()?, m.parse::<u32>().ok()?, d.parse::<u32>().ok()?);
    let (y2, m2, d2) = civil_from_days(days_from_civil(y, m, d));
    ((y2, m2, d2) == (y, m, d) && (1..=12).contains(&m)).then_some((y, m, d))
}

/// 人の書いた日付を "2027-01-08" に。「2027/1/8」「1/8」「１／８」「1月8日」。読めなければ None。
/// 年がなければ、`today` 以降で最も近い日にする（過ぎて30日以内なら、その過ぎた日。終わった練習を直しているとみる）
pub fn read_date(s: &str, today: &str) -> Option<String> {
    let s: String = s.trim().chars().map(half_width).collect();
    // 画面に出している「1/22（金）」も読む
    let s = s.split(['（', '(']).next().unwrap_or_default().trim_end();
    let s = s.trim_end_matches('日').replace(['年', '月'], "/");
    if let Some((y, m, d)) = parse_date(&s) {
        return (y >= 1000).then(|| format_date(y, m, d));
    }
    let (year, ..) = parse_date(today)?;
    let from = add_days(today, -30)?;
    // 2/29 は、次のうるう年まで見る
    (year - 1..=year + 8).filter_map(|y| parse_date(&format!("{y}/{s}"))).map(|(y, m, d)| format_date(y, m, d)).find(|d| *d >= from)
}

/// スプレッドシートに「1/15」と書くと、シートがその年の 1/15 にする。12月に書いたのなら次の年のこと。
/// 半年より前で、次の年にすると最近か先の日になるなら、次の年の同じ日を返す（年末に書いて、年明けに同期したときも）
pub fn next_year_if_long_past(date: &str, today: &str) -> Option<String> {
    let (y, m, d) = parse_date(date)?;
    let next = format_date(y + 1, m, d);
    (*date < *add_days(today, -183)? && next >= add_days(today, -30)? && parse_date(&next).is_some()).then_some(next)
}

/// 全角の数字と記号を半角に
fn half_width(c: char) -> char {
    match c {
        '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
        '／' => '/',
        '－' | '−' => '-',
        '：' => ':',
        _ => c,
    }
}

/// (年, 月, 日) を "2027-01-08" に
pub fn format_date(y: i32, m: u32, d: u32) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

/// 1970-01-01 からの日数（Howard Hinnant の days_from_civil）
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 1970-01-01 からの日数を (年, 月, 日) に
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
    (y, m, d)
}

/// 曜日（「月」〜「日」）
pub fn weekday(y: i32, m: u32, d: u32) -> &'static str {
    // 1970-01-01 は木曜
    ["木", "金", "土", "日", "月", "火", "水"][days_from_civil(y, m, d).rem_euclid(7) as usize]
}

/// 画面に出す日付（「1/8（金）」）。読めなければそのまま
pub fn day_label(date: &str) -> String {
    match parse_date(date) {
        Some((y, m, d)) => format!("{m}/{d}（{}）", weekday(y, m, d)),
        None => date.to_string(),
    }
}

/// カレンダーの1か月: 1日の前の空き（日曜始まり）と、その月の日付
pub fn month_days(y: i32, m: u32) -> (usize, Vec<String>) {
    let first = days_from_civil(y, m, 1);
    let (y2, m2) = shift_month((y, m), 1);
    let days = (first..days_from_civil(y2, m2, 1)).map(|d| {
        let (y, m, d) = civil_from_days(d);
        format_date(y, m, d)
    });
    // 1970-01-01 は木曜
    ((first + 4).rem_euclid(7) as usize, days.collect())
}

/// `n` か月後の (年, 月)
pub fn shift_month((y, m): (i32, u32), n: i32) -> (i32, u32) {
    let months = y * 12 + m as i32 - 1 + n;
    (months.div_euclid(12), months.rem_euclid(12) as u32 + 1)
}

/// 何番目の週か（日曜始まり。同じ週なら同じ数）
pub fn week_of(date: &str) -> Option<i64> {
    let (y, m, d) = parse_date(date)?;
    Some((days_from_civil(y, m, d) + 4).div_euclid(7))
}

/// その日から `days` 日後
pub fn add_days(date: &str, days: i64) -> Option<String> {
    let (y, m, d) = parse_date(date)?;
    let (y, m, d) = civil_from_days(days_from_civil(y, m, d) + days);
    Some(format_date(y, m, d))
}

/// スプレッドシートの日付の数（1899-12-30 からの日数）を "2027-01-08" に
pub fn date_from_serial(serial: f64) -> String {
    let (y, m, d) = civil_from_days(serial.floor() as i64 - 25_569);
    format_date(y, m, d)
}

/// "2027-01-08" をスプレッドシートの日付の数に
pub fn serial_from_date(date: &str) -> Option<f64> {
    let (y, m, d) = parse_date(date)?;
    Some((days_from_civil(y, m, d) + 25_569) as f64)
}

/// 「21:00」「21時」「2100」を "21:00" に。読めなければ None。24時以降（「25:00」）も書ける
pub fn parse_clock(s: &str) -> Option<String> {
    let s: String = s.trim().chars().map(half_width).collect();
    let s = s.trim_end_matches('分').replace('時', ":");
    let (h, m) = match s.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, if m.is_empty() { 0 } else { m.parse::<u32>().ok()? }),
        None if s.len() >= 3 && s.is_ascii() => (s[..s.len() - 2].parse().ok()?, s[s.len() - 2..].parse().ok()?),
        None => (s.parse().ok()?, 0),
    };
    (h < 48 && m < 60).then(|| format!("{h}:{m:02}"))
}

/// 選ぶ時刻の候補（30分きざみ）。`start` があれば終了の候補で、開始の30分後から8時間後まで（24時以降もある）
pub fn clock_choices(start: Option<&str>) -> Vec<String> {
    let from = start.and_then(clock_minutes);
    let (first, n) = from.map_or((0, 48), |m| (m + 30, 16));
    (0..n).map(|i| first + i * 30).filter(|m| *m < 48 * 60).map(|m| format!("{}:{:02}", m / 60, m % 60)).collect()
}

/// "21:00" を 0時からの分に
pub fn clock_minutes(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?)
}

/// 開始から終了までの長さ（「3時間」「2.5時間」）。きりのよい30分でなければ None
pub fn clock_span(start: &str, end: &str) -> Option<String> {
    let mins = clock_minutes(end)?.checked_sub(clock_minutes(start)?).filter(|m| m % 30 == 0 && *m > 0)?;
    Some(if mins % 60 == 0 { format!("{}時間", mins / 60) } else { format!("{}.5時間", mins / 60) })
}

/// スプレッドシートの時刻の数（日の割合）を "21:00" に
pub fn clock_from_fraction(f: f64) -> String {
    let mins = (f * 1440.0).round() as i64;
    format!("{}:{:02}", mins / 60, mins % 60)
}

/// "21:00" をスプレッドシートの時刻の数に
pub fn fraction_from_clock(s: &str) -> Option<f64> {
    let (h, m) = s.split_once(':')?;
    Some((h.parse::<f64>().ok()? * 60.0 + m.parse::<f64>().ok()?) / 1440.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_for_the_calendar() {
        let (lead, days) = month_days(2027, 1);
        assert_eq!((lead, days.len()), (5, 31), "2027-01-01 は金曜");
        assert_eq!((days[0].as_str(), days[30].as_str()), ("2027-01-01", "2027-01-31"));
        assert_eq!(month_days(2028, 2).1.len(), 29);
        assert_eq!(month_days(2027, 8).0, 0, "日曜に始まる月は、前の空きがない");
        assert_eq!((shift_month((2026, 12), 1), shift_month((2027, 1), -1)), ((2027, 1), (2026, 12)));
        // 土曜と日曜で週が変わる
        assert_ne!(week_of("2027-01-09"), week_of("2027-01-10"));
        assert_eq!(week_of("2027-01-10"), week_of("2027-01-16"));
    }

    #[test]
    fn many_days_are_added_once_each() {
        let mut s = Schedule::default();
        s.add("2027-01-02", "21:00", "", "x");
        let days = month_days(2027, 1).1;
        assert_eq!(s.add_all(&days, "21:00", "24:00", "y").len(), 30, "もうある日は足さない");
        assert_eq!(s.sessions.len(), 31);
        let ids: std::collections::HashSet<_> = s.sessions.iter().map(|x| &x.id).collect();
        assert_eq!(ids.len(), 31, "ID が重ならない");
        assert!(s.sessions.is_sorted_by(|a, b| a.date < b.date));
        assert!(s.add_all(&days, "21:00", "", "z").is_empty());
        assert_eq!(s.add_all(&days[..1], "14:00", "", "z").len(), 1, "同じ日でも時刻が違えば足す");
    }

    #[test]
    fn old_days_are_folded() {
        let mut s = Schedule::default();
        s.add_all(&month_days(2027, 1).1, "21:00", "", "x");
        assert_eq!(s.folded("2027-01-10"), 7, "9日過ぎて、近い2日は残す");
        assert_eq!((s.folded("2027-01-03"), s.folded("2026-12-31")), (0, 0));
        assert_eq!(s.folded("2027-03-01"), 29);
    }

    #[test]
    fn only_a_busy_week_is_dense() {
        let mut s = Schedule::default();
        for d in ["2027-01-05", "2027-01-08", "2027-01-12", "2027-01-15"] {
            s.add(d, "21:00", "", "x");
        }
        s.add("2027-01-05", "14:00", "", "x");
        assert!(!s.is_dense(), "週2日。同じ日の2回は1日と数える");
        s.add("2027-01-09", "21:00", "", "x");
        assert!(s.is_dense());
    }

    #[test]
    fn repeat_week_copies_every_day_of_the_last_week() {
        let mut s = Schedule::default();
        s.add("2027-01-05", "21:00", "24:00", "a"); // 火
        s.add("2027-01-08", "22:00", "", "a"); // 金
        s.add("2026-12-29", "21:00", "", "a"); // 前の週は写さない
        let added = s.repeat_week("2027-01-01", "a");
        assert_eq!(added.len(), 2);
        let dates: Vec<_> = s.sessions.iter().map(|x| (x.date.as_str(), x.start.as_str())).collect();
        assert_eq!(dates[3..], [("2027-01-12", "21:00"), ("2027-01-15", "22:00")]);
        assert_eq!(s.get(&added[0]).unwrap().end, "24:00");
        // 続けて押すと、その次の週
        assert_eq!(s.repeat_week("2027-01-01", "a").len(), 2);
        assert_eq!(s.sessions.last().unwrap().date, "2027-01-22");
    }

    #[test]
    fn repeat_week_skips_past_weeks_and_existing_days() {
        let mut s = Schedule::default();
        s.add("2026-11-06", "21:00", "", "a");
        let added = s.repeat_week("2026-12-23", "a");
        assert_eq!(s.get(&added[0]).unwrap().date, "2026-12-25");
        let mut s = Schedule::default();
        s.add("2027-01-08", "21:00", "", "a");
        s.add("2027-01-15", "21:00", "", "a");
        assert_eq!(s.repeat_week("2027-01-01", "a").len(), 1); // 1/15 から 1/22 へ。1/15 は既にある
        assert!(Schedule::default().repeat_week("2027-01-01", "a").is_empty());
    }

    #[test]
    fn dates_people_write() {
        let read = |s: &str, today: &str| read_date(s, today).unwrap_or_default();
        // 年がなければ、今日以降で最も近い日
        assert_eq!(read("1/15", "2026-12-24"), "2027-01-15");
        assert_eq!(read("１／１６", "2026-12-24"), "2027-01-16");
        assert_eq!(read("1/22（金）", "2026-12-24"), "2027-01-22");
        assert_eq!(read("8/1", "2027-01-10"), "2027-08-01");
        assert_eq!(read("12/24", "2026-12-24"), "2026-12-24");
        // 過ぎたばかりの日は、その日
        assert_eq!(read("12/19", "2026-12-24"), "2026-12-19");
        assert_eq!(read("12/28", "2027-01-05"), "2026-12-28");
        // 年を書けば、そのまま
        assert_eq!(read("2026/1/15", "2026-12-24"), "2026-01-15");
        assert_eq!(read("2027年1月8日", "2026-12-24"), "2027-01-08");
        assert_eq!(read("1月8日", "2026-12-24"), "2027-01-08");
        assert_eq!(read("2/29", "2026-12-24"), "2028-02-29");
        for odd in ["あした", "13/1", "2/30", "1/8/", "26/1/8", "", "1/8、1/9"] {
            assert_eq!(read_date(odd, "2026-12-24"), None, "{odd}");
        }
        // シートが今年にした日付
        assert_eq!(next_year_if_long_past("2026-01-15", "2026-12-24").as_deref(), Some("2027-01-15"));
        assert_eq!(next_year_if_long_past("2026-01-15", "2027-01-02").as_deref(), Some("2027-01-15"));
        for keep in ["2026-10-01", "2025-01-15", "2027-01-15"] {
            assert_eq!(next_year_if_long_past(keep, "2026-12-24"), None, "{keep}");
        }
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("2027/1/8"), Some((2027, 1, 8)));
        assert_eq!(parse_date("2027-02-30"), None);
        assert_eq!(weekday(2027, 1, 8), "金");
        assert_eq!(weekday(2026, 12, 23), "水");
        assert_eq!(add_days("2026-12-31", 1).as_deref(), Some("2027-01-01"));
        assert_eq!(date_from_serial(46_395.0), "2027-01-08");
        assert_eq!(serial_from_date("2027-01-08"), Some(46_395.0));
        assert_eq!(parse_clock("21時").as_deref(), Some("21:00"));
        assert_eq!(parse_clock("2130").as_deref(), Some("21:30"));
        assert_eq!(parse_clock("２５：００").as_deref(), Some("25:00"));
        assert_eq!(parse_clock("夜"), None);
        assert_eq!(clock_from_fraction(0.875), "21:00");
        let starts = clock_choices(None);
        assert_eq!((starts.len(), starts[43].as_str()), (48, "21:30"));
        let ends = clock_choices(Some("21:15"));
        assert_eq!((ends.len(), ends[0].as_str(), ends[15].as_str()), (16, "21:45", "29:15"));
        assert_eq!(clock_choices(Some("47:00")), ["47:30"], "読める時刻だけ");
        assert_eq!(clock_span("21:00", "24:00").as_deref(), Some("3時間"));
        assert_eq!(clock_span("21:00", "23:30").as_deref(), Some("2.5時間"));
        assert_eq!((clock_span("21:00", "1:00"), clock_span("21:15", "24:00")), (None, None));
        assert_eq!(fraction_from_clock("21:00"), Some(0.875));
    }

    #[test]
    fn sessions_and_replies() {
        let mut s = Schedule::default();
        let b = s.add("2027-01-15", "21:00", "24:00", "x");
        let a = s.add("2027-01-08", "21:00", "", "x");
        assert_eq!(s.sessions[0].id, a, "日付の順");
        assert_eq!(s.next("2027-01-09").map(|x| x.id.as_str()), Some(b.as_str()));
        assert_eq!(s.next("2027-01-08").map(|x| x.id.as_str()), Some(a.as_str()), "今日の分も次の練習日");
        assert!(s.next("2027-02-01").is_none());
        s.set_reply(&a, "MT", Some(Attend::Yes));
        s.get_mut(&a).unwrap().replies.get_mut("MT").unwrap().note = "遅れる".into();
        s.set_reply(&a, "MT", Some(Attend::Maybe));
        assert_eq!(s.get(&a).unwrap().replies["MT"].note, "遅れる", "答えを変えても一言は残す");
        s.set_reply(&a, "ST", Some(Attend::No));
        let members = vec!["MT".to_string(), "ST".to_string(), "H1".to_string()];
        let sa = s.get(&a).unwrap();
        assert_eq!((sa.count(Attend::Maybe), sa.count(Attend::No)), (1, 1));
        assert_eq!(sa.unanswered(&members), [&"H1".to_string()]);
        assert_eq!(sa.label(), "1/8（金） 21:00〜");
        assert_eq!(Attend::cycle(Some(Attend::No)), None);
        assert_eq!(Attend::from_mark("◯"), Some(Attend::Yes));
    }

    /// 左の列の人数は、今日から7日後までで数える。何日答えていなくても1人
    #[test]
    fn people_who_have_not_answered_within_a_week() {
        let members = ["MT", "ST", "H1"].map(String::from);
        let mut s = Schedule::default();
        let past = s.add("2027-01-07", "21:00", "", "x");
        let [today, last, far] = ["2027-01-08", "2027-01-15", "2027-01-16"].map(|d| s.add(d, "21:00", "", "x"));
        let waiting = |s: &Schedule| s.waiting_soon("2027-01-08", &members).into_iter().cloned().collect::<Vec<_>>().join(" ");
        assert_eq!(waiting(&s), "MT ST H1");
        s.set_reply(&today, "MT", Some(Attend::Yes));
        assert_eq!(waiting(&s), "MT ST H1", "ちょうど1週間後に、まだ答えていない");
        s.set_reply(&last, "MT", Some(Attend::No));
        assert_eq!(waiting(&s), "ST H1", "過ぎた日と、8日後からは数えない");
        for id in [&today, &last] {
            s.set_reply(id, "ST", Some(Attend::Maybe));
            s.set_reply(id, "H1", Some(Attend::Yes));
        }
        assert_eq!(waiting(&s), "");
        assert!(s.get(&past).unwrap().replies.is_empty() && s.get(&far).unwrap().replies.is_empty());
    }

    /// 名前の入れ替え・玉突きは取り違えず、行き先にほかの人の答えがあれば、どちらも変えない
    #[test]
    fn renaming_keeps_every_answer() {
        let mut s = Schedule::default();
        let day = s.add("2027-01-08", "21:00", "", "");
        s.set_reply(&day, "a", Some(Attend::Yes));
        s.set_reply(&day, "b", Some(Attend::No));
        s.set_reply(&day, "c", Some(Attend::Maybe));
        let pairs = |p: &[(&str, &str)]| p.iter().map(|(x, y)| (x.to_string(), y.to_string())).collect::<Vec<_>>();
        let was = s.clone();
        assert!(!s.rename_members(&pairs(&[("a", "b"), ("b", "c"), ("いない", "d")])));
        assert_eq!(s, was);
        assert!(s.rename_members(&pairs(&[("a", "b"), ("b", "d")])));
        let was_two = s.clone();
        assert!(!s.rename_members(&pairs(&[("b", "同じ"), ("d", "同じ")])));
        assert_eq!(s, was_two);
        let got: Vec<_> = s.sessions[0].replies.iter().map(|(n, r)| (n.as_str(), r.status)).collect();
        assert_eq!(got, [("b", Attend::Yes), ("c", Attend::Maybe), ("d", Attend::No)]);
    }
}
