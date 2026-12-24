# 実際のログやシートで確かめる道具（CLI）

FF Logs のものは環境変数 `FFLOGS_CLIENT_ID` / `FFLOGS_CLIENT_SECRET`、スプレッドシートのものは `GOOGLE_SA_KEY_B64` か `GOOGLE_ACCESS_TOKEN` が要る。
取り込んだファイルはリポジトリの外に置く。レポートの URL と、実在のキャラクター名は書き残さない（`--anonymize` を付ける）。

| 確かめること | コマンド |
|---|---|
| ログの取り込み | `cargo run -p raid-room-fflogs --features desktop --bin fflogs-import -- <URL> /tmp/plan.json --anonymize`（`--casts` も） |
| リキャストの競合。実際のログで出るなら、スキル定義の誤りを疑う | `cargo run -p raid-room-core --example check_plan -- /tmp/plan.json` |
| 攻撃ごとの HP の判定がログと合うか | `cargo run -p raid-room-core --example hp_check -- /tmp/plan.json` |
| スキル定義とログの食い違い | `cargo run -p raid-room-fflogs --features desktop --bin skill-audit -- <URL>...` |
| 1晩の練習のまとめて照合 | `cargo run -p raid-room-fflogs --features desktop --bin practice-check -- <URL> [plan.json [前の練習日の URL]]` |
| 1晩の練習のまとめて照合 | `cargo run -p raid-room-fflogs --features desktop --bin practice-check -- <URL> [plan.json]` |
| ライブログの直前の回の表（だれの何が効いていたか） | `cargo run -p raid-room-fflogs --features desktop --bin live-check -- <URL> [plan.json]` |
| シートの中のプラン、書かない確認、同期 | `cargo run -p raid-room-sheets --features desktop --bin sheets-sync -- plans <URL>`、`check <URL> <プランID>`、`sync <URL> plan.json`（`type`・`dump` も） |
