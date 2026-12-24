#!/usr/bin/env bash
# Linux の開発環境を用意する（rust-toolchain.toml の版の Rust と、画面のコンパイルに要るライブラリ）。何度実行してもよい。
set -euo pipefail

# 版・部品（clippy など）・Web 向けの対象は、どれも rust-toolchain.toml に書いてある
cd "$(dirname "$0")/.."
rustup toolchain install --no-self-update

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
