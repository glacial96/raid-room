# レイドルーム（raid-room）

FF14 の高難度レイドの軽減表と日程を、固定パーティで共有する Rust ＋ GPUI のデスクトップアプリ（主な利用は Windows）。
使う人は技術者ではない。画面の文言・コメント・文書は日本語で書く。

- **読むものは、必要になった分だけ。** 長い文書は `grep -n '^#'` で見出しを見て、関係する節だけ読む
- 何かを調べる・決めるときは `docs/README.md`（目次。いつどれを読むか）から。コードの置き場所は `docs/architecture.md`
- 何を作るかに迷ったら `docs/product/vision.md`（目指すところと判断の基準）
- **自分で次の開発を選んで進めるとき（定期実行を含む）は `docs/process/cycle.md` の手順に従う。** 任されている範囲もここにある

## 確かめる

```bash
tools/setup.sh               # 環境の用意（Linux。コンパイルできない・道具がないとき）
cargo xtask check --fast     # 構成の決まり ＋ 画面以外のテスト。直しながら
cargo test -p raid-room-app  # 画面のテスト（最初の1回は GPUI のコンパイルに10分以上かかる。裏で始めておく）
cargo xtask check            # 書式・clippy・全テスト・Web 向け。PR の前に1回。CI と同じ
```

- `cargo xtask lint` の決まりに当たったら、メッセージの直し方に従う。例外の一覧（`xtask/src/lint.rs`）を広げるのは最後の手段で、理由を PR に書く
- 画面を変えたら、テストに加えて実際に動かして見る（`docs/runbooks/verify-ui.md`）
- Windows 向けの release ビルドは Linux では通らない。CI の「Windows の exe」で確かめる

## 守ること

- 新しい画面・入口・自動の動きは、作る前に絵で作者に見せる。似た画面があれば、作らずにそれを使う（`docs/process/cycle.md` の 1）
- 不具合は、見つかった場面だけでなく、同じ原因で起きるほかの場面を書き出してから直す。何度も出るなら設計を疑う
- 確かめる入力を1種類にしない（URL の言語、0件のとき、2人で使うとき）
- 変更は1つの目的に絞り、挙動を変えたら同じ PR で仕様（`docs/specs/`）・使い方（`docs/guide/usage.md`）・`CHANGELOG.md` も直す
- **公開リポジトリ。** 実在のキャラクター名（MT / ST / H1 / D1… を使う）、レポートやシートの URL、メールアドレス、鍵・トークンをコミットしない。ビルドに入れる鍵は `secrets/` に置く
- 保存形式（`Plan`・`Schedule` など）に項目を足すときは `#[serde(default)]`。名前・意味・形を変えるときは `FORMAT_VERSION` を上げ、`Plan::migrate` と古い版のテストを足す
- 計算にはユニットテスト、画面の操作には `view/tests.rs` のテストを書く
- コミットメッセージは英語で要点を1行、本文に理由。強制 push はしない。PR は、レビューの役がゴールの達成を認めたら Claude がマージしてよい（`docs/runbooks/review-pr.md`）。リリースは作者がする
