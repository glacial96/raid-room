# スプレッドシートの同期（raid-room-sheets）

仕様は `docs/specs/sheet-sync.md`（正本と同期）と `docs/specs/sheet-layout.md`（表の形）。動きを変える前に読む。

- 正本は `_` で始まるタブ。知らない列・知らないタブは残す（新しい版のアプリが書いたものを消さない）
- 人の編集は「書き出したときの値」と比べて見つける。同じ編集を2回当てても結果が同じになるようにする
- 読み取れない編集は消さない。`Kept` で書き戻し、理由をセルのメモに残す
- 表示の形を変えたら `VIEW_VERSION` を上げ、1つ前の版の表からも人の編集を読めるようにする
- 書くものを決める `plan_sync` は通信しない。テストはここに書く
- 本物のシートで確かめる CLI（環境変数 `GOOGLE_SA_KEY_B64` か `GOOGLE_ACCESS_TOKEN` が要る）:
  `cargo run -p raid-room-sheets --features desktop --bin sheets-sync -- plans <URL>`（`check` / `sync` / `type` / `dump` も）
