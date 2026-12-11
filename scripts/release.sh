#!/usr/bin/env bash
# Build and publish a OpenCrate release from this Mac (Apple Silicon only),
# instead of GitHub Actions. Does what .github/workflows/release.yml did:
#
#   1. checks: on main, clean, pushed; the tag matches the app version;
#      CHANGELOG.md has a section for it; gh is logged in
#   2. builds the app and installer, signed for the updater with the key
#      in ~/.tauri/krate-updater.key (never printed)
#   3. checks the 50 MB installer budget
#   4. creates a draft release in WhatMeansGithub/OpenCrate-releases, uploads
#      the .dmg and the signed update, then publishes it
#   5. writes latest.json (Apple Silicon only, so other platforms see no
#      update) and copies docs/MANUAL.md to that repo's README
#   6. updates the website (scripts/publish-site.sh)
#
# Usage: scripts/release.sh [--dry-run]
#   --dry-run  build, check and prepare everything, upload nothing
#
# The tag (vX.Y.Z-alpha during alpha) must exist and be pushed first.

set -euo pipefail

REPO="WhatMeansGithub/OpenCrate-releases"
TARGET="aarch64-apple-darwin"
PLATFORM="darwin-aarch64"
KEY="$HOME/.tauri/krate-updater.key"
LIMIT=$((120 * 1024 * 1024))
DRY=0
[ "${1:-}" = "--dry-run" ] && DRY=1

cd "$(git rev-parse --show-toplevel)"
say() { printf '\n==> %s\n' "$*"; }
die() { printf '\nerror: %s\n' "$*" >&2; exit 1; }

