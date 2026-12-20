#!/usr/bin/env bash
# Regenerate the README screenshots from the app's headless scenes.
# Uses only built-in demo artwork (no vendor data); run after UI changes.
#
#   tools/screenshots.sh
#
# Output: docs/screenshots/<name>.png, 1600 px wide.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
out="docs/screenshots"
mkdir -p "$out"
cargo +"${OPENDTF_TOOLCHAIN:-1.99.1}" build -q -p opendtf-app
app="target/debug/opendtf-app"

# name:scene[:theme]
shots=(
  "workspace:photo"
  "editing:curves"
  "white:white-modes"
  "print:print-confirm-cost"
  "gang-sheet:nest-shapes"
  "maintenance:maintenance"
  "light-theme:light-sheet:light"
  "windows-driver:prefs-driver"
  "settings:prefs-maintenance"
)
for s in "${shots[@]}"; do
  IFS=: read -r name scene theme <<<"$s"
  tmp="$(mktemp -t opendtf-shot).png"
  OPENDTF_THEME="${theme:-dark}" "$app" --snap "$tmp" --scene "$scene" >/dev/null
  # Downscale for the README (the snapshot is 2880 px wide at 2x).
  if command -v sips >/dev/null 2>&1; then
    sips -Z 1600 "$tmp" --out "$out/$name.png" >/dev/null
  else
    convert "$tmp" -resize 1600x "$out/$name.png"
  fi
  rm -f "$tmp"
  echo "$out/$name.png  ($scene)"
done
