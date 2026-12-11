#!/usr/bin/env bash
# Download the pinned static LGPL FFmpeg for this machine's target and install
# it as src-tauri/binaries/ffmpeg-<target-triple>[.exe] (Tauri's externalBin
# sidecar naming). Verifies the pinned SHA-256; skips if already installed and
# matching. See src-tauri/binaries/FFMPEG-LICENSE.md for the licence notice.
#
# Usage: scripts/fetch-ffmpeg.sh [target-triple]   (default: this machine's)
set -euo pipefail

BASE="https://github.com/WhatMeansGithub/OpenCrate-releases/releases/download/ffmpeg-9.0.2-3"
cd "$(git rev-parse --show-toplevel)"

target="${1:-$(rustc -vV | sed -n 's/^host: //p')}"
case "$target" in
    aarch64-apple-darwin)
        asset="ffmpeg-darwin-arm64"; ext=""
        sha="51104cf67913e9fd125fbe78896c2dd0ba783a94d4ac1d82c1629d20fe612f60" ;;
    x86_64-apple-darwin)
        asset="ffmpeg-darwin-amd64"; ext=""
        sha="c52d9aa9b172d929e416f8c98d075435fab6b11e407625df7dc31abda10cf746" ;;
    x86_64-pc-windows-msvc)
        asset="ffmpeg-windows-amd64.exe"; ext=".exe"
        sha="796043682e256ca0eba14de46120483b5710e87346371a8ad20db37b4b4e0060" ;;
    x86_64-unknown-linux-gnu)
        # Not in our mirror yet: straight from the upstream build.
        BASE="https://github.com/gunnaringe/ffmpeg-lgpl/releases/download/9.0.2-3"
        asset="ffmpeg-linux-amd64"; ext=""
        sha="144d85a8b2a816419a4c679ad1d4d16d5e0878d4ee37545dd2fcc1991c3883d6" ;;
    *) echo "fetch-ffmpeg: no pinned FFmpeg for $target" >&2; exit 1 ;;
esac

dest="src-tauri/binaries/ffmpeg-$target$ext"
hash_of() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

if [ -f "$dest" ] && [ "$(hash_of "$dest")" = "$sha" ]; then
    echo "fetch-ffmpeg: $dest is up to date"
    exit 0
fi

mkdir -p src-tauri/binaries
tmp=$(mktemp "src-tauri/binaries/.ffmpeg-download.XXXXXX")
trap 'rm -f "$tmp"' EXIT
echo "fetch-ffmpeg: downloading $asset"
curl -fSL --retry 3 -o "$tmp" "$BASE/$asset"
[ "$(hash_of "$tmp")" = "$sha" ] || { echo "fetch-ffmpeg: SHA-256 mismatch for $asset" >&2; exit 1; }
chmod +x "$tmp"
mv "$tmp" "$dest"
trap - EXIT
echo "fetch-ffmpeg: installed $dest"
