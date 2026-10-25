#!/usr/bin/env bash
# Package and publish the beat analysis module (Apple Silicon Mac only for
# now) as a downloadable OpenCrate module:
#
#   1. builds krate-beats and tars it with the model into
#      beat-analysis-<version>-<platform>.tar.gz
#   2. signs the archive with the updater key (~/.tauri/krate-updater.key)
#   3. uploads it to a release `module-beat-analysis-<version>` in
#      WhatMeansGithub/OpenCrate-releases
#   4. adds / updates the module's entry in modules.json (other platforms'
#      entries are kept), signs modules.json and pushes both files
#
# Usage: scripts/publish-module.sh [--dry-run]
#   --dry-run  build, package, sign and write the catalogue; upload nothing
#
# The app finds the module at <data folder>/modules/beat-analysis/
# (krate-beats + beat_this.onnx), installed by Settings → Modules.

set -euo pipefail

REPO="WhatMeansGithub/OpenCrate-releases"
TARGET="aarch64-apple-darwin"
PLATFORM="darwin-aarch64"
ID="beat-analysis"
MIN_APP="0.1.16"
KEY="$HOME/.tauri/krate-updater.key"
MODEL="test-libraries/bench/beat_this_small0.onnx"
DRY=0
[ "${1:-}" = "--dry-run" ] && DRY=1

cd "$(git rev-parse --show-toplevel)"
say() { printf '\n==> %s\n' "$*"; }
die() { printf '\nerror: %s\n' "$*" >&2; exit 1; }

[ "$(uname -m)" = "arm64" ] || die "this script runs on an Apple Silicon Mac"
[ -f "$KEY" ] || die "the updater key isn't at $KEY"
[ -f "$MODEL" ] || die "the beat model isn't at $MODEL"
command -v jq >/dev/null || die "jq isn't installed"
command -v gh >/dev/null || die "the GitHub CLI (gh) isn't installed"
gh auth status >/dev/null 2>&1 || die "gh isn't logged in (gh auth login)"

# The module's own version (krate-beats), not the app's.
version=$(cargo metadata --no-deps --format-version 1 \
    | jq -r '.packages[] | select(.name == "krate-beats") | .version')
tag="module-$ID-$version"
archive_name="$ID-$version-$PLATFORM.tar.gz"
say "Beat analysis module $version ($PLATFORM)"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

say "Building"
cargo build --release --locked -p krate-beats --target "$TARGET"
mkdir "$work/pack"
cp "target/$TARGET/release/krate-beats" "$work/pack/krate-beats"
cp "$MODEL" "$work/pack/beat_this.onnx"
tar -czf "$work/$archive_name" -C "$work/pack" krate-beats beat_this.onnx
size=$(wc -c < "$work/$archive_name" | tr -d ' ')
sha=$(shasum -a 256 "$work/$archive_name" | cut -d' ' -f1)
say "$archive_name: $((size / 1024)) KB"

say "Signing"
export TAURI_SIGNING_PRIVATE_KEY
TAURI_SIGNING_PRIVATE_KEY=$(cat "$KEY")
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
node_modules/.bin/tauri signer sign "$work/$archive_name" >/dev/null
[ -f "$work/$archive_name.sig" ] || die "no signature was written"
sig=$(cat "$work/$archive_name.sig")
url="https://github.com/$REPO/releases/download/$tag/$archive_name"

say "Catalogue"
gh repo clone "$REPO" "$work/repo" -- --quiet --depth 1
cat_file="$work/repo/modules.json"
[ -f "$cat_file" ] || echo '{"modules":[]}' > "$cat_file"
jq --arg id "$ID" --arg v "$version" --arg min "$MIN_APP" --arg p "$PLATFORM" \
    --arg u "$url" --argjson size "$size" --arg sha "$sha" --arg sig "$sig" '
    {
        id: $id, name: "Analysis",
        description: "Finds the tempo and beatgrid of tracks you add to OpenCrate (Beat This! model).",
        version: $v, min_app_version: $min, platforms: {}
    } as $fresh
    | .modules |= (
        ((map(select(.id == $id)) | first) // $fresh) as $old
        | ($old + {version: $v, min_app_version: $min}
           | .platforms[$p] = {url: $u, size: $size, sha256: $sha, signature: $sig}) as $new
        | map(select(.id != $id)) + [$new])
    ' "$cat_file" > "$cat_file.new"
mv "$cat_file.new" "$cat_file"
rm -f "$cat_file.sig"
node_modules/.bin/tauri signer sign "$cat_file" >/dev/null
[ -f "$cat_file.sig" ] || die "modules.json wasn't signed"
unset TAURI_SIGNING_PRIVATE_KEY
jq . "$cat_file"

if [ "$DRY" = 1 ]; then
    keep="$(pwd)/target/module-dry-run"
    rm -rf "$keep"; mkdir -p "$keep"
    cp "$work/$archive_name" "$work/$archive_name.sig" "$cat_file" "$cat_file.sig" "$keep/"
    say "Dry run: nothing uploaded. Prepared in $keep"
    exit 0
fi

# The archive first, so the catalogue never points at a missing download.
say "Uploading the archive"
if gh release view "$tag" --repo "$REPO" >/dev/null 2>&1; then
    die "$REPO already has a release $tag (bump krate-beats' version)"
fi
gh release create "$tag" --repo "$REPO" --title "Analysis module $version" \
    --notes "Downloadable module for OpenCrate (installed from Settings → Modules)." \
    --prerelease "$work/$archive_name" "$work/$archive_name.sig"

say "Publishing the catalogue"
git -C "$work/repo" add modules.json modules.json.sig
git -C "$work/repo" commit --quiet -m "Analysis module $version ($PLATFORM)"
git -C "$work/repo" push --quiet
say "Published: https://github.com/$REPO/releases/tag/$tag"
