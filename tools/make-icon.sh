#!/usr/bin/env bash
# アプリのアイコンの絵（icon.svg）から、exe に入れる icon.ico を作り直す。
# 要るもの: rsvg-convert と convert（apt install librsvg2-bin imagemagick）
set -euo pipefail
cd "$(dirname "$0")/../crates/raid-room-app/assets"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Windows が使う大きさ（表示スケール 100〜200% のタイトルバーとタスクバー、エクスプローラー）
files=()
for s in 16 20 24 32 40 48 64 128 256; do
  rsvg-convert -w "$s" -h "$s" icon.svg -o "$work/$s.png"
  files+=("$work/$s.png")
done
convert "${files[@]}" icon.ico
