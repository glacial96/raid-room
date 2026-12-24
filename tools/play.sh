#!/usr/bin/env bash
# アプリを、番号ごとに別々の画面と保存先で動かす（docs/runbooks/play-as-user.md）。何人かで同時に触れる。
#   tools/play.sh <番号> start [WxH]   起動（開き直しも同じ。保存した内容は残る）
#   tools/play.sh <番号> shot <名前>    いまの画面を撮り、画像のパスを出す
#   tools/play.sh <番号> do <xdotool の操作…>   例: do mousemove 300 200 click 1
#   tools/play.sh <番号> paste <文字>   文字をクリップボードに入れて貼り付ける（日本語はこちら）
#   tools/play.sh <番号> stop | reset   終わらせる | 終わらせて保存した内容も消す
# RAID_ROOM_BIN で、起動する実行ファイルを変えられる。
set -euo pipefail
n=${1:?番号}; cmd=${2:?操作}; shift 2
[[ $n =~ ^[1-9][0-9]?$ ]] || { echo "番号は 1〜99" >&2; exit 2; }
bin=${RAID_ROOM_BIN:-$(cd "$(dirname "$0")/.." && pwd)/target/debug/raid-room}
dir=/tmp/raid-room-play/$n
export DISPLAY=:$((100 + n)) XDG_CONFIG_HOME=$dir/config XDG_DATA_HOME=$dir/data XDG_CACHE_HOME=$dir/cache
mkdir -p "$dir/shots"
stop() { for f in app xvfb; do [ -f "$dir/$f.pid" ] && kill "$(cat "$dir/$f.pid")" 2>/dev/null || true; rm -f "$dir/$f.pid"; done; }
case $cmd in
  start)
    stop; sleep 1
    Xvfb "$DISPLAY" -screen 0 "${1:-1600x1000}x24" >/dev/null 2>&1 & echo $! >"$dir/xvfb.pid"
    sleep 1
    "$bin" >"$dir/app.log" 2>&1 & echo $! >"$dir/app.pid"
    sleep 6
    kill -0 "$(cat "$dir/app.pid")" || { cat "$dir/app.log"; exit 1; } ;;
  shot) import -window root "$dir/shots/${1:-shot}.png"; echo "$dir/shots/${1:-shot}.png" ;;
  do) xdotool "$@"; sleep 0.5 ;;
  paste) printf %s "$1" | xclip -selection clipboard >/dev/null 2>&1; xdotool key ctrl+v; sleep 0.5 ;;
  stop) stop ;;
  reset) stop; rm -rf "$dir" ;;
  *) sed -n '2,9p' "$0"; exit 2 ;;
esac
