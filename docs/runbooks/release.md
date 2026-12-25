# アプリを配る（ログインの設定とリリース）

配る人（作者）がやること。ログイン用のクライアントは、最初に1回だけ用意する。

置き場所はリポジトリの `secrets/`（中身はコミットされない）。リポジトリ直下に置いたものも読むが、新しく置くときは `secrets/` にする。

## FF Logs のクライアントは入れない

配る版には、FF Logs のクライアント ID を入れません（作者の決定、2026-12-25）。使う人がそれぞれ自分の API クライアントを作り、アプリの案内に沿って貼ります。
FF Logs の1時間の上限は、クライアントの持ち主の全クライアントの合計で数えられ、入れて配ると全員の分が作者の枠から引かれるためです（作者も使えなくなります）。

ビルドする場所に `secrets/fflogs_client_id.txt` や、環境変数 `RAID_ROOM_FFLOGS_CLIENT_ID` がないことを確かめます。あると「FF Logs でログイン」の版になります（仕組みは残してあります。下の「開発者向け」）。

## Google のログインを入れる

アプリに「Google でログイン」の設定（OAuth クライアント）を入れてビルドします。

1. [Google Cloud コンソール](https://console.cloud.google.com/)でプロジェクトを作り、「Google Sheets API」と「Google Drive API」を有効にする
2. 「Google Auth Platform」（OAuth 同意画面）を設定する
   - データアクセス（スコープ）に `https://www.googleapis.com/auth/spreadsheets` と `https://www.googleapis.com/auth/drive.file` を追加する
   - 対象を「外部」にし、公開ステータスを「**本番環境**」にする。Google の確認（審査）は出さない（作者の決定、2026-12-25）。使う人をテストユーザーに登録する必要はなく、7日でログインが切れることもない
   - `spreadsheets` は Google の「センシティブな権限」なので、審査なしだと、ログインのときに「Google はこのアプリを確認していません」の画面が出ます（「詳細」から進めます）。許可できる人は、プロジェクトを通して**累計100人まで**です（人を減らしても戻りません）。達すると、新しい人がログインできなくなります
   - 100人に近づいたら、審査（プライバシーポリシーのページなどの提出）を考えます
3. 「クライアント」で、種類「デスクトップ アプリ」のクライアントを作る（既にデスクトップ型のものがあれば、それを使い回してかまいません）
4. クライアントの画面で「JSON をダウンロード」し、そのファイル（`client_secret_….json`）を**名前を変えずに `secrets/` に置く**。
   あとはふつうに `cargo build --release -p raid-room-app` するだけで、ビルドのたびに読み込まれます（一度置けば、もう何もしなくてよい）。
   このファイルは `.gitignore` に入っているのでコミットされません。
   （CI などでファイルを置けないときは、環境変数 `RAID_ROOM_GOOGLE_CLIENT_ID` / `RAID_ROOM_GOOGLE_CLIENT_SECRET` でも渡せます。こちらが優先です）

デスクトップアプリのクライアントシークレットは、Google の仕様でも「秘密にできないもの」として扱われます。exe に入っていても、それだけで誰かのデータが読めるわけではありません（ログインした本人が許可した、そのアプリで作ったファイルだけ）。

<details>
<summary>開発者向け: 「FF Logs でログイン」の版をビルドする</summary>

1. FF Logs の [クライアントのページ](https://www.fflogs.com/api/clients/) で「Create Client」。Redirect URLs は `http://127.0.0.1:53135/`（アプリはこのポートで受け取る）、**Public Client にチェックを入れる**（シークレットを持たないクライアント。PKCE でログインする）
2. できた ID を `secrets/fflogs_client_id.txt` に書く（ID だけ）。環境変数 `RAID_ROOM_FFLOGS_CLIENT_ID` でも可
</details>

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

