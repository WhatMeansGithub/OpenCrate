#!/usr/bin/env bash
# Download the pinned beat model (Beat This! small0 as ONNX, MIT) to
# test-libraries/bench/, where release.sh and development builds look for it.
# Verifies the SHA-256; skips if already there and matching. The download
# fails until the model is added to the releases repo; export it yourself
# with scripts/analysis/export_beat_this_onnx.py instead.
#
# Usage: scripts/fetch-beat-model.sh
set -euo pipefail

URL="https://github.com/WhatMeansGithub/OpenCrate-releases/releases/download/beat-model-small0/beat_this_small0.onnx"
SHA="d63111ed809a191e869079a7c1e7576040a3f3906730b8befcbc13009fda9b9d"
cd "$(git rev-parse --show-toplevel)"

dest="test-libraries/bench/beat_this_small0.onnx"
hash_of() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

if [ -f "$dest" ] && [ "$(hash_of "$dest")" = "$SHA" ]; then
    echo "fetch-beat-model: $dest is up to date"
    exit 0
fi

mkdir -p test-libraries/bench
tmp=$(mktemp "test-libraries/bench/.model-download.XXXXXX")
trap 'rm -f "$tmp"' EXIT
curl -fSL --retry 3 -o "$tmp" "$URL"
[ "$(hash_of "$tmp")" = "$SHA" ] || { echo "fetch-beat-model: SHA-256 mismatch" >&2; exit 1; }
mv "$tmp" "$dest"
trap - EXIT
echo "fetch-beat-model: installed $dest"
