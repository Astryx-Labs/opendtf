#!/usr/bin/env bash
# Build the user guide PDF from docs/guide/OpenDTF-User-Guide.html with
# Chrome headless (print to PDF, Letter). macOS paths; set CHROME to override.
#
#   tools/guide.sh
#
# Output: docs/OpenDTF-User-Guide.pdf
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
chrome="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
out="docs/OpenDTF-User-Guide.pdf"
"$chrome" --headless=new --disable-gpu --no-pdf-header-footer \
  --allow-file-access-from-files --run-all-compositor-stages-before-draw \
  --virtual-time-budget=10000 \
  --print-to-pdf="$root/$out" "file://$root/docs/guide/OpenDTF-User-Guide.html" 2>/dev/null
ls -l "$out"
