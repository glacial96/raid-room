# Web 版の設計

今はデスクトップアプリ（Windows）として作っているが、同じ機能をブラウザでも使えるようにする前提で設計する。
すぐに Web 版を作るわけではない。**今のうちに、あとで Web 版を作るときに作り直しになる書き方を避ける**のが目的。

## 調べたこと（2026-12-20）

| 項目 | 結果 |
|---|---|
| `raid-room-core` を WebAssembly（`wasm32-unknown-unknown`）向けにコンパイル | **そのまま通る**（データ・分析は Web でも使える） |
| `raid-room-sheets`・`raid-room-fflogs` | **通らない**。通信に使っている `ureq`（ブロッキング・OS の TLS）が原因（`getrandom`・`openssl-sys`） |
| 画面の部品（GPUI / gpui-kit） | gpui-kit に Web 用の土台（`gpui_kit::web` = `gpui_platform_web`）がある。最小の画面（日本語の文字を出すだけ）が、stable の Rust で **Web 向けにコンパイルできた**（`default-features = false` にして、スレッドを使う `web-threads` を外す。`web-threads` は nightly が要る） |
| Web 用の土台の中身 | 文字はブラウザの canvas で描く（日本語のフォントはブラウザのものが使える見込み）、日本語入力（IME）用の隠し入力欄（`ime_mirror`）、`fetch` を使う HTTP クライアントがある |
| まだ確かめていない | 実際にブラウザで動かすこと（JS とのつなぎ・HTML）、IME で日本語が打てるか、表のスクロール・ドラッグの重さ |

## 方針

**画面のコードはデスクトップと Web で共有する（GPUI の Web 用の土台を使う）。**
違うのは「通信・保存・ログイン・外部を開く」の部分だけにして、そこを差し替えられる形にする。

捨てた案:

| 案 | 捨てた理由 |
|---|---|
| Web は HTML で別に作る（Leptos・TypeScript など）、ロジックだけ共有 | 画面を2つ作り続けることになる。この表（時間軸・チップ・ドラッグ）は作り込みが多い |
| デスクトップも Web 技術にする（Tauri など） | 今の画面を作り直しになる |

GPUI の Web 用の土台が実用にならなかった場合（IME が打てない、重いなど）は、ロジック（core・sheets・fflogs）を共有したまま、Web の画面だけ HTML で作る案に切り替える。
そのためにも、ロジックは画面と通信から切り離しておく。

## 分ける境目

```
raid-room-core      データ・分析（今のまま。Web でも動く）
raid-room-sheets    表の形・差分の取り込み（純粋な処理）＋ Google API の「要求を作る・応答を読む」
raid-room-fflogs    取り込みの変換（純粋な処理）＋ FF Logs API の「要求を作る・応答を読む」
mitigation-platform  差し替える部分の約束（トレイト）: 通信 / 保存 / ログイン / 外部を開く
mitigation-ui        画面（今の src/view）。platform のトレイトだけを使う
mitigation-desktop   起動・ウィンドウ・platform のデスクトップ版（ureq、ファイル、ループバックのログイン）
mitigation-web       起動・platform の Web 版（fetch、IndexedDB、ブラウザのログイン）
```

今の `raid-room-app` が `ui` と `desktop` に分かれる。今すぐ分ける必要はなく、下の「今やること」を守っていれば、あとで機械的に分けられる。

### 1. 通信: 「要求を作る」と「送る」を分ける

`sheets`・`fflogs` の API 呼び出しは、今は `ureq` で直接送っている。これを次のように分ける。

- **要求を作る**: メソッド・URL・ヘッダー・本文を組み立てる（純粋な関数。Web でも動く）
- **応答を読む**: 状態コードと本文から結果を作る（純粋な関数）
- **送る**: `Http` トレイト（`async fn send(Request) -> Response`）。デスクトップは `ureq`（裏のスレッド）、Web は `fetch`

`sync` のような何回か通信する処理は `async` にして、`Http` を引数で受け取る。

### 2. 保存: `Store` トレイト

`storage.rs` はファイルを直接読み書きしている。キーと文字列の読み書き（`get`・`put`・`delete`・`list`）を `Store` トレイトにする。

