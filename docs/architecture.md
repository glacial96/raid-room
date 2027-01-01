# アーキテクチャ

コードの全体の形と、守る決まり。機能ごとの詳しい仕様は [specs/](README.md)、理由と捨てた案は [decisions.md](decisions.md)。

## 層

| クレート | 役割 | 依存してよいもの |
|---|---|---|
| `raid-room-core` | データ（Plan・Schedule）、スキル定義、計算。テストをここに厚くする | なし |
| `raid-room-net` | 通信の約束（`Request` / `Response` / `Http`） | なし |
| `raid-room-store` | 手元の保存（何をどのキーに、どの形で） | core |
| `raid-room-fflogs` | ログ → Plan、FF Logs の API | core・net |
| `raid-room-sheets` | スプレッドシートの形、人の編集の取り込み、同期、Google の API | core・net |
| `raid-room-app` | 画面（GPUI）、起動、OS とのつなぎ（`platform/`）。全部をつなぐ | すべて |

- 向きは `cargo xtask lint` が確かめる。store・fflogs・sheets は互いに依存しない（つなぐのは app）
- GPUI を使うのは app だけ。コンパイルが重いので、app の外に置けるものは外に置く（`cargo xtask check --fast` で速く確かめられる）
- app 以外は WebAssembly 向けにもコンパイルできる状態を保つ（[web.md](specs/web.md)）

## OS に触れる場所

ファイル・時計・乱数・環境変数・スレッド・通信の送信は、決めた場所だけに書く。ほかの場所では引数で受け取る。これも `cargo xtask lint` が確かめる。

| もの | 場所 |
|---|---|
| ファイルの場所、時計、乱数、アイコンの取得、ログインの選び方、新しい版の確認 | `raid-room-app/src/platform/` |
| 保存（キーと中身の読み書き） | `raid-room-store` の `Store`（デスクトップは `FileStore`、テストは `MemoryStore`） |
| 通信 | `raid_room_net::Http`（デスクトップは `NativeHttp`） |
| ブラウザでのログイン | net の `loopback.rs`、sheets の `desktop_login.rs`（`desktop` 機能）、fflogs の `login.rs` |

## 機能を足すときの型

機能は縦に1本通す。日程（[schedule.md](specs/schedule.md)）が見本。

1. 部屋に1つのデータか、プランごとのデータかを決める
2. core: データと計算、テスト。保存形式に足す項目は `#[serde(default)]`
3. sheets: 正本タブ（`canon.rs`）→ 表示用のタブと人の編集の当て方 → 合わせ方（`merge.rs`）→ 流れ（`sync/`）
4. store: 手元に保存するものがあれば
5. app: `view/<機能>.rs` に画面、`view/tests.rs` に操作のテスト、部屋のものなら左の列（`sidebar.rs`）に行

画面の状態は、機能のファイルに構造体を置き、`PlannerView` には1項目だけ足す（見本: `live.rs` の `LiveLog`、`side_comments.rs` の `CommentBox`、`schedule.rs` の `Days`）。入力欄と購読もその構造体の `new` で作り、ほかのファイルから触るものだけ `pub(super)` にする。`PlannerView` に直接置くのは、開いているプランと部屋、選択、スクロールのような、どの機能も使うものだけ。
入力欄を足したら、`view/mod.rs` の `input_focused`（入力中の Delete や矢印が、選んでいる攻撃や軽減に効かないように）、`bound.rs` の `commit_inputs`（閉じる・同期の前に確定する）、`edit.rs` の `names_stale` にも足す。

シートに出さない機能（分析など）は 2 と 5 だけでよい。

## データ

### Plan（共有するもの。スプレッドシートの正本タブに1行1件で入る。`sheet-sync.md`）

