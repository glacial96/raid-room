# 画面を動かして確かめる（Linux）

画面（`crates/raid-room-app`）を変えたら、テストに加えて実際に動かし、画像で見る。

1. `cargo build -p raid-room-app`（`cargo test` は実行ファイルを作り直さない）
2. 普段の保存先を汚さないよう、一時フォルダを保存先にして起動する

   ```bash
   export DISPLAY=:99 XDG_CONFIG_HOME=/tmp/rr/config XDG_DATA_HOME=/tmp/rr/data
   pgrep Xvfb >/dev/null || (Xvfb :99 -screen 0 1600x1000x24 >/dev/null 2>&1 &)
   ./target/debug/raid-room >/tmp/rr.log 2>&1 &
   sleep 5; import -window root /tmp/rr.png
   ```

3. `/tmp/rr.png` を見る。操作は `xdotool mousemove X Y click 1`・`xdotool key ctrl+z`・`xdotool type …`。そのたびに撮り直す
4. 見るところ
   - 変えたところが、ライトとダークの両方で読めるか
   - スキル名が途中で切れていないか。アイコンが抜けていないか（`main.rs` の `icon_assets!` への足し忘れ）
   - 「全員を1画面に」でも崩れないか。何も選んでいないとき・0件のときに、余計なものが出ないか
5. 自分が起動した raid-room を終わらせる

道具がなければ `tools/setup.sh`。日本語入力（IME）・SmartScreen・本物のアカウントでのログインはここでは確かめられないので、[windows-check.md](windows-check.md) に項目を足す。
