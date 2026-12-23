# CLAUDE.md

レイドルーム（raid-room）: FF14 の高難度レイド向けの軽減表を、みんなで作って共有するアプリ。Rust ＋ GPUI のデスクトップアプリ（主な利用は Windows）。
FF Logs のログから軽減表を作り、Google スプレッドシートでメンバーと共有する。

- **迷ったら最初に読む:** 目指すところと判断の基準 `docs/vision.md`　自律開発の手順と任されている範囲 `docs/cycle.md`　これまでの結果 `docs/cycle-log.md`
- 設計: `docs/design.md`　画面の方針: `docs/ui-design.md`　課題: `docs/issues.md`　ストーリー: `docs/user-stories.md`
- Windows で確かめること: `docs/windows-check.md`
- スプレッドシートの形: `docs/sheet-layout.md`　Web 版の設計: `docs/web.md`　空き枠・野良: `docs/party-slots.md`　HP の判定: `docs/hp-check.md`
- スプレッドシートの正本と同期: `docs/sheet-sync.md`　スキル定義の直し方（パッチのあと）: `docs/skills-update.md`　部屋と日程・出欠: `docs/schedule.md`　ログとの照合: `docs/practice-review.md`

## コマンド

```bash
cargo run -p raid-room-app                     # 起動
cargo test --workspace                          # すべてのテスト（UI のヘッドレステストを含む）
cargo check -p raid-room-app --target x86_64-pc-windows-msvc   # Windows 向けの型チェック（リンクはしない）
cargo check -p raid-room-core -p raid-room-net -p raid-room-sheets -p raid-room-fflogs --lib --target wasm32-unknown-unknown  # Web 向けにロジックがコンパイルできるか
cargo run -p raid-room-core --example check_plan -- plan.json  # プランの競合を一覧（スキル定義の誤りを探す）
cargo run -p raid-room-core --example hp_check -- plan.json    # 攻撃ごとの HP の判定を一覧（判定がログと合うか見る）
cargo run -p raid-room-fflogs --features desktop --bin fflogs-import -- <URL> out.json --anonymize
cargo run -p raid-room-fflogs --features desktop --bin skill-audit -- <URL>...  # スキル定義とログを見比べる（効果時間・リキャスト・定義にないスキル）
cargo run -p raid-room-fflogs --features desktop --bin practice-check -- <URL> [plan.json]  # 1晩の練習をまとめて照合（よくずれる軽減）
cargo run -p raid-room-sheets --features desktop --bin sheets-sync -- plans <URL>  # check / sync / type / dump も。環境変数 GOOGLE_SA_KEY_B64 か GOOGLE_ACCESS_TOKEN が要る
```

- `cargo test` は `target/debug/raid-room` を作り直さない。画面を見る前に `cargo build -p raid-room-app`
- Windows 向けの release ビルドは Linux では通らない（gpui の d3d11 のビルドスクリプト）。debug の `cargo check` で確かめる
- 画面の確認（Linux）: `Xvfb :99 -screen 0 1600x1000x24 &` → `DISPLAY=:99 ./target/debug/raid-room &` → `import -window root shot.png`、操作は `xdotool`

## 構成

| クレート | 役割 |
|---|---|
| `raid-room-core` | データ（Plan など）、スキル定義（`data/skills/<パッチ>.toml`。パッチごと、`SkillLibrary`）、パッチの変更（`patch.rs`）、分析（軽減率・競合・照合・HP の判定） |
| `raid-room-net` | 通信の約束（`Request` / `Response` / `Http` トレイト）。デスクトップの送り方（ureq）は `native` 機能 |
| `raid-room-fflogs` | FF Logs API からの取り込み |
| `raid-room-sheets` | Google の認証とスプレッドシートの同期（正本タブ `canon.rs`、表示と人の編集 `layout.rs`、3者の合わせ `merge.rs`、流れ `sync.rs`） |
| `raid-room-app` | 画面（`src/view/`）、保存（`storage.rs` が `store.rs` の `Store` トレイトを通す。Google の認証の選び方は `storage/google.rs`）、配色（`theme.rs`） |

sheets・fflogs の通信は async で、`Http` を受け取る。デスクトップだけのもの（ループバックでのログイン、CLI）は各クレートの `desktop` 機能。

## 守ること

### 画面

- **基本はアイコン。** 文字はアイコンで分からないところとデータだけ。アイコンのボタンには必ずツールチップ
- **スキル名は正式名称。** 略称は使わない（途中で切れた名前も略称と同じなので出さない）
- 物理 / 魔法は文字にせず、アイコン（剣 / 杖）とツールチップ。タンク強攻撃は「T強」、全体攻撃は「全体」
- 「点」のような意味の分からない印は使わない。コメントはコメントのアイコン
- 0件・正常は出さない。異常があるときだけアイコンと件数
- 色はすべて `theme.rs` の関数から取る（ライト / ダーク）
- 新しい Lucide アイコンは `main.rs` の `icon_assets!` に足さないと表示されない
- 文言は日本語。ユーザーは固定パーティのメンバーで、技術者ではない前提で書く

### Web 版を見越して（`docs/web.md`）

- `raid-room-core`・`raid-room-sheets`・`raid-room-fflogs` の処理に、ファイル・スレッド・ブロッキングの通信・今の時刻を直接書かない。必要なものは引数で受け取る
- `raid-room-core`・`raid-room-net`・`raid-room-sheets`・`raid-room-fflogs`（`desktop` 機能なし）は WebAssembly（`wasm32-unknown-unknown`）向けにコンパイルできる状態を保つ
- 通信は `raid_room_net::Http` を通す（ureq を直接使わない）。保存は `storage.rs` から `Store` を通す（`std::fs` を直接使わない。アイコンの画像とデスクトップのログインのトークンだけは例外）
- 画面（`src/view`）から OS に依存するもの（ファイル・通信・ブラウザを開く）を呼ぶときは、`storage.rs` など1か所を通す

### データと秘密

- コミットするデータに実在のキャラクター名を入れない（MT / ST / H1 / H2 / D1… を使う）
- 秘密情報（FF Logs の Secret、Google のクライアント JSON・トークン、サービスアカウントの鍵）はコミットしない。
  `client_secret*.json` と `google_client.json` は `.gitignore` 済み
- 保存形式に項目を足すときは `#[serde(default)]` を付け、古いデータを読めるようにする（足すだけなら版は上げない）
- 項目の名前・意味・形を変えるときは、`plan.rs` の `FORMAT_VERSION` を上げ、`Plan::migrate` に古い版からの移し方とテストを足す

### テスト

- core・sheets の計算にはユニットテストを書く。画面の操作は `view/tests.rs` に書く
- `view/tests.rs` で `use super::*` は使わない（gpui_kit の `test` マクロまで取り込んで、展開が循環する）。必要なものだけ取り込む
- クリックで探したい `div` には `.id(...)` と `.test_support()` を付ける（本番では何もしない）
- テストのウィンドウは `Startup::offline(plan)` で開く（保存や通信をしない。FF Logs の認証情報もないものとして扱う）

### Git

- コミットメッセージは英語で要点を1行、本文に理由。モデル名は書かない
- 強制 push はしない。PR のマージ・承認は人がする
