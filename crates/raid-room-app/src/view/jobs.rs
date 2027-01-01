//! ジョブとロールのアイコン。名前は長さが違って並びがそろわないので、アプリではどこでもアイコンで出し、
//! 名前はツールチップに添える。画像はスキルと同じく、使うときに取ってきて残しておく（取れるまでは名前を出す）。

use raid_room_core::job::all_jobs;
use raid_room_core::{Member, SlotRole};

use super::*;

/// 役割の画像の番号
fn role_image(role: SlotRole) -> u32 {
    match role {
        SlotRole::Tank => 62581,
        SlotRole::Healer => 62582,
        SlotRole::Dps => 62583,
        SlotRole::Melee => 62584,
        SlotRole::Ranged => 62586,
        SlotRole::Caster => 62587,
    }
}

/// ジョブの画像の番号
fn job_image(job: &str) -> Option<u32> {
    let n = match job {
        "PLD" => 19,
        "MNK" => 20,
        "WAR" => 21,
        "DRG" => 22,
        "BRD" => 23,
        "WHM" => 24,
        "BLM" => 25,
        "SMN" => 27,
        "SCH" => 28,
        "NIN" => 30,
        "MCH" => 31,
        "DRK" => 32,
        "AST" => 33,
        "SAM" => 34,
        "RDM" => 35,
        "GNB" => 37,
        "DNC" => 38,
        "RPR" => 39,
        "SGE" => 40,
        "VPR" => 41,
        "PCT" => 42,
        _ => return None,
    };
    Some(62100 + n)
}

/// 列の画像の番号（ジョブが未定ならロール。どちらもなければ None）
fn seat_image(m: &Member) -> Option<u32> {
    job_image(&m.job).or(m.slot_role.filter(|_| !m.has_job()).map(role_image))
}

/// 列の見出しに出す名前の大きさ
const HEAD_FONT: f32 = 13.0;

/// 列の見出しに名前を出すときの幅（余白・アイコン・名前）。名前は全角で、1文字が文字の大きさと同じ幅
pub(super) fn named_head_width(name: &str, me: bool) -> f32 {
    let text: f32 = name.chars().map(|c| if c.is_ascii() { 0.65 } else { 1.0 }).sum();
    // 列の左右の余白 4 + 見出しの左右の余白 16 + アイコン 20 + 間 6。字の幅の誤差に 4
    let base = 4.0 + 16.0 + 20.0 + 6.0 + 4.0;
    base + text * HEAD_FONT + if me { 19.0 } else { 0.0 }
}

fn file(image: u32) -> String {
    format!("{:06}-{image:06}.png", image / 1000 * 1000)
}

/// 使う画像のファイル名すべて
pub(super) fn icon_files() -> impl Iterator<Item = String> {
    all_jobs().filter_map(job_image).chain(SlotRole::ALL.map(role_image)).map(file)
}

/// ジョブを選ぶ格子の行。選んだジョブで並びを変えない（続けて選ぶとき、マウスの下が別のジョブになる）
pub(super) fn job_rows() -> Vec<Vec<&'static str>> {
    let roles = [Role::Tank, Role::Healer, Role::Melee, Role::Ranged, Role::Caster];
    roles.into_iter().map(|r| all_jobs().filter(|j| role_of(j) == Some(r)).collect()).collect()
}

