//! 軽減表の枠（列）の操作: ジョブを変える、足す・消す・並べる。docs/specs/party-slots.md

use std::collections::{HashMap, HashSet};

use crate::plan::{CommentTarget, Member, Parked, Placement, Plan, SlotRole};
use crate::skill::SkillBook;

impl Plan {
    /// 枠の呼び名を付け直す。同じジョブは、左から「忍者」「忍者2」
    pub fn label_members(&mut self) {
        let mut seen: HashMap<&'static str, usize> = Default::default();
        for m in &mut self.members {
            let n = seen.entry(m.label()).or_default();
            *n += 1;
            m.name = if *n == 1 { m.label().to_string() } else { format!("{}{n}", m.label()) };
        }
    }

    /// 枠のジョブを変える（枠のロールは消える）。新しいジョブで使えないスキルは外して覚えておき（[`Member::parked`]）、その件数を返す。
    /// 前に外したもののうち、新しいジョブで使えるものは戻す
    pub fn set_member_job(&mut self, book: &SkillBook, member_id: &str, job: &str) -> usize {
        self.change_slot(book, member_id, job, None)
    }

    /// ジョブを未定に戻し、枠のロールだけにする（None なら空き枠）。置けなくなったスキルの扱いは [`Self::set_member_job`] と同じ
    pub fn set_member_slot_role(&mut self, book: &SkillBook, member_id: &str, role: Option<SlotRole>) -> usize {
        self.change_slot(book, member_id, "", role)
    }

    fn change_slot(&mut self, book: &SkillBook, member_id: &str, job: &str, role: Option<SlotRole>) -> usize {
        let Some(m) = self.members.iter_mut().find(|m| m.id == member_id) else { return 0 };
        (m.job, m.slot_role) = (job.to_string(), role);
        self.label_members();
        let lost = self.park_unusable(book, member_id);
        self.unpark_usable(book, member_id);
        lost
    }

    /// 枠を足す（ロールだけの枠）。足した枠の ID を返す
    pub fn add_member(&mut self, role: Option<SlotRole>) -> String {
        let id = self.new_id("m");
        self.members.push(Member { id: id.clone(), slot_role: role, ..Default::default() });
        self.label_members();
        id
    }

    /// 枠を消す。その枠の割り当てとメモも消え、その枠に向けていたスキルは使う人自身に向く。最後の1枠は消さない（消したら true）
    pub fn remove_member(&mut self, member_id: &str) -> bool {
        if self.members.len() <= 1 || self.member(member_id).is_none() {
            return false;
        }
        let placements: Vec<String> = self.placements.iter().filter(|p| p.member_id == member_id).map(|p| p.id.clone()).collect();
        for id in placements {
            self.remove_placement(&id);
        }
        self.comments.retain(|c| !matches!(&c.target, CommentTarget::Member { member, .. } if member == member_id));
        self.fix_replies();
        self.members.retain(|m| m.id != member_id);
        self.label_members();
        self.clear_missing_targets();
        true
    }

    /// 枠の ID を指しているところを直す（枠そのものは変えない）
    pub(crate) fn replace_member_ids(&mut self, new: &dyn Fn(&str) -> Option<String>) {
        let Plan { events, placements, comments, .. } = self;
        let refs = (placements.iter_mut().flat_map(|p| std::iter::once(&mut p.member_id).chain(&mut p.target)))
            .chain(events.iter_mut().flat_map(|e| &mut e.takers))
            .chain(comments.iter_mut().filter_map(|c| match &mut c.target {
                CommentTarget::Member { member, .. } => Some(member),
                _ => None,
            }));
        for r in refs {
            if let Some(id) = new(r) {
                *r = id;
            }
        }
        for e in events {
            let mut seen = HashSet::new();
            e.takers.retain(|t| seen.insert(t.clone()));
        }
    }

    /// いない枠に向いているスキルを、使う人自身に向ける（シートは、いない人を対象に書けない）
    pub fn clear_missing_targets(&mut self) {
        let Plan { members, placements, .. } = self;
        for p in placements {
            p.target.take_if(|t| members.iter().all(|m| m.id != *t));
        }
    }

    /// その枠で置けなくなったスキルを外して覚えておき、件数を返す
    pub fn park_unusable(&mut self, book: &SkillBook, member_id: &str) -> usize {
        let Some(m) = self.member(member_id) else { return 0 };
        let usable: HashSet<String> = book.for_member(m).iter().map(|s| s.id.clone()).collect();
        let lost: Vec<Parked> = self
            .placements
            .iter()
            .filter(|p| p.member_id == member_id && !usable.contains(&p.skill_id))
            .map(|p| Parked {
                offset: p.event.as_ref().and_then(|e| self.event(e)).map(|e| p.time - e.time),
                comments: self.comments_for(&CommentTarget::Placement(p.id.clone())).cloned().collect(),
                placement: p.clone(),
            })
            .collect();
        for p in &lost {
            self.remove_placement(&p.placement.id);
        }
        let n = lost.len();
        if let Some(m) = self.members.iter_mut().find(|m| m.id == member_id) {
            m.parked.extend(lost);
        }
        n
    }

    /// 覚えておいたスキルのうち、その枠で使えるものを元の場所に戻す
    fn unpark_usable(&mut self, book: &SkillBook, member_id: &str) {
        let Some(m) = self.member(member_id) else { return };
        let usable: HashSet<String> = book.for_member(m).iter().map(|s| s.id.clone()).collect();
        self.unpark(member_id, |p| usable.contains(&p.skill_id));
    }

    /// 覚えておいたスキルを、使えるかによらず、すべての枠で元の場所に戻す。
    /// 3者を合わせるとき、外したスキルも1件ずつ合わせるため（合わせたあとに [`Self::park_unusable`]）
    /// 返すのは、外れたスキルのあった枠。終わったら [`Self::park_again`]
    pub fn unpark_all(&mut self) -> Vec<String> {
        let ids: Vec<String> = self.members.iter().filter(|m| !m.parked.is_empty()).map(|m| m.id.clone()).collect();
        for id in &ids {
            self.unpark(id, |_| true);
        }
        ids
    }

    /// [`Self::unpark_all`] で戻したスキルのうち、使えないものを外し直す
    pub fn park_again(&mut self, book: &SkillBook, seats: &[String]) {
        for id in seats {
            self.park_unusable(book, id);
        }
    }

    fn unpark(&mut self, member_id: &str, which: impl Fn(&Placement) -> bool) {
        let Some(m) = self.members.iter_mut().find(|m| m.id == member_id) else { return };
        let back: Vec<Parked> = m.parked.extract_if(.., |p| which(&p.placement)).collect();
        for Parked { mut placement, offset, comments } in back {
            if self.placement(&placement.id).is_some() {
                continue;
            }
            placement.member_id = member_id.to_string();
            if let Some((e, offset)) = placement.event.as_ref().and_then(|e| self.event(e)).zip(offset) {
                placement.time = e.time + offset;
            }
            self.placements.push(placement);
            self.comments.extend(comments);
        }
        self.clear_missing_targets();
        self.clear_missing_links();
    }

    /// メンバーの並び順を動かす（delta = -1 で左へ、+1 で右へ）
    pub fn move_member(&mut self, member_id: &str, delta: i32) {
        let Some(i) = self.members.iter().position(|m| m.id == member_id) else { return };
        let j = i as i32 + delta;
        if j >= 0 && (j as usize) < self.members.len() {
            self.members.swap(i, j as usize);
            self.label_members();
        }
    }
}
