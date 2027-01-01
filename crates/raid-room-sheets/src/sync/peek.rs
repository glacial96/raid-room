//! シートに、まだ手元に取り込んでいないものがあるか（docs/specs/sheet-sync.md の 5.14）。シートには書かない。

use super::*;

/// 前に同期したときの部屋。シートの今と比べる
pub struct RoomSeen {
    /// 部屋の名前
    pub title: String,
    /// 軽減表（シートの中の ID と、同期したときの中身）。左の列の順に
    pub plans: Vec<(String, Plan)>,
    /// アプリで消して、まだ同期していない軽減表（シートの中の ID）
    pub removed: Vec<String>,
    pub schedule: Schedule,
    pub people: Vec<Person>,
    /// 手元で足すものの ID に付ける文字列（`Plan::id_salt`）
    pub id_salt: String,
    pub today: String,
}

/// 今同期したら、手元に届くものがあるか。
///
/// 手元の直しには関わらないように、控えを「アプリの今」として同期の中身を組み立て、控えと違うものが出てくるかを見る。
/// 自分の同期が書いたものは控えと同じなので、数えない。
/// 読めたのに、この版では扱えないもの（新しい版・新しいパッチ）があれば true。同期を押せば、理由が出る
pub async fn room_has_news(sheets: &Sheets, skills: &SkillLibrary, seen: &RoomSeen) -> Result<bool, Error> {
    let f = fetch(sheets).await?;
    match check_schema(&f).and_then(|_| has_news(&f, skills, seen)) {
        Err(Error::Format(_)) => Ok(true),
        found => found,
    }
}

fn has_news(f: &Fetched, skills: &SkillLibrary, seen: &RoomSeen) -> Result<bool, Error> {
    let there: Vec<String> = f.canon.plans().into_iter().map(|p| p.id).filter(|id| !seen.removed.contains(id)).collect();
    // 軽減表が足された・消された・並べ替えられた
    if f.info["properties"]["title"].as_str() != Some(&seen.title) || !there.iter().eq(seen.plans.iter().map(|p| &p.0)) {
        return Ok(true);
    }
    let choices = HashMap::new();
    for (id, plan) in &seen.plans {
        let plan = plan.clone().with_id_salt(seen.id_salt.clone());
        let req = SyncRequest {
            local: &plan,
            base: Some(&plan),
            plan: PlanChoice::Existing(id.clone()),
            choices: &choices,
            client: "",
            now: 0.0,
            today: &seen.today,
            schedule: &seen.schedule,
            schedule_base: Some(&seen.schedule),
            people: &seen.people,
            people_base: &seen.people,
        };
        let Planned::Write(w) = plan_sync(f, skills, &req)? else { return Ok(true) };
        let r = &w.report;
        if r.plan.to_json() != plan.to_json() || r.schedule != seen.schedule || r.people != seen.people {
            return Ok(true);
        }
    }
    Ok(false)
}
