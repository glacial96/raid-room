//! 同期で変わったものの一覧（「部屋の同期」のパネル。docs/specs/sheet-sync.md の 5.13）。
//!
//! 同期の前後を比べた結果（[`raid_room_sheets::Change`]）を、軽減表・日程・メンバーごとに並べる。
//! 自分に関わるものを先に出し、多いときは畳む。

use raid_room_core::{Person, Plan, SkillLibrary};
use raid_room_sheets::Change;

use super::sheets::Sent;
use super::*;

pub(super) const ROOM: &str = "部屋";
pub(super) const MEMBERS: &str = "メンバー";
const MINE: &str = "自分に関わるもの";
/// 畳んでいるときに、見出しごとに出す行の数（自分に関わるもの、ほか）。変わったところが多い軽減表があっても、日程まで見えるように
const FOLDED: (usize, usize) = (8, 4);

/// 変わったもの1つと、どこのことか（軽減表の名前・「日程」・「メンバー」・「部屋」）
#[derive(Clone, PartialEq)]
pub(super) struct Told {
    pub(super) place: String,
    pub(super) change: Change,
}

/// 同期で変わったもの。ファイルには残さない
#[derive(Default)]
pub(super) struct News {
    pub(super) changes: Vec<Told>,
    /// 畳まずに全部出しているか
    all: bool,
    /// 前の同期で知らせたもの（もう一度同期しても、読み返せるように）
    past: Vec<Told>,
    past_warnings: Vec<String>,
    past_open: bool,
}

impl News {
    /// 次の同期を始める。知らせることがあったものだけを「前の同期の知らせ」に移す
    pub(super) fn shelve(&mut self, warnings: Vec<String>) {
        if !self.changes.is_empty() || !warnings.is_empty() {
            (self.past, self.past_warnings) = (std::mem::take(&mut self.changes), warnings);
        }
        (self.all, self.past_open) = (false, false);
    }
}

/// 軽減表の前と後で変わったもの
pub(super) fn between(skills: &SkillLibrary, before: &Plan, after: &Plan) -> Vec<Change> {
    raid_room_sheets::plan_changes(before, after, skills.for_plan(after).unwrap_or(skills.latest()))
}

pub(super) fn new_plan(title: &str) -> Change {
    Change { what: "追加".into(), subject: format!("軽減表「{title}」"), ..Default::default() }
}

pub(super) fn renamed(from: &str, to: &str) -> Change {
    Change { what: "名前".into(), from: Some(from.into()), to: Some(to.into()), ..Default::default() }
}

pub(super) fn new_order() -> Change {
    Change { what: "並び順".into(), subject: "軽減表".into(), ..Default::default() }
}

/// どちらにもある軽減表の順が変わったか
pub(super) fn reordered(before: &[String], after: &[String]) -> bool {
    let common = |a: &[String], b: &[String]| a.iter().filter(|x| b.contains(x)).cloned().collect::<Vec<_>>();
    common(before, after) != common(after, before)
}

/// 部屋のメンバーの、ほかの人が変えたもの。同期に出した軽減表で自分が変えた人（足した・ジョブを変えた・外した）は除く
pub(super) fn people_by_others(before: &[Person], after: &[Person], sent: &Sent) -> Vec<Change> {
    let mine = |id: &str, name: &str| {
        let seats = sent.plans.iter().flat_map(|p| &p.plan.members);
        seats.filter(|m| if m.person.is_empty() || id.is_empty() { m.name == name } else { m.person == id }).cloned().collect::<Vec<_>>()
    };
    let before: Vec<Person> = before.iter().filter(|p| !sent.left.contains(&p.id)).cloned().collect();
    let after: Vec<Person> = after
        .iter()
        .filter(|p| before.iter().any(|b| b.id == p.id || (b.id.is_empty() && b.name == p.name)) || mine(&p.id, &p.name).is_empty())
        .map(|p| {
            // 軽減表で自分が変えたジョブ
            let was = before.iter().find(|b| b.id == p.id);
            match was.filter(|_| mine(&p.id, &p.name).iter().any(|m| m.job_label() == p.job)) {
                Some(was) => Person { job: was.job.clone(), ..p.clone() },
                None => p.clone(),
            }
        })
        .collect();
    raid_room_sheets::people_changes(&before, &after)
}

/// 同じ人の同じ変更は、軽減表がいくつあっても「メンバー」の1行にする
pub(super) fn gather(changes: Vec<Told>) -> Vec<Told> {
    let twice = |t: &Told| {
        let same = |x: &&Told| {
            let (a, b) = (&x.change, &t.change);
            x.place != t.place && a == b
        };
        t.change.member && changes.iter().any(|x| same(&x))
    };
    let mut out: Vec<Told> = Vec::new();
    let mut people: Vec<Told> = Vec::new();
    for t in &changes {
        let t = if t.place == MEMBERS || twice(t) { Told { place: MEMBERS.into(), ..t.clone() } } else { t.clone() };
        let list = if t.place == MEMBERS { &mut people } else { &mut out };
        if t.place != MEMBERS || list.iter().all(|x| x.change != t.change) {
            list.push(t);
        }
    }
    out.extend(people);
    out
}