| 型 | 中身 |
|---|---|
| `Plan` | タイトル、`members`、`phases`、`events`、`placements`、`comments`、ID 採番用の `next_id` |
| `Member` | ID（`m1`…）、名前、ジョブ（`DRK` など） |
| `BossEvent` | 時刻（秒）、名前、物理 / 魔法 / 特殊、全体・T強、T強を受けるタンク、被弾人数、最大ダメージ。オートアタックの区間なら長さと回数（[auto-attacks.md](specs/auto-attacks.md)） |
| `Placement` | だれが（member）、どのスキルを（skill_id）、いつ（秒）、一緒に動く攻撃（なくてもよい。[links.md](specs/links.md)） |
| `Comment` | 対象（`CommentTarget`: 攻撃 / 配置 / メンバーと時刻 / 時刻 / プラン全体）、書いた人、本文、`reply_to`（返信のとき。対象は返信先と同じ）。返信の付いたコメントを消すと、本文が「（消されたコメント）」、書いた人が空になる（`is_removed`）。`resolved` は解決済み（元のコメントに付ける。部屋のみんなで1つ。使うのはプラン全体へのものだけ） |

- 保存は JSON。先頭に保存形式の版（`format_version`。今は 1、ないものは 1 とみなす）を書く。読むときは `Plan::migrate` で古い版から今の形に移し、今のアプリより新しい版は読まない（知らない項目を落として保存し直すと壊すため）
- 足すだけの項目は `#[serde(default)]` にして、版は上げない。消した項目は読み飛ばす
- ID は文字列で、プランの中だけで一意（`p12`、`c3`）。アプリで足したものは末尾に起動ごとのでたらめな文字列が付く（`p12x7k`）。2人が別々のアプリで同時に足しても ID がぶつからないように

### 部屋と日程（`rooms.md`・`schedule.md`）

部屋 ＝ 1つのスプレッドシート。日程・出欠（`Schedule`・`Session`・`Reply`。`raid-room-core` の `schedule.rs`）は部屋に1つで、プランとは別に持つ。部屋のメンバー（`Person`）は名前と、メイン・サブのジョブ。プランの枠はジョブだけで、メンバーとは結び付けない（`sheet-sync.md` の 5.12）。
出欠はメンバーの名前で結ぶ。手元では部屋ごとのファイル（`storage::Room`: 部屋の名前と変えた名前、メンバー（`people` は前回の同期のもの、`edited_people` はアプリの直し）、日程、前回の同期の控え、部屋から外したプラン）。部屋に出していないプランは「自分だけ」（`LOCAL_ROOM`）。

### PlanMeta（その PC だけのもの。共有しない）

入っている部屋（`room`）、シートの中のプランの ID（`sheet_plan`）、最後に同期した状態（`synced`。次の同期で、アプリで直したところを見分ける控え）、隠しているメンバー。

### SkillLibrary（パッチごとの SkillBook）

`crates/raid-room-core/data/skills/<パッチ>.toml`（パッチごとに1ファイル）を同梱し、設定フォルダの `skills.toml` があればスキル1つずつ重ねる。
プランは `game_version`（どのパッチの定義で作ったか）を持ち、その版の定義で読む。パッチを変えるのは利用者で、変える前に引き継ぐ・移す・外すスキルの一覧を出す（`patch.rs`、決まりは `skills-update.md`）。
スキルは効果時間・リキャスト・軽減率（物理 / 魔法）・対象・チャージ・同じリキャストを共有するグループ・アイコンを持つ。

## 保存先