| 保存するもの | デスクトップ | Web |
|---|---|---|
| プラン・付属情報・画面の設定 | 今のフォルダのファイル | IndexedDB（ブラウザごと。消えることがあるので、スプレッドシートとの同期が正本） |
| スキル定義の上書き（設定フォルダの `skills.toml`。同梱の定義に重ねる） | 設定フォルダのファイル | なし（同梱の定義だけ）か、ファイルを選んで読み込む |
| アイコンのキャッシュ | ファイル | ブラウザのキャッシュに任せる |

### 3. ログイン

| | デスクトップ | Web |
|---|---|---|
| Google | 今の方式（PKCE ＋ ループバック、デスクトップ型のクライアント） | Google Identity Services のトークンクライアント（**Web 型の OAuth クライアント**を別に作る。承認済みの JavaScript 生成元にホストの URL を登録）。リフレッシュトークンは持たず、切れたらポップアップで取り直す |
| FF Logs | 今の方式（各自のクライアント ID と Secret）か、PKCE | **PKCE が必須**（Secret をブラウザに置けない）。FF Logs の API がブラウザからの呼び出し（CORS）を許すか要確認。だめなら小さな中継（Cloudflare Workers など）が要る |

FF Logs を PKCE にすると、デスクトップでも「クライアントを作る」手順がなくなる。Web 版を作るなら、先にデスクトップで PKCE にしておくのがよい。

### 4. そのほか

| 項目 | デスクトップ | Web |
|---|---|---|
| 外部を開く（ブラウザ、シート） | `cx.open_url` | `window.open`（GPUI の Web 用の土台が対応しているか要確認） |
| クリップボード | GPUI | ブラウザのクリップボード API（ユーザーの操作の中でだけ書ける） |
| 裏の処理 | スレッド | スレッドなし（通信は async で待つだけにする。重い計算は今はない） |
| スキルのアイコン | FF Logs の画像配信から取ってファイルに保存 | 同じ画像を直接読む（CORS の確認が要る。だめなら自分のホストに置く） |
| 配布 | exe（GitHub Releases） | 静的なページ（GitHub Pages。本番リポジトリは公開なので無料で置ける） |

## 今やること（デスクトップを作りながら守る）

1. **core・sheets・fflogs の処理に、ファイル・スレッド・ブロッキングの通信・今の時刻を直接書かない。** 必要なものは引数で受け取る（CLAUDE.md に書いた）
2. ✅ **sheets・fflogs の通信を「要求を作る / 送る / 応答を読む」に分ける**（2026-12-20）
   - 新しいクレート `raid-room-net`: `Request` / `Response` / `Http` トレイト（async）/ 今の時刻（`now_secs`。Web ではブラウザの時計）。デスクトップの送り方 `NativeHttp`（ureq）は `native` 機能
   - sheets・fflogs の通信は async になり、`Http` を受け取る。ループバックでのログインと CLI は `desktop` 機能
   - core・net・sheets・fflogs は、どれも `wasm32-unknown-unknown` 向けにコンパイルできる
3. ✅ **`storage.rs` を `Store` トレイトの上に載せる**（2026-12-20。`store.rs`。デスクトップは `FileStore` で、キーは以前のファイルの場所と同じ。テスト用の `MemoryStore` は Web 版の見本）
4. ✅ **FF Logs を PKCE にする**（2026-12-20。デスクトップで実装。未検証。FF Logs の API はどのオリジンからの呼び出しも許している（CORS）ことを確認したので、Web 版から直接呼べる見込み）
   - ブラウザでのログインと 127.0.0.1 で受け取る部分は `raid_room_net::loopback` にまとめ、Google と共通にした
5. **試作（スパイク）**: GPUI の Web 用の土台で、日本語の表示・IME での入力・スクロールとドラッグを、実際のブラウザで確かめる。ここで「画面を共有する」方針でよいかを決める

2 と 3 は本番リポジトリへ移す前でも後でもよい。1 は今から守る。

## 決めること

| # | 決めること | おすすめ |
|---|---|---|
| W1 | Web 版の画面を GPUI で共有するか、HTML で別に作るか | 共有（スパイクで IME と重さを確かめてから決定） |
| W2 | Web 版のホスト | 本番リポジトリの GitHub Pages |
| W3 | Web 版の Google のクライアント | 本番用の Google Cloud プロジェクトに、Web 型のクライアントを追加 |
| W4 | FF Logs の接続 | PKCE（デスクトップも同じにする） |
| W5 | Web 版でのデータの置き場所 | ブラウザ（IndexedDB）。スプレッドシートを正本にして、消えても戻せるようにする |