# 1. Checks.
version=$(jq -r .version src-tauri/tauri.conf.json)
tag="v$version-alpha"
say "OpenCrate $version ($tag)"
[ "$(uname -m)" = "arm64" ] || die "this script builds Apple Silicon releases on an Apple Silicon Mac"
[ -f "$KEY" ] || die "the updater key isn't at $KEY"
command -v gh >/dev/null || die "the GitHub CLI (gh) isn't installed"
gh auth status >/dev/null 2>&1 || die "gh isn't logged in (gh auth login)"
if [ "$DRY" = 0 ]; then
    [ "$(git branch --show-current)" = "main" ] || die "releases are built from main"
    [ -z "$(git status --porcelain)" ] || die "main has uncommitted changes"
    git fetch -q origin main --tags
    [ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || die "main isn't pushed (or is behind origin)"
    [ "$(git rev-parse "$tag^{commit}" 2>/dev/null)" = "$(git rev-parse HEAD)" ] \
        || die "tag $tag doesn't exist or isn't on this commit (git tag $tag && git push origin $tag)"
    git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null || die "tag $tag isn't pushed"
    if gh release view "$tag" --repo "$REPO" >/dev/null 2>&1; then
        die "$REPO already has a release $tag"
    fi
fi
# Links into the app (`app:…`) only work in the app's own notes.
changes=$(awk -v v="## $version" '$0 == v {on=1; next} on && /^## / {exit} on' CHANGELOG.md \
    | sed -E 's/ *\[[^]]*\]\(app:[^)]*\)//g')
[ -n "$changes" ] || die "CHANGELOG.md has no section for $version"

# 2. Build, signed for the updater (the key goes in through the
# environment, never onto the command line or into the log).
say "Building"
npm ci --silent
# The beat analysis module goes inside the app for now (tauri.bundle.conf.json
# lists it; src-tauri/resources/ is git-ignored): the program built here and
# the model kept in test-libraries/.
say "Beat analysis module"
model="test-libraries/bench/beat_this_small0.onnx"
[ -f "$model" ] || die "the beat model isn't at $model"
cargo build --release --locked -p krate-beats --target "$TARGET"
mkdir -p src-tauri/resources/beat-analysis
cp "target/$TARGET/release/krate-beats" src-tauri/resources/beat-analysis/krate-beats
cp "$model" src-tauri/resources/beat-analysis/beat_this.onnx
# FFmpeg sidecar (pinned, hash-checked; src-tauri/binaries/ is git-ignored).
scripts/fetch-ffmpeg.sh "$TARGET"
# Google Drive sign-in: the client file Google Console downloads, kept on this
# Mac and never in the repo. Without it the build says Drive isn't set up.
GOOGLE="$HOME/.tauri/google-client.json"
if [ -f "$GOOGLE" ]; then
    OPENCRATE_GOOGLE_CLIENT_ID=$(jq -r '.installed.client_id // empty' "$GOOGLE")
    OPENCRATE_GOOGLE_CLIENT_SECRET=$(jq -r '.installed.client_secret // empty' "$GOOGLE")
    export OPENCRATE_GOOGLE_CLIENT_ID OPENCRATE_GOOGLE_CLIENT_SECRET
else
    say "No $GOOGLE: this build can't sign in to Google Drive"
fi
export TAURI_SIGNING_PRIVATE_KEY
TAURI_SIGNING_PRIVATE_KEY=$(cat "$KEY")
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
npm run tauri build -- --target "$TARGET" --bundles app,dmg --config src-tauri/tauri.bundle.conf.json
unset TAURI_SIGNING_PRIVATE_KEY

bundle="target/$TARGET/release/bundle"
dmg="$bundle/dmg/OpenCrate_${version}_aarch64.dmg"
update="$bundle/macos/OpenCrate.app.tar.gz"
[ -f "$dmg" ] || die "no installer at $dmg"
[ -f "$update" ] && [ -f "$update.sig" ] || die "no signed update at $update(.sig)"

# 3. Size budget.
size=$(wc -c < "$dmg" | tr -d ' ')
say "$(basename "$dmg"): $((size / 1024)) KB (limit $((LIMIT / 1024)) KB)"
[ "$size" -le "$LIMIT" ] || die "the installer is over the 120 MB budget"

# Files under the names earlier releases used.
out=$(mktemp -d)
cp "$dmg" "$out/"
cp "$update" "$out/OpenCrate_aarch64.app.tar.gz"
cp "$update.sig" "$out/OpenCrate_aarch64.app.tar.gz.sig"

{
    printf '%s\n\n---\n\n' "$changes"
    cat <<'NOTES'
**Download:** `OpenCrate_…_aarch64.dmg` for Apple Silicon Macs (M1 and newer). Intel Macs and Windows aren't built for this release.

These builds aren't signed yet, so the first launch needs one extra step: open the .dmg and drag OpenCrate to Applications. If macOS says it can't be opened, go to System Settings → Privacy & Security and click **Open Anyway** (or right-click OpenCrate → Open).

What OpenCrate does and how to use it: see the [user manual](https://github.com/WhatMeansGithub/OpenCrate-releases#readme).

OpenCrate backs up your DJ libraries before it writes to them, but this is an early alpha: keep your own backups too.
NOTES
} > "$out/notes.md"

url="https://github.com/$REPO/releases/download/$tag/OpenCrate_aarch64.app.tar.gz"
printf '%s\n' "$changes" > "$out/changes.md"
jq -n --arg v "$version" --rawfile n "$out/changes.md" --arg d "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --arg p "$PLATFORM" --arg u "$url" --rawfile s "$update.sig" \
    '{version: $v, notes: $n, pub_date: $d, platforms: {($p): {url: $u, signature: $s}}}' > "$out/latest.json"

if [ "$DRY" = 1 ]; then
    say "Dry run: nothing uploaded. Prepared in $out:"
    ls -la "$out"
    exit 0
fi

# 4. Release: draft, upload, then public (so it's never public without
# its downloads).
say "Creating the release on $REPO"
gh release create "$tag" --repo "$REPO" --title "OpenCrate $tag" --notes-file "$out/notes.md" \
    --target main --prerelease --draft \
    "$out/$(basename "$dmg")" "$out/OpenCrate_aarch64.app.tar.gz" "$out/OpenCrate_aarch64.app.tar.gz.sig"
gh release edit "$tag" --repo "$REPO" --draft=false

# 5. The update feed and the manual, only after the release is public.
say "Updating latest.json and the manual"
repo_dir="$out/releases"
gh repo clone "$REPO" "$repo_dir" -- --quiet --depth 1
cp "$out/latest.json" "$repo_dir/latest.json"
cp docs/MANUAL.md "$repo_dir/README.md"
git -C "$repo_dir" add latest.json README.md
if ! git -C "$repo_dir" diff --cached --quiet; then
    git -C "$repo_dir" commit --quiet -m "OpenCrate $tag: $PLATFORM update info and manual"
    git -C "$repo_dir" push --quiet
fi
rm -rf "$out"

# 6. The website's manual and "What's new" pages. The release is already
# public by now, so a failure here only needs this one script run again.
say "Updating the website"
scripts/publish-site.sh || echo "warning: the website wasn't updated; run scripts/publish-site.sh"
say "Published: https://github.com/$REPO/releases/tag/$tag"
