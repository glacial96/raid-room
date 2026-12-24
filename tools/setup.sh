#!/usr/bin/env bash
# Linux の開発環境を用意する（Rust の最新の stable と、画面のコンパイルに要るライブラリ）。何度実行してもよい。
set -euo pipefail

rustup update stable --no-self-update
rustup component add clippy rustfmt
rustup target add wasm32-unknown-unknown

packages=(libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libx11-dev libxcb1-dev libxcb-xkb-dev
  libfontconfig-dev libfreetype-dev libssl-dev)
# 画面を確かめる道具（CI では入れない）
[ -n "${CI:-}" ] || packages+=(xvfb xdotool xclip imagemagick mesa-vulkan-drivers fonts-noto-cjk)

missing=()
for p in "${packages[@]}"; do
  dpkg -s "$p" >/dev/null 2>&1 || missing+=("$p")
done
if [ ${#missing[@]} -gt 0 ]; then
  sudo=$([ "$(id -u)" = 0 ] || echo sudo)
  $sudo apt-get update -qq
  DEBIAN_FRONTEND=noninteractive $sudo apt-get install -y -qq "${missing[@]}"
fi
