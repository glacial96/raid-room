# レイドルーム（raid-room）

FINAL FANTASY XIV の高難度レイドを、固定パーティ・野良のメンバーと相談する「部屋」のデスクトップアプリです（Rust ＋ GPUI。主な利用は Windows）。
今できるのは、**軽減表**（FF Logs のログから作る）と、**日程・出欠**です。
部屋は Google スプレッドシート1つで、アプリを入れていない人もブラウザで見て書き込めます（出欠を答える、軽減のチェックを付けるなど）。

- **使う:** [ダウンロード](https://github.com/glacial96/raid-room/releases/latest)（Windows）と[使い方](docs/guide/usage.md)、[データの扱い](docs/guide/privacy.md)
- **配る:** [ログインの設定とリリース](docs/runbooks/release.md)
- **開発する:** [文書の目次](docs/README.md)（目指すところ、アーキテクチャ、仕様、課題）

## 開発の始め方

```bash
tools/setup.sh                 # Linux: Rust の最新の stable と、画面に要るライブラリを入れる
cargo run -p raid-room-app     # 起動
cargo xtask check --fast       # 構成の決まりと、画面以外のテスト（直しながら）
cargo xtask check              # すべての確認（PR の前。CI と同じ）
```

Windows では、Rust（stable の最新）と Visual Studio Build Tools の「C++ によるデスクトップ開発」があれば `cargo run` で動きます。

## 著作権・ライセンス

- FINAL FANTASY XIV の**非公式のファンツール**です。株式会社スクウェア・エニックスとは関係がなく、商用ではありません。
- ゲームの名前・スキルの名前や数値・アイコンなど、ゲームの素材の著作権は株式会社スクウェア・エニックスにあります。
  FINAL FANTASY は株式会社スクウェア・エニックス・ホールディングスの登録商標です。© SQUARE ENIX
- スキルのアイコンはリポジトリに入れず、アプリが起動時に FF Logs の画像配信から取ってきます。
- このアプリのプログラムは [MIT ライセンス](LICENSE) です（ゲームの素材は含みません）。
  使っている部品のライセンスは[一覧](crates/raid-room-app/assets/third-party-licenses.txt)にあり、アプリの「?」からも開けます。