| もの | 場所（Windows） | 備考 |
|---|---|---|
| プラン | `%LOCALAPPDATA%\RaidRoom\plans\<ID>.json` と `.meta.json` | 編集のたびに自動保存 |
| 部屋（日程） | `%LOCALAPPDATA%\RaidRoom\rooms\<シートの ID>.json`（部屋に入っていなければ `local.json`） | 編集のたびに自動保存 |
| 練習日の控え | `%LOCALAPPDATA%\RaidRoom\practice\<プランの ID>.json` | 「まとめて照合」のたびに保存。共有しない（`specs/practice-review.md`） |
| 書きかけのコメント | `%LOCALAPPDATA%\RaidRoom\drafts.json` | 閉じるときに保存。共有しない |
| 画面の設定 | `%APPDATA%\RaidRoom\ui.json` | テーマ、表示の切り替え、最後にいた部屋と開いたプラン、入ったことのある部屋、部屋ごとの「自分」の名前 |
| FF Logs のログイン | `%APPDATA%\RaidRoom\fflogs.toml`（自分のクライアントの ID）と `fflogs_token.json` | ログインしたときに保存。ログアウトするとトークンだけ消す |
| Google のトークン | `%APPDATA%\RaidRoom\google_token.json` | リフレッシュトークンとスコープ |
| アイコン | `%LOCALAPPDATA%\RaidRoom\icons\` | 初回に、スキルは FF Logs の画像配信、ジョブとロールは XIVAPI から取得 |

## FF Logs の取り込み

1. URL からレポートと戦闘を取り出す → ログインした人のトークンで `/api/v2/user` を読む（本人が見られる非公開のレポートも読める）。Client Credentials（公開レポートのみ）は、開発用の環境変数とコマンドライン版だけ
2. 被弾・詠唱・味方のスキル使用を GraphQL で取る
3. `convert.rs` で Plan にする
   - 攻撃: 同じ技の1秒以内の被弾を1件に。6人以上なら全体攻撃、タンクだけ2人以下かつ15万以上なら T強。オートアタックは続いている区間を1件に
   - 軽減: ログのスキル名をスキル定義の `name` と照合。名前の言語は API の送り先のホストで決まるので、貼られた URL の言語によらず `ja.fflogs.com` に問い合わせる。定義は、ログの日付のパッチの版を使い、取り込んだプランもその版になる
4. 反映のしかた: 新しいプラン / 置き換え / 攻撃だけ差し替え（`replace_events`）/ 照合（`compare_with_log`。プランは変えない）

## スプレッドシートの同期

詳しくは [sheet-sync.md](specs/sheet-sync.md)（正本と同期）と [sheet-layout.md](specs/sheet-layout.md)（表の見た目）。

### タブ

| タブ | 種類 | 用途 |
|---|---|---|
| `_meta`・`_plans`・`_members`・`_phases`・`_events`・`_placements`・`_comments`・`_barriers` | 正本（非表示） | 1行 ＝ 1件。列は名前で読み書き（`canon.rs`） |
| `_schedule`・`_attendance`・`_people` | 正本（非表示。部屋に1つ） | 練習日と出欠、部屋のメンバー |
| 軽減表（1つに1枚） | 表示（人が直す） | 流行の形のチェック表。列のジョブは見出しで選び、コメントはメモの列に書く。行ごとに「書き出したときの値」を隠し列に持つ |
| メンバー | 表示（人が直す。部屋に1つ） | 名前と、メイン・サブのジョブ（`roster.rs`） |
| 日程 | 表示（人が直す。部屋に1つ） | 練習日と出欠（`schedule_view.rs`） |

### 同期（`sync/`）

- アプリの「同期」1つで: 正本を読む → 表示用のタブの人の編集を当てる（`layout/` の `apply_grid_edits`、`roster.rs`）→ アプリの変更と3者で合わせる（`merge.rs`）→ 正本と表示を1回の `batchUpdate` で書く
- 書くものを決める部分（`plan_sync`）は通信しない。テストはここに置く
- ぶつかり（両方が同じ項目を違う値に）があれば何も書かずに返し、アプリで選んでもらう

### 認証（`platform/google.rs` の順）

1. 環境変数（`GOOGLE_ACCESS_TOKEN`、`GOOGLE_SA_KEY_B64`）… 開発・CLI 用
2. 設定フォルダの `service_account.json` … 開発用。ログインなしでリンク共有のシートを読み書きできる。シートは作れない
3. 設定フォルダの `google_client.json` … 自分の OAuth クライアントを使う人向け
4. ビルドに入れた OAuth クライアント … 通常はこれ。`build.rs` が `secrets/` の `client_secret_*.json` を読む（[release.md](runbooks/release.md)）

通常の流れはユーザーの OAuth（PKCE ＋ ループバック）で、スコープは `drive.file` だけ。触れるのは、アプリで作ったシートと、本人がブラウザで選んだシート。
ほかの人が作ったシートは、ログインの URL に `trigger_onepick` とシートの ID を付けて、Google の画面で選んでもらう（`InstalledApp::start_login`）。貼った URL があるログインではその場で、なければ、同期で開けなかったとき（403・404）に案内を出す（`view/google_login.rs`）。
「作る」は Sheets API でシートを作り、Drive API（`drive.file`）で「リンクを知っている全員・編集者」の権限を付ける。
スコープを変えると、保存済みのトークンは使わずにログインし直しになる。

## 画面（raid-room-app/src/view）

| ファイル | 中身 |
|---|---|
| `mod.rs` | `PlannerView` の状態、起動、全体の配置、キー操作 |
| `edit.rs` | データの変更（refresh / changed / undo / redo）、列幅などの計算 |
| `toolbar.rs`・`header.rs`・`body.rs`・`timeline.rs` | ツールバー、ジョブの見出し、時間軸（チップ・メモと横スクロールバーは body、背景の線・攻撃の行・目印は timeline） |
| `side.rs`・`side_event.rs`・`side_member.rs`・`side_comments.rs` | 右パネル（概要と配置したスキル / ボスの攻撃と HP の判定 / スキルを置く一覧とメンバー / コメント） |
| `disk.rs` | ほかのウィンドウが同じプランを保存したときの知らせと、両方の編集の合わせ方 |
| `history.rs` | 元に戻す / やり直しの履歴（プランごと。画面に依存しない） |
| `time_input.rs` | 選んでいる攻撃・スキルの時刻を打ち込む欄 |
| `members.rs`・`people.rs` | メンバーの画面と、部屋の人の変更（元に戻す、出欠と「自分」の名前の付け替え） |
| `jobs.rs` | ジョブ・ロールのアイコンと、ジョブを選ぶ格子 |
| `mine.rs` | 「自分」を選ぶ、自分の担当 |
| `import.rs`・`fflogs_login.rs`・`review.rs` | FF Logs: 取り込み、ログイン、練習のログとの照合 |
| `room.rs`・`sidebar.rs`・`start.rs` | 部屋に入る・作る・移る、左の列、初めの画面 |
| `sheets.rs`・`google_login.rs` | 部屋の同期と知らせの欄、Google のログインとシートを選ぶところ |
| `sheet_watch.rs` | シート側で変わったものに、同期の前に気づく（矢印の点） |
| `sync_news.rs` | 同期で変わったものの一覧（集め方と見せ方。比べるのは sheets の `changes.rs`） |
| `plans.rs` | プランを開く・足す・複製・部屋に出す・削除 |
| `schedule.rs` | 日程の画面（表） |
| `schedule_edit.rs` | 日程の表の上での編集（日付・時刻・メモの欄、出欠をまとめて付ける） |
| `calendar.rs` | 日付を選ぶカレンダー（練習日をまとめて足す、日付を直す） |
| `schedule_history.rs` | 日程の元に戻す / やり直し（部屋ごと。画面に依存しない） |
| `board.rs` | 表の計算結果と見ている位置（`Board`）、描く表（`Table`）。軽減表とログの画面が同じ描き方を使う。ログの表は `editable()` が false |
| `live.rs` | 「振り返り」と「ログから軽減を見る」の取得・回の選び方・上の帯（保存しない） |
| `log_marks.rs`・`live_side.rs` | ログの表にだけ重ねる印 / 読むだけの右パネル |
| `patch.rs` | スキル定義のパッチを見る・変える |
| `bound.rs` | 入力欄と、選んでいるものの名前の結び付け。書いて確定する欄は `bound_field` で出し、`commit_inputs` で確定する |
| `tests.rs`・`room_tests.rs`・`people_tests.rs`・`comment_tests.rs` | ヘッドレスのウィンドウでクリックして確かめるテスト |

- `PlannerView` は、共通の状態と、機能ごとの構造体を持つ（「機能を足すときの型」）。プランの変更は `changed()` を通し、そこで保存・元に戻す用の記録・分析の再計算をする
- 通信の途中でプランや部屋を切り替えさせない（結果の書き先を取り違えないため）
