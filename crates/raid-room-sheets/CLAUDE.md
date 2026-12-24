# スプレッドシートの同期（raid-room-sheets）

仕様は `docs/specs/sheet-sync.md`（正本と同期）と `docs/specs/sheet-layout.md`（表の形）。動きを変える前に読む。

- 正本は `_` で始まるタブ。知らない列・知らないタブは残す（新しい版のアプリが書いたものを消さない）
- 人の編集は「書き出したときの値」と比べて見つける。同じ編集を2回当てても結果が同じになるようにする
- 読み取れない編集は消さない。`Kept` で、書かれた場所に残し、理由をセルのメモに書く
- **人が直すタブを消して作り直さない。** 書いている約1秒のあいだに人が書いたものが、エラーなしに消える（`sheet-sync.md` の 5.4）。
  `sync/align.rs` を通して、変わったセルだけを書く。`moveDimension`・値の消去は使わない。同期を変えたら `sync/race_tests.rs` に割り込みのテストを足す
- 人が付けた色とメモは残す（`sync/paint.rs`）。アプリの塗る色を足したら `request.rs` の `is_app_color` にも足す（前の色も残す）
- 表示の形を変えたら `VIEW_VERSION` を上げ、1つ前の版の表からも人の編集を読めるようにする
- 書くものを決める `plan_sync` は通信しない。テストはここに書く
- 本物のシートで確かめる CLI（環境変数 `GOOGLE_SA_KEY_B64` か `GOOGLE_ACCESS_TOKEN` が要る）:
  `cargo run -p raid-room-sheets --features desktop --bin sheets-sync -- plans <URL>`（`check` / `sync` / `type` / `dump` も）
