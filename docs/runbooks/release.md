# アプリを配る（ログインの設定とリリース）

配る人（作者）がやること。ログイン用のクライアントは、最初に1回だけ用意する。

置き場所はリポジトリの `secrets/`（中身はコミットされない）。リポジトリ直下に置いたものも読むが、新しく置くときは `secrets/` にする。

## FF Logs のログインを入れる

1. FF Logs の [クライアントのページ](https://www.fflogs.com/api/clients/) で「Create Client」
   - 名前: アプリの名前（ログインのときに利用者に見えます）
   - Redirect URLs: `http://127.0.0.1:53135/`（このとおりに。アプリはこのポートで受け取ります）
   - **Public Client にチェックを入れる**（シークレットを持たないクライアント。PKCE でログインします）
2. できたクライアントの ID を、`secrets/fflogs_client_id.txt` に書く（ID だけ。`.gitignore` 済み）。
   ビルドのたびに読み込まれます。環境変数 `RAID_ROOM_FFLOGS_CLIENT_ID` でも可

## Google のログインを入れる

アプリに「Google でログイン」の設定（OAuth クライアント）を入れてビルドします。

1. [Google Cloud コンソール](https://console.cloud.google.com/)でプロジェクトを作り、「Google Sheets API」と「Google Drive API」を有効にする
2. 「Google Auth Platform」（OAuth 同意画面）を設定する
   - データアクセス（スコープ）に `https://www.googleapis.com/auth/spreadsheets` と `https://www.googleapis.com/auth/drive.file` を追加する
   - 対象を「外部」にし、公開ステータスは「テスト」のままにして、**アプリからログインする人を全員「テストユーザー」に追加する**（Gmail のアドレス。100人まで）。
     ブラウザで開くだけのメンバーは追加しなくてかまいません
   - テストのままだと、ログインが7日で切れて週に1回ほどログインし直しになり、ログインのときに「Google はこのアプリを確認していません」の画面が出ます（「続行」で進めます）
   - `spreadsheets` は Google の「センシティブな権限」なので、「本番環境」にするには Google の確認（プライバシーポリシーのページなどの提出）が要ります。固定パーティで使う間は「テスト」のままが手軽です
3. 「クライアント」で、種類「デスクトップ アプリ」のクライアントを作る（既にデスクトップ型のものがあれば、それを使い回してかまいません）
4. クライアントの画面で「JSON をダウンロード」し、そのファイル（`client_secret_….json`）を**名前を変えずに `secrets/` に置く**。
   あとはふつうに `cargo build --release -p raid-room-app` するだけで、ビルドのたびに読み込まれます（一度置けば、もう何もしなくてよい）。
   このファイルは `.gitignore` に入っているのでコミットされません。
   （CI などでファイルを置けないときは、環境変数 `RAID_ROOM_GOOGLE_CLIENT_ID` / `RAID_ROOM_GOOGLE_CLIENT_SECRET` でも渡せます。こちらが優先です）

デスクトップアプリのクライアントシークレットは、Google の仕様でも「秘密にできないもの」として扱われます。exe に入っていても、それだけで誰かのデータが読めるわけではありません（ログインした本人が許可した、そのアプリで作ったファイルだけ）。

<details>
<summary>開発者向け: サービスアカウントで使う</summary>

サービスアカウントの鍵の JSON を `service_account.json` という名前で設定フォルダ（Windows: `%APPDATA%\RaidRoom\`、Linux: `~/.config/RaidRoom/`）に置くと、ログインなしで、「リンクを知っている全員が編集できる」シートか、そのアカウントに共有したシートを読み書きします。サービスアカウントは新しいシートを作れないので、シートはブラウザで作って URL を貼ってください。鍵はリポジトリに入れないでください。
</details>

## 新しい版を出す

起動時に GitHub Releases の最新版を確かめ、今の版より新しければツールバーに版の名前のボタンが出ます。押すとダウンロードのページが開くので、新しい exe を落として置き換えます（自動の入れ替えはしません）。

- 確かめる先は、ビルドのときに環境変数 `RAID_ROOM_UPDATE_REPO`（`持ち主/リポジトリ名`）で入れます。入っていない版（開発中など）は確かめません。通信に失敗したときも何も出しません
- 版の名前は `crates/raid-room-app/Cargo.toml` の `version`。リリースのタグは `v0.2.0` の形にします（`v` はあってもなくてもよい。試験版・下書きは知らせません）
- 手順
  1. `crates/raid-room-app/Cargo.toml` の `version` と `CHANGELOG.md` を上げる PR を作り、マージする
  2. main で `cargo xtask check` が通ることと、[Windows で確認すること](windows-check.md)を確かめる
  3. `v<版>` のタグを push する。CI が exe をビルドして Releases に置く

