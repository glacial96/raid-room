//! スプレッドシート同期のコマンドライン版（開発・確認用）。
//!
//! 使い方:
//!   sheets-sync plans <スプレッドシートURL>                       シートのプランの一覧
//!   sheets-sync check <スプレッドシートURL> <プランID>              人の編集を当てた形で読む（書かない）
//!   sheets-sync type  <スプレッドシートURL> <範囲> <値>...        人がブラウザで打つのと同じように書く（確かめる用。例: "'軽減表'!K12" TRUE）
//!   sheets-sync dump  <スプレッドシートURL> <範囲>                 範囲の値を表示
//!   sheets-sync sync  <スプレッドシートURL> <plan.json> [--new] [--local|--remote]
//!       plan.json を同期する。前回の控えとプランIDは plan.json.base / plan.json.planid に置く。
//!       --new: シートに新しいプランとして足す。--local / --remote: ぶつかりをすべてアプリ側 / シート側にする
//!
//! 認証: 環境変数 GOOGLE_SA_KEY_B64（サービスアカウントの鍵 JSON を base64 にしたもの）
//! または GOOGLE_ACCESS_TOKEN（アクセストークン）。

use std::collections::HashMap;
use std::sync::Arc;

use raid_room_core::{Plan, Schedule, SkillLibrary};
use raid_room_net::NativeHttp;
use raid_room_sheets::{
    Choice, PlanChoice, ServiceAccount, Sheets, StaticToken, SyncOutcome, SyncRequest, TokenSource, list_plans, preview, spreadsheet_id,
    sync,
};

