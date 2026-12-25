#!/usr/bin/env bash
# リリースのページに載せる文を出す（CI の「リリース」が使う）。
#   tools/release-notes.sh [v0.1.0]   タグを省くと、今のアプリの版
# タグとアプリの版が違う、CHANGELOG.md にその版がないときは、何も出さずに失敗する（間違った版を配らないように）。
set -euo pipefail
cd "$(dirname "$0")/.."
app=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/raid-room-app/Cargo.toml | head -1)
tag=${1:-v$app}
version=${tag#v}
[ "$version" = "$app" ] || { echo "タグ $tag とアプリの版 $app が違います（crates/raid-room-app/Cargo.toml）" >&2; exit 1; }
notes=$(awk -v h="## $version" '/^## /{on = ($0 == h); next} on' CHANGELOG.md)
[ -n "${notes//[[:space:]]/}" ] || { echo "CHANGELOG.md に「## $version」がないか、中身が空です" >&2; exit 1; }
cat <<EOF
**使い始める:** 下の Assets から \`raid-room.exe\` を落として、ダブルクリックで開きます（Windows 用。インストールは要りません）。
青い画面「Windows によって PC が保護されました」が出たら、「詳細情報」→「実行」を押します（署名のないアプリに出るものです）。
前の版から替えるときは、exe を置き換えるだけです。プランと設定は残ります。

[使い方](https://github.com/glacial96/raid-room/blob/$tag/docs/guide/usage.md)

$notes
EOF
