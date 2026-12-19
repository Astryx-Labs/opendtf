#!/usr/bin/env bash
# Build OpenDTF.app and a .dmg from the release profile.
#
#   packaging/macos/build.sh            # app + dmg
#   SKIP_DMG=1 packaging/macos/build.sh # app only
#   UNIVERSAL=1 packaging/macos/build.sh # one app for Apple silicon and Intel
#
# Output:
#   target/release/bundle/OpenDTF.app
#   target/release/bundle/OpenDTF-<version>.dmg
#
# Signing:
#   By default the app is signed ad hoc (`codesign -s -`): it runs on this Mac
#   and, after right-click → Open, on others.
#   MACOS_SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" signs it
#   for distribution (hardened runtime, secure timestamp).
#   With that, and NOTARIZE=1 plus App Store Connect API key variables
#   (APPLE_API_KEY_PATH = the .p8 file, APPLE_API_KEY_ID, APPLE_API_ISSUER_ID),
#   the app and the dmg are notarized by Apple and stapled, so they open on
#   any Mac with no warning.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"

toolchain="${OPENDTF_TOOLCHAIN:-1.99.1}"
cargo=(cargo "+$toolchain")

version="$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p;}' Cargo.toml)"
[ -n "$version" ] || { echo "no workspace version in Cargo.toml" >&2; exit 1; }
min_macos="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
export MACOSX_DEPLOYMENT_TARGET="$min_macos"

if [ -n "${UNIVERSAL:-}" ]; then
    # One app for Apple silicon and Intel: build both, then join them with lipo.
    echo "==> cargo build --release, universal (arm64 + x86_64) $version"
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
        "${cargo[@]}" build --release --target "$t" -p opendtf-app -p opendtf-cli
    done
    mkdir -p "$root/target/release"
    for b in opendtf-app opendtf; do
        lipo -create -output "$root/target/release/$b" \
            "$root/target/aarch64-apple-darwin/release/$b" \
            "$root/target/x86_64-apple-darwin/release/$b"
    done
else
    echo "==> cargo build --release (opendtf-app, opendtf CLI) $version"
    "${cargo[@]}" build --release -p opendtf-app -p opendtf-cli
fi

out="$root/target/release/bundle"
app="$out/OpenDTF.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

# Executables: the app, and the CLI next to it for advanced use
# (`ln -s /Applications/OpenDTF.app/Contents/MacOS/opendtf /usr/local/bin/opendtf`).
cp "$root/target/release/opendtf-app" "$app/Contents/MacOS/opendtf-app"
cp "$root/target/release/opendtf" "$app/Contents/MacOS/opendtf"
strip -x "$app/Contents/MacOS/opendtf-app" "$app/Contents/MacOS/opendtf" 2>/dev/null || true

echo "==> icon"
iconset="$root/target/OpenDTF.iconset"
rm -rf "$iconset" "$root/target/icon-build"
rustc -O --edition 2021 "$root/packaging/icon/gen_icon.rs" -o "$root/target/gen_icon"
"$root/target/gen_icon" "$root/target/icon-build" "$iconset" >/dev/null
iconutil -c icns "$iconset" -o "$app/Contents/Resources/OpenDTF.icns"

sed -e "s/@VERSION@/$version/g" -e "s/@MIN_MACOS@/$min_macos/g" \
    "$here/Info.plist.in" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
printf 'APPL????' > "$app/Contents/PkgInfo"

identity="${MACOS_SIGN_IDENTITY:--}"
sign_args=(--force --options runtime --sign "$identity")
[ "$identity" != "-" ] && sign_args+=(--timestamp)
if [ -n "${NOTARIZE:-}" ] && [ "$identity" = "-" ]; then
    echo "NOTARIZE needs MACOS_SIGN_IDENTITY (a Developer ID Application identity)" >&2
    exit 1
fi

notarize() { # $1 = a .zip or .dmg to submit
    xcrun notarytool submit "$1" --wait --timeout 30m \
        --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY_ID" \
        --issuer "$APPLE_API_ISSUER_ID"
}

echo "==> codesign ($([ "$identity" = "-" ] && echo "ad hoc" || echo "$identity"))"
# Inner code first, then the bundle. No entitlements: the app isn't
# sandboxed, so USB (IOKit via nusb) needs none.
codesign "${sign_args[@]}" "$app/Contents/MacOS/opendtf"
codesign "${sign_args[@]}" "$app"
codesign --verify --strict --verbose=1 "$app"

if [ -n "${NOTARIZE:-}" ]; then
    echo "==> notarize the app"
    zip="$out/OpenDTF-notarize.zip"
    rm -f "$zip"
    ditto -c -k --keepParent "$app" "$zip"
    notarize "$zip"
    rm -f "$zip"
    xcrun stapler staple "$app"
    spctl --assess --type execute --verbose=2 "$app"
fi

if [ -z "${SKIP_DMG:-}" ]; then
    echo "==> dmg"
    dmg="$out/OpenDTF-$version.dmg"
    stage="$(mktemp -d "${TMPDIR:-/tmp}/opendtf-dmg.XXXXXX")"
    trap 'rm -rf "$stage"' EXIT
    cp -R "$app" "$stage/"
    ln -s /Applications "$stage/Applications"
    cp "$root/packaging/DISCLAIMER.txt" "$stage/DISCLAIMER.txt"
    rm -f "$dmg"
    hdiutil create -quiet -volname "OpenDTF $version" -srcfolder "$stage" \
        -fs HFS+ -format UDZO -imagekey zlib-level=9 -ov "$dmg"
    if [ "$identity" = "-" ]; then
        codesign --force --sign - "$dmg"
    else
        codesign --force --timestamp --sign "$identity" "$dmg"
    fi
    if [ -n "${NOTARIZE:-}" ]; then
        echo "==> notarize the dmg"
        notarize "$dmg"
        xcrun stapler staple "$dmg"
    fi
fi

echo
du -sh "$app" | sed 's/^/app: /'
[ -z "${SKIP_DMG:-}" ] && du -h "$out/OpenDTF-$version.dmg" | sed 's/^/dmg: /'
exit 0
