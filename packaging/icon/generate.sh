#!/usr/bin/env bash
# Regenerate the OpenDTF icon assets from gen_icon.rs (no dependencies but rustc).
#   packaging/icon/generate.sh            -> packaging/icon/opendtf.svg + opendtf-<N>.png
#   packaging/icon/generate.sh ICONSET    -> also a macOS .iconset folder at ICONSET
# On macOS the PNGs are recompressed with `sips` (the generator writes them
# uncompressed to stay dependency-free).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
mkdir -p "$root/target"
rustc -O --edition 2021 "$here/gen_icon.rs" -o "$root/target/gen_icon"
"$root/target/gen_icon" "$here" ${1:+"$1"}
if command -v sips >/dev/null 2>&1; then
    for f in "$here"/opendtf-*.png ${1:+"$1"/*.png}; do
        sips -s format png "$f" --out "$f" >/dev/null
    done
fi
# The app embeds its window icon from its own crate (the hot-reload dev
# server builds a mirror of the crate folder only).
cp "$here/opendtf-512.png" "$root/crates/opendtf-app/assets/icon-512.png"
