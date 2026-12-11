#!/usr/bin/env bash
# Publish the website (https://opencrate.app): docs/site plus the manual and
# "What's new" pages, to docs/ of the public releases repo (GitHub Pages).
#
# The manual comes from that repo's README, which release.sh writes, so the
# site describes the released app even when this checkout is ahead of it.
#
# Usage: scripts/publish-site.sh [--preview DIR]
#   --preview DIR  build the whole site into DIR and publish nothing

set -euo pipefail

REPO="WhatMeansGithub/OpenCrate-releases"
cd "$(git rev-parse --show-toplevel)"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

gh repo clone "$REPO" "$work/repo" -- --quiet --depth 1
mkdir "$work/site"
cp -R docs/site/. "$work/site/"
python3 scripts/site/build.py "$work/site" "$work/repo/README.md" CHANGELOG.md

if [ "${1:-}" = "--preview" ]; then
    mkdir -p "$2"
    cp -R "$work/site/." "$2/"
    echo "Preview in $2"
    exit 0
fi

# Copying over keeps what only the published copy has (CNAME, .nojekyll).
cp -R "$work/site/." "$work/repo/docs/"
git -C "$work/repo" add docs
if git -C "$work/repo" diff --cached --quiet; then
    echo "The website is already up to date."
else
    git -C "$work/repo" commit --quiet -m "Update the website"
    git -C "$work/repo" push --quiet
    echo "Published: https://opencrate.app"
fi