/// 出す順に、見出しごとにまとめる。自分に関わるものが先
fn groups<'a>(changes: &'a [Told], me: Option<&str>) -> Vec<(&'a str, Vec<&'a Told>)> {
    let mine = |t: &&Told| me.is_some_and(|me| t.change.who.iter().any(|w| w == me));
    let mut out: Vec<(&str, Vec<&Told>)> = Vec::new();
    let first: Vec<&Told> = changes.iter().filter(mine).collect();
    if !first.is_empty() {
        out.push((MINE, first));
    }
    for t in changes.iter().filter(|t| !mine(t)) {
        match out.iter_mut().find(|g| g.0 == t.place) {
            Some(g) => g.1.push(t),
            None => out.push((&t.place, vec![t])),
        }
    }
    out
}

/// 畳むときに、見出しに出す行の数
fn folded(title: &str) -> usize {
    if title == MINE { FOLDED.0 } else { FOLDED.1 }
}

/// 気をつけること。1行目は起きたこと、2行目からはなくなったメモなどの中身
fn warning_row(text: &str) -> Div {
    let mut lines = text.lines().map(str::to_string);
    let text = div().flex_1().min_w_0().flex().flex_col().gap_0p5().child(lines.next().unwrap_or_default());
    div()
        .flex()
        .items_start()
        .gap_1p5()
        .text_xs()
        .child(Icon::new(Ic::TriangleAlert).size(px(13.0)).mt_0p5().flex_none().text_color(warn()))
        .child(text.children(lines.map(|l| div().text_color(text_dim()).child(l))))
}

impl PlannerView {
    /// 気をつけること、変わったものの一覧、前の同期の知らせ
    pub(super) fn render_news(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let news = &self.sheets.news;
        let more = groups(&news.changes, self.my_name()).iter().map(|g| g.1.len().saturating_sub(folded(g.0))).sum::<usize>();
        let hidden = if news.all { 0 } else { more };
        // 毎回出る知らせ（読めない書き込みなど）は、今の知らせにもあれば繰り返さない
        let past_warnings: Vec<&String> = news.past_warnings.iter().filter(|w| !self.sheets.warnings.contains(w)).collect();
        let past = self.sheets.busy.is_none() && !(news.past.is_empty() && past_warnings.is_empty());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .children(self.sheets.warnings.iter().map(|w| warning_row(w)))
            .children(self.render_changes(&news.changes, news.all))
            .when(hidden > 0, |d| {
                d.child(
                    link("news-all", format!("ほか {hidden}件を見る"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sheets.news.all = true;
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
            .when(past, |d| {
                let label = if news.past_open { "前の同期の知らせを閉じる" } else { "前の同期の知らせを見る" };
                d.child(
                    link("news-past", label.into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sheets.news.past_open = !this.sheets.news.past_open;
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
            .when(past && news.past_open, |d| {
                d.children(past_warnings.into_iter().map(|w| warning_row(w))).children(self.render_changes(&news.past, true))
            })
    }

    /// 見出しごとの行。`all` でなければ畳む
    fn render_changes(&self, changes: &[Told], all: bool) -> Vec<Div> {
        let groups = groups(changes, self.my_name());
        // 自分に関わるものは、どの軽減表のことか分からないので、いくつもあれば、変わるところに添える
        let several = changes.iter().any(|t| t.place != changes[0].place);
        let mut out = Vec::new();
        for (title, rows) in groups {
            let mine = title == MINE;
            let shown = if all { rows.len() } else { rows.len().min(folded(title)) };
            out.push(
                div().flex().flex_col().gap_1().child(div().text_xs().font_weight(FontWeight::BOLD).child(title.to_string())).children(
                    rows[..shown].iter().enumerate().map(|(i, t)| {
                        let same = i > 0 && rows[i - 1].place == t.place;
                        self.change_row(&t.change, mine, (mine && several && !same).then_some(t.place.as_str()))
                    }),
                ),
            );
        }
        out
    }

    /// 1行: 何が（薄く） だれの何が 前 → 後（添え書き）
    fn change_row(&self, c: &Change, mine: bool, place: Option<&str>) -> Div {
        // 長い文は、パネルの幅で折り返す
        let text = |s: &str| div().min_w_0().max_w_full().child(s.to_string());
        let dim = |s: &str| text(s).text_color(text_dim());
        let skill = c.skill.as_ref().filter(|_| mine).and_then(|id| self.skills.latest().get(id));
        let subject = if c.owner.is_empty() || (mine && self.my_name() == Some(c.owner.as_str())) {
            c.subject.clone()
        } else {
            format!("{} {}", c.owner, c.subject)
        };
        let arrow = c.from.is_some() && c.to.is_some();
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_1p5()
            .when_some(skill, |d, s| d.child(self.icon(s, 16.0)))
            .when(!subject.is_empty(), |d| d.child(text(&subject)))
            .when_some(c.from.as_ref(), |d, s| d.child(dim(s)))
            .when(arrow, |d| d.child(dim("→")))
            .when_some(c.to.as_ref(), |d, s| d.child(text(s)))
            .when(!c.detail.is_empty(), |d| d.child(dim(&c.detail)))
            .when_some(place, |d, p| d.child(dim(p)));
        div().flex().items_start().gap_2().text_xs().child(dim(&c.what).flex_none().min_w(px(28.0))).child(body)
    }
}

/// 文字だけのボタン
fn link(id: &'static str, label: String) -> Stateful<Div> {
    div().id(id).text_xs().text_color(accent()).cursor_pointer().child(label)
}