/// 格子の1つ。押せるアイコン（`on` は選んでいるもの）
pub(super) fn icon_cell(id: String, icon: AnyElement, tip: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(ElementId::Name(id.into()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(38.0))
        .h(px(38.0))
        .rounded_md()
        .border_2()
        .cursor_pointer()
        .border_color(if on { accent() } else { gpui_kit::transparent_black() })
        .when(on, |d| d.bg(accent().opacity(0.18)))
        .when(!on, |d| d.hover(|d| d.bg(surface_hover())))
        .child(icon)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}

impl PlannerView {
    fn image(&self, image: Option<u32>, name: &str, size: f32) -> AnyElement {
        match image.map(file).filter(|f| self.icons_ready.contains(f)) {
            Some(f) => img(platform::icon_path(&f)).flex_none().size(px(size)).into_any_element(),
            None => div().flex_none().text_xs().whitespace_nowrap().child(name.to_string()).into_any_element(),
        }
    }

    pub(super) fn job_icon(&self, job: &str, size: f32) -> AnyElement {
        self.image(job_image(job), job_name(job).unwrap_or(job), size)
    }

    /// ジョブのアイコンと、名前のツールチップ
    pub(super) fn job_mark(&self, key: impl std::fmt::Display, job: &'static str, size: f32) -> Stateful<Div> {
        let name = job_name(job).unwrap_or(job);
        div()
            .id(ElementId::Name(format!("job-{key}-{job}").into()))
            .flex_none()
            .child(self.job_icon(job, size))
            .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
    }

    pub(super) fn role_icon(&self, role: SlotRole, size: f32) -> AnyElement {
        self.image(Some(role_image(role)), role.label(), size)
    }

    /// 軽減表の列のジョブ。同じジョブがほかにもあれば、右下に番号を重ねる（幅が変わらないように）
    pub(super) fn seat_icon(&self, m: &Member, size: f32) -> Div {
        let image = seat_image(m);
        let shown = image.is_some_and(|i| self.icons_ready.contains(&file(i)));
        // 名前を出しているときは、名前に番号が入っている
        let number = m.name.trim_start_matches(|c: char| !c.is_ascii_digit()).to_string();
        // 小さく出すところは幅がないので、画像が取れるまでは略称にする
        let name = if size < 20.0 && m.has_job() { format!("{}{number}", m.job) } else { m.name.clone() };
        div().relative().flex().flex_none().items_center().text_color(member_color(m)).child(self.image(image, &name, size)).when(
            shown && !number.is_empty(),
            |d| {
                let h = (size * 0.5).max(10.0);
                d.child(
                    div()
                        .absolute()
                        .left(px(size - h + 3.0))
                        .top(px(size - h + 2.0))
                        .min_w(px(h))
                        .h(px(h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .bg(bg())
                        .text_size(px(h))
                        .line_height(px(h))
                        .font_weight(FontWeight::BOLD)
                        .child(number),
                )
            },
        )
    }

    /// 列の見出しのジョブ。`named` なら、アイコンの右に名前も出す（番号は名前に入っているので、重ねない）
    pub(super) fn seat_title(&self, m: &Member, size: f32, named: bool) -> Div {
        let image = seat_image(m).filter(|i| self.icons_ready.contains(&file(*i)));
        if !named || image.is_none() {
            return self.seat_icon(m, size);
        }
        let name = div().text_size(px(HEAD_FONT)).font_weight(FontWeight::SEMIBOLD).text_color(text_main()).child(m.name.clone());
        div().flex().flex_none().items_center().gap_1p5().child(self.image(image, &m.name, size)).child(name)
    }

    /// 列のジョブと、名前のツールチップ
    pub(super) fn seat_mark(&self, key: impl std::fmt::Display, m: &Member, size: f32) -> Stateful<Div> {
        let name = SharedString::from(m.name.clone());
        self.seat_icon(m, size)
            .id(ElementId::Name(format!("seat-{key}-{}", m.id).into()))
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{SlotRole, all_jobs, icon_files, job_name, named_head_width};

    /// 名前が長いほど、番号や「自分」の印が付くほど、幅がいる
    #[test]
    fn long_job_names_need_more_room() {
        let longest = all_jobs().filter_map(job_name).map(|n| named_head_width(n, false)).fold(0.0, f32::max);
        assert_eq!(longest, named_head_width("ガンブレイカー", false));
        assert!(named_head_width("侍", false) < named_head_width("侍2", false));
        assert!(named_head_width("侍", false) < named_head_width("侍", true));
    }

    #[test]
    fn every_job_has_its_own_image() {
        let files: HashSet<String> = icon_files().collect();
        assert_eq!(files.len(), all_jobs().count() + SlotRole::ALL.len());
        assert!(files.contains("062000-062119.png"));
    }
}