fn main() {
    if let Err(e) = futures_lite::future::block_on(run()) {
        eprintln!("エラー: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let http = NativeHttp::shared();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, url) = match (args.first(), args.get(1)) {
        (Some(c), Some(u)) => (c.as_str(), u.as_str()),
        _ => return Err("使い方: sheets-sync <plans|check|sync> <スプレッドシートURL> ...".into()),
    };
    let id = spreadsheet_id(url).ok_or("スプレッドシートのURLが読めません")?;
    let auth: Arc<dyn TokenSource> = if let Ok(b64) = std::env::var("GOOGLE_SA_KEY_B64") {
        let sa = ServiceAccount::from_base64(&b64, http.clone())?;
        eprintln!("サービスアカウント: {}", sa.email());
        Arc::new(sa)
    } else if let Ok(t) = std::env::var("GOOGLE_ACCESS_TOKEN") {
        Arc::new(StaticToken(t))
    } else {
        return Err("GOOGLE_SA_KEY_B64 か GOOGLE_ACCESS_TOKEN を設定してください".into());
    };
    let sheets = Sheets::new(id, auth, http);
    let skills = SkillLibrary::bundled();
    match cmd {
        "plans" => {
            for p in list_plans(&sheets).await? {
                println!("{}\t{}\t{}", p.id, p.title, p.short);
            }
        }
        "type" => {
            let range = args.get(2).ok_or("範囲を指定してください")?;
            let vals: Vec<String> = args.iter().skip(3).cloned().collect();
            sheets.type_values(range, vec![vals]).await?;
            println!("書きました: {range}");
        }
        "dump" => {
            let range = args.get(2).ok_or("範囲を指定してください")?;
            for (i, r) in sheets.values(range).await?.iter().enumerate() {
                println!("{i}: {}", r.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" | "));
            }
        }
        "check" => {
            let plan_id = args.get(2).ok_or("プランIDを指定してください")?;
            let (plan, e) = preview(&sheets, &skills, plan_id).await?;
            println!(
                "シートの人の編集: 追加{} / 変更{} / 削除{}（スキル{}件、コメント{}件）",
                e.added,
                e.changed,
                e.removed,
                plan.placements.len(),
                plan.comments.len()
            );
            for w in raid_room_sheets::notice_texts(&e.warnings).into_iter().chain(raid_room_sheets::notice_texts(&e.notes)) {
                println!("注意: {w}");
            }
        }
        "sync" => {
            let path = args.get(2).ok_or("プランのJSONを指定してください")?;
            let flags: Vec<&str> = args.iter().skip(3).map(String::as_str).collect();
            let local = Plan::from_json(&std::fs::read_to_string(path)?)?.with_id_salt(format!("c{}", std::process::id() % 1000));
            let base = std::fs::read_to_string(format!("{path}.base")).ok().and_then(|s| Plan::from_json(&s).ok());
            let saved_id = std::fs::read_to_string(format!("{path}.planid")).ok().map(|s| s.trim().to_string());
            // 部屋の日程（plan.json.schedule。前回の控えは plan.json.schedule.base）
            let read_schedule = |p: &str| std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Schedule>(&s).ok());
            let schedule = read_schedule(&format!("{path}.schedule")).unwrap_or_default();
            let schedule_base = read_schedule(&format!("{path}.schedule.base"));
            let new_id = format!("plan{}", std::process::id());
            let plan = match (flags.contains(&"--new"), saved_id) {
                (true, _) => PlanChoice::New(new_id),
                (false, Some(id)) => PlanChoice::Existing(id),
                (false, None) => PlanChoice::Unknown(new_id),
            };
            let client = format!("cli{}", std::process::id());
            let mut choices = HashMap::new();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs_f64();
            let (y, m, d) = raid_room_core::schedule::civil_from_days(now as i64 / 86_400);
            let today = raid_room_core::schedule::format_date(y, m, d);
            loop {
                let req = SyncRequest {
                    local: &local,
                    base: base.as_ref(),
                    plan: plan.clone(),
                    choices: &choices,
                    client: &client,
                    now,
                    today: &today,
                    schedule: &schedule,
                    schedule_base: schedule_base.as_ref(),
                    people: &[],
                    shown: &[],
                    known: &[],
                    leavers: &[],
                };
                match sync(&sheets, &skills, &req).await? {
                    SyncOutcome::Done(r) => {
                        std::fs::write(path, r.plan.to_json())?;
                        std::fs::write(format!("{path}.base"), r.plan.to_json())?;
                        std::fs::write(format!("{path}.planid"), &r.plan_id)?;
                        let sched = serde_json::to_string_pretty(&r.schedule)?;
                        std::fs::write(format!("{path}.schedule"), &sched)?;
                        std::fs::write(format!("{path}.schedule.base"), &sched)?;
                        let e = &r.sheet_edits;
                        println!(
                            "同期しました（プラン {}）。シートの人の編集: 追加{} / 変更{} / 削除{}",
                            r.plan_id, e.added, e.changed, e.removed
                        );
                        for n in raid_room_sheets::notice_texts(&e.warnings).iter().chain(&r.notes) {
                            println!("注意: {n}");
                        }
                        break;
                    }
                    SyncOutcome::Conflicts(cs) => {
                        let pick = if flags.contains(&"--local") {
                            Choice::Local
                        } else if flags.contains(&"--remote") {
                            Choice::Remote
                        } else {
                            for c in &cs {
                                println!("ぶつかり: {}（アプリ: {} / シート: {}）", c.label, c.local, c.remote);
                            }
                            return Err("--local か --remote を付けて、もう一度".into());
                        };
                        choices.extend(cs.into_iter().map(|c| (c.key, pick)));
                    }
                    SyncOutcome::ChoosePlan(ps) => {
                        for p in ps {
                            println!("{}\t{}", p.id, p.title);
                        }
                        return Err("シートにプランがあります。プランIDを plan.json.planid に書くか、--new で新しく足してください".into());
                    }
                    SyncOutcome::Busy(who) => return Err(format!("{who} が同期中です。少し待ってから").into()),
                }
            }
        }
        _ => return Err(format!("不明なコマンド: {cmd}").into()),
    }
    Ok(())
}
