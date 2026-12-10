#!/usr/bin/env bash
# Package the rclone module (cloud sync, krate_core::cloud::rclone): the
# official, hash-checked rclone program and its licence, in a signed .tar.gz.
# This script uploads and publishes NOTHING.
#
# How to publish (by hand, only when the developer says so):
#   1. scripts/rclone-module.sh                      (once per platform)
#   2. Create the release and upload that platform's archive first, so the
#      catalogue never points at a missing download:
#        gh release create module-rclone-<version> --prerelease \
#          --repo WhatMeansGithub/OpenCrate-releases \
#          --title "rclone module <version>" --notes "Installed from Settings → Modules." \
#          target/module-rclone/rclone-<version>-<platform>.tar.gz
#   3. In a clone of OpenCrate-releases, add the printed entry to the
#      "modules" list of modules.json (create {"modules":[]} if there is no
#      file). If an rclone entry exists, update its version and add to its
#      "platforms" instead.
#   4. Sign the catalogue with the same key:
#        TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/krate-updater.key)" \
#          TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
#          <krate>/node_modules/.bin/tauri signer sign modules.json
#   5. Commit and push modules.json and modules.json.sig together.
#
# Usage: scripts/rclone-module.sh [--unsigned] [platform]
#   platform    darwin-aarch64 (default), darwin-x86_64 or windows-x86_64
#   --unsigned  don't touch the signing key (to check the packaging); the
#               entry's signature is left empty, so OpenCrate refuses it
#
# The app finds the program at <data folder>/modules/rclone/rclone[.exe].

set -euo pipefail

ID="rclone"
VERSION="1.76.1"
MIN_APP="0.1.31"
REPO="WhatMeansGithub/OpenCrate-releases"
KEY="$HOME/.tauri/krate-updater.key"
# From https://downloads.rclone.org/v1.76.1/SHA256SUMS
SHA_DARWIN_ARM64="f8a11796fca19cf93e8f2ea9975c63ce976b48975af3f3ccf734441479eac292"
SHA_DARWIN_AMD64="e87e6578a46f1f4fc6c47f06cc998b738c6ef4499ead8409f1a85fef63386213"
SHA_WINDOWS_AMD64="dd427474e0cdb8bf1461c742340c893f153ec7bede92e5c1c80659248ec1dfa8"
SHA_LICENCE="8cd2e9e750b90a04b7d82dbbca3930c696ae0309d7c10464f90a44f45754cd04"

die() { printf 'error: %s\n' "$*" >&2; exit 1; }
say() { printf '\n==> %s\n' "$*" >&2; }

SIGN=1
PLATFORM="darwin-aarch64"
for arg in "$@"; do
    case "$arg" in
        --unsigned) SIGN=0 ;;
        darwin-aarch64|darwin-x86_64|windows-x86_64) PLATFORM="$arg" ;;
        *) die "unknown argument: $arg" ;;
    esac
done
case "$PLATFORM" in
    darwin-aarch64) build="osx-arm64"; sha="$SHA_DARWIN_ARM64"; program="rclone" ;;
    darwin-x86_64) build="osx-amd64"; sha="$SHA_DARWIN_AMD64"; program="rclone" ;;
    windows-x86_64) build="windows-amd64"; sha="$SHA_WINDOWS_AMD64"; program="rclone.exe" ;;
esac

cd "$(git rev-parse --show-toplevel)"
command -v jq >/dev/null || die "jq isn't installed"
if [ "$SIGN" = 1 ]; then
    [ -f "$KEY" ] || die "the updater key isn't at $KEY"
    [ -x node_modules/.bin/tauri ] || die "run npm ci first (for the Tauri signer)"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/download" "$work/pack"

# Download into $1, and stop unless its SHA-256 is $2.
fetch() {
    curl -fSL --retry 3 -o "$1" "$3"
    [ "$(shasum -a 256 "$1" | cut -d' ' -f1)" = "$2" ] || die "SHA-256 mismatch for $3"
}

say "Downloading rclone $VERSION ($build)"
zip="rclone-v$VERSION-$build.zip"
fetch "$work/download/$zip" "$sha" "https://downloads.rclone.org/v$VERSION/$zip"
fetch "$work/pack/COPYING" "$SHA_LICENCE" \
    "https://raw.githubusercontent.com/rclone/rclone/v$VERSION/COPYING"
unzip -q -j "$work/download/$zip" "rclone-v$VERSION-$build/$program" -d "$work/pack"
chmod 755 "$work/pack/$program"

out="target/module-rclone"
mkdir -p "$out"
archive="$ID-$VERSION-$PLATFORM.tar.gz"
rm -f "$out/$archive" "$out/$archive.sig"
# COPYFILE_DISABLE: no macOS `._` files in the archive.
COPYFILE_DISABLE=1 tar -czf "$out/$archive" -C "$work/pack" "$program" COPYING
size=$(wc -c < "$out/$archive" | tr -d ' ')
checksum=$(shasum -a 256 "$out/$archive" | cut -d' ' -f1)
say "$out/$archive: $((size / 1024)) KB"

signature=""
if [ "$SIGN" = 1 ]; then
    say "Signing"
    # The key goes in through the environment, never onto the command line.
    TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY")" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
        node_modules/.bin/tauri signer sign "$out/$archive" >/dev/null
    [ -f "$out/$archive.sig" ] || die "no signature was written"
    signature=$(cat "$out/$archive.sig")
fi

say "Catalogue entry (nothing was uploaded)"
jq -n --arg id "$ID" --arg v "$VERSION" --arg min "$MIN_APP" --arg p "$PLATFORM" \
    --arg u "https://github.com/$REPO/releases/download/module-$ID-$VERSION/$archive" \
    --argjson size "$size" --arg sha "$checksum" --arg sig "$signature" \
    '{
        id: $id, name: "Cloud storage (rclone)",
        description: "Lets OpenCrate keep backups in cloud services and on servers without their apps (uses the rclone program).",
        version: $v, min_app_version: $min,
        platforms: {($p): {url: $u, size: $size, sha256: $sha, signature: $sig}}
    }'
