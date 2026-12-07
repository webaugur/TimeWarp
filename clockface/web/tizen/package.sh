#!/usr/bin/env bash
# Package web/out as a Tizen TV widget, install it and launch it.
# Usage: web/tizen/package.sh [target-name]   (default UN32M4500)
# Needs Tizen Studio CLI on PATH and an active developer security profile.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
web="$(dirname "$here")"
target="${1:-UN32M4500}"
stage="$web/out/tizen"; rm -rf "$stage"; mkdir -p "$stage"
sed -e "s|__CF_API__|${CF_API:-http://10.0.0.186:8080}|" -e "s|__CF_LOG__|${CF_LOG:-}|" -e "s|__CF_RELOAD__|${CF_RELOAD:-true}|" "$web/out/index.html" > "$stage/index.html"
cp "$web/out/polyfill.js" "$web/out/video.js" "$web/out/clockface.tv.js" "$here/config.xml" "$stage/"
cp "$here/icon.png" "$stage/"
# Diagnostics only: CF_IDLE=true ships an empty clockface.tv.js (plate image + log pings only).
[ "${CF_IDLE:-false}" = true ] && : > "$stage/clockface.tv.js"
cd "$stage"
tizen package -t wgt -- "$stage"
wgt="$(ls "$stage"/*.wgt)"
tizen install -n "$(basename "$wgt")" -t "$target" -- "$stage"
tizen run -p TWClockRst.ClockfaceRust -t "$target"
