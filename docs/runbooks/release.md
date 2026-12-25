# アプリを配る（ログインの設定とリリース）

配る人（作者）がやること。順番は次のとおり。1 と 2 は最初の1回だけ。

1. [Google のクライアントを作る](#google-のクライアントを作る)
2. [GitHub に登録する](#github-に登録する)（Secrets は Google の2つだけ）
3. [新しい版を出す](#新しい版を出す)（CI が作った exe を [Windows で確かめて](windows-check.md)から、タグを push する）

FF Logs のクライアントは入れません（作者の決定、2026-12-25。[理由](../decisions.md)）。使う人がそれぞれ作り、アプリの案内に沿って ID を貼ってログインします。用意するものはなく、`RAID_ROOM_FFLOGS_CLIENT_ID` を登録しても読みません。

## Google のクライアントを作る

[Google Cloud コンソール](https://console.cloud.google.com/)で行います。確かめに使ったプロジェクトがあっても、配る版には新しいプロジェクトを作ります（許可した人の数は、プロジェクトごとに数えて戻せないため）。

1. プロジェクトを作り、「API とサービス」で「Google Sheets API」と「Google Drive API」を有効にする
2. 「Google Auth Platform」（OAuth 同意画面）を始める
   - アプリ名は、ログインする人に見える（例: レイドルーム）
   - ロゴは入れない。公開したアプリでロゴを入れると審査が要り、通るまで表示されない（[Google の説明](https://support.google.com/cloud/answer/15549049)）。審査を出すときは `crates/raid-room-app/assets/icon.svg` から作る
   - 対象（Audience）は「**外部**（External）」。「個人」（Personal）は選ばない。作った本人しかログインできず、**あとから外部に変えられない**
3. 「データアクセス」で、スコープに `https://www.googleapis.com/auth/spreadsheets` と `https://www.googleapis.com/auth/drive.file` を足して保存する
4. 「対象」で「**アプリを公開**」を押し、公開ステータスを「**本番環境**」にする。審査は出さない（作者の決定、2026-12-25）。テストユーザーの登録は要らず、7日でログインが切れることもない
5. 「クライアント」で、種類「**デスクトップ アプリ**」のクライアントを作り、「JSON をダウンロード」する

審査を出さないので、次の2つがあります（[Google の説明](https://support.google.com/cloud/answer/15549945)）。

- ログインのとき「このアプリは Google で確認されていません」の画面が出ます。「詳細」→「（アプリ名）に移動」で進めます
- 許可できる人は、プロジェクトを通して**累計100人まで**です（人を減らしても、作り直さないかぎり戻りません）。達すると、新しい人がログインできなくなります。70〜80人になったら、審査（プライバシーポリシーのページなど）の準備を始めます

デスクトップアプリのクライアントシークレットは、Google の仕様でも「秘密にできないもの」として扱われます。exe に入っていても、それだけで誰かのデータが読めるわけではありません（読み書きできるのは、ログインした本人が許可したときの、本人が開けるスプレッドシートだけで、結果は本人の PC にしか返りません）。

## GitHub に登録する

[Settings → Secrets and variables → Actions](https://github.com/glacial96/raid-room/settings/secrets/actions) の **Repository secrets** に、ダウンロードした JSON の中の値を2つ入れます（`"` は含めない）。

| Name | Secret |
|---|---|
| `RAID_ROOM_GOOGLE_CLIENT_ID` | `client_id` の値（`….apps.googleusercontent.com`） |
| `RAID_ROOM_GOOGLE_CLIENT_SECRET` | `client_secret` の値 |

登録する前に作られた exe では、Google のログインが使えません。登録したら、CI で作り直します（次の「新しい版を出す」の 2）。

<details>
<summary>開発者向け: 手元でビルドする・サービスアカウントで使う</summary>

手元のビルドに Google のログインを入れるときは、ダウンロードした JSON（`client_secret_….json`）を名前を変えずに `secrets/` に置き、`cargo build --release -p raid-room-app` します。コミットはされません。環境変数 `RAID_ROOM_GOOGLE_CLIENT_ID` / `RAID_ROOM_GOOGLE_CLIENT_SECRET` でも渡せます（こちらが優先）。

サービスアカウントの鍵の JSON を `service_account.json` という名前で設定フォルダ（Windows: `%APPDATA%\RaidRoom\`、Linux: `~/.config/raid-room/`）に置くと、ログインなしで、「リンクを知っている全員が編集できる」シートか、そのアカウントに共有したシートを読み書きします。サービスアカウントは新しいシートを作れないので、シートはブラウザで作って URL を貼ってください。鍵はリポジトリに入れないでください。
</details>

## 使っている部品のライセンス

MIT や Apache-2.0 の部品は、配るときに著作権表示とライセンスの文を添える決まりなので、一覧（`crates/raid-room-app/assets/third-party-licenses.txt`）を exe に入れ、「?」から開けるようにしています。
部品を足した・版を上げたら `cargo xtask licenses` で作り直します（忘れると `cargo xtask lint` が止めます）。使ってよいライセンスは `about.toml` に書いてあり、GPL などが混ざると作り直しが失敗します。

FF14 の素材は、寄付や投げ銭も含めて対価を受け取ると使えません（[著作物利用条件](https://support.jp.square-enix.com/rule.php?id=5381&la=0&tag=authc)）。

## 新しい版を出す

1. 版を上げる PR をマージする: `crates/raid-room-app/Cargo.toml` の `version` と、`CHANGELOG.md` の `## <版>`（この見出しの下が、リリースのページに載る）
2. CI が作った exe を落とす: [main の CI](https://github.com/glacial96/raid-room/actions/workflows/ci.yml?query=branch%3Amain) のいちばん上を開き、緑になっていたら、下の Artifacts の `raid-room-windows` を落として展開する。
   画面に出ている**コミットの番号**（`8dc060e` のような英数字）を控える（4 で使う）。
   Secrets を登録・変更したあとなら、先に右上の「Re-run jobs」→「Re-run all jobs」で作り直す
3. その exe で [Windows で確認すること](windows-check.md)を確かめる
4. 確かめた exe と同じコミットに、タグを付けて push する（版が 0.1.0 のとき。`<コミットの番号>` は 2 で控えたもの。そのあとに main に入った、確かめていない変更を混ぜないため）。GitHub の「Draft a new release」からは作らない（CI がリリースを作るので、ぶつかって失敗する）

   ```bash
   git fetch origin
   git tag v0.1.0 <コミットの番号>
   git push origin v0.1.0
   ```

5. 10〜20分ほどで [Releases](https://github.com/glacial96/raid-room/releases) に出る。`raid-room.exe` を落として起動し、右上の「?」の下の版が合っていれば、[最新版のページ](https://github.com/glacial96/raid-room/releases/latest)のリンクをメンバーに送る

「Secrets に…がありません」で止まったら、登録してから、その画面の「Re-run failed jobs」を押します。ほかの理由で CI が途中で失敗したときも、その画面の「Re-run failed jobs」でやり直せます。「タグとアプリの版が違います」で止まったら、リリースは作られていないので、`git push --delete origin v0.1.0` と `git tag -d v0.1.0` でタグを消し、版を直してからやり直します。

### 新しい版の知らせ

起動時に GitHub Releases の最新版を確かめ、今の版より新しければツールバーに版の名前のボタンが出ます。押すとダウンロードのページが開くので、新しい exe を落として置き換えます（自動の入れ替えはしません）。

- 確かめる先は、ビルドのときに環境変数 `RAID_ROOM_UPDATE_REPO`（`持ち主/リポジトリ名`）で入れます。CI の exe には入っています。入っていない版（開発中など）は確かめません。通信に失敗したときも何も出しません
- タグは `v0.2.0` の形にします。試験版・下書きは知らせません
