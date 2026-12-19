#!/usr/bin/env bash
# Build OpenDTF for Linux from the release profile and lay it out as
#   target/release/linux/OpenDTF.AppDir           (AppImage-ready)
#   target/release/linux/opendtf-<ver>-linux-<arch>.tar.gz
# and, when `appimagetool` is on PATH, OpenDTF-<ver>-<arch>.AppImage.
#
# Run on Linux (x86_64 or aarch64). Build dependencies for the Rune UI and
# USB: a C toolchain, pkg-config, libudev-dev, libxkbcommon-dev,
# libwayland-dev, libx11-dev / libxcursor-dev / libxrandr-dev / libxi-dev,
# libvulkan-dev (or mesa), libfontconfig-dev, libdbus-1-dev.
#
# A .deb: `cargo install cargo-deb && cargo deb -p opendtf-app`
# (metadata in crates/opendtf-app/Cargo.toml; it installs the udev rule,
# desktop entry, MIME type and icons from this folder).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"

toolchain="${OPENDTF_TOOLCHAIN:-1.99.1}"
version="$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p;}' Cargo.toml)"
arch="$(uname -m)"
app_id="org.opendtf.OpenDTF"

echo "==> cargo build --release $version ($arch)"
cargo "+$toolchain" build --release -p opendtf-app -p opendtf-cli

out="$root/target/release/linux"
appdir="$out/OpenDTF.AppDir"
rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" \
         "$appdir/usr/share/applications" \
         "$appdir/usr/share/mime/packages" \
         "$appdir/usr/share/icons/hicolor/scalable/apps" \
         "$appdir/usr/lib/udev/rules.d" \
         "$appdir/usr/share/doc/opendtf"

install -m 755 target/release/opendtf-app "$appdir/usr/bin/opendtf-app"
install -m 755 target/release/opendtf "$appdir/usr/bin/opendtf"
strip "$appdir/usr/bin/opendtf-app" "$appdir/usr/bin/opendtf" 2>/dev/null || true

install -m 644 "$here/$app_id.desktop" "$appdir/usr/share/applications/$app_id.desktop"
install -m 644 "$here/$app_id.xml" "$appdir/usr/share/mime/packages/$app_id.xml"
install -m 644 "$here/70-opendtf.rules" "$appdir/usr/lib/udev/rules.d/70-opendtf.rules"
install -m 644 "$root/packaging/icon/opendtf.svg" \
    "$appdir/usr/share/icons/hicolor/scalable/apps/$app_id.svg"
for n in 16 24 32 48 64 128 256 512; do
    d="$appdir/usr/share/icons/hicolor/${n}x${n}/apps"
    mkdir -p "$d"
    install -m 644 "$root/packaging/icon/opendtf-$n.png" "$d/$app_id.png"
done
install -m 644 "$root/packaging/README.md" "$root/LICENSE" "$root/NOTICE" "$root/packaging/DISCLAIMER.txt" \
    "$appdir/usr/share/doc/opendtf/"

# AppImage conventions: desktop entry, icon and AppRun at the top.
cp "$here/$app_id.desktop" "$appdir/$app_id.desktop"
cp "$root/packaging/icon/opendtf-256.png" "$appdir/$app_id.png"
ln -sf "$app_id.png" "$appdir/.DirIcon"
cat > "$appdir/AppRun" <<'RUN'
#!/bin/sh
# AppImage entry point: `opendtf` as argv[1] runs the CLI, anything else the app.
here="$(dirname "$(readlink -f "$0")")"
if [ "${1:-}" = "opendtf" ] || [ "$(basename "${ARGV0:-}")" = "opendtf" ]; then
    [ "${1:-}" = "opendtf" ] && shift
    exec "$here/usr/bin/opendtf" "$@"
fi
exec "$here/usr/bin/opendtf-app" "$@"
RUN
chmod 755 "$appdir/AppRun"

echo "==> tarball"
tarball="$out/opendtf-$version-linux-$arch.tar.gz"
stage="$out/opendtf-$version"
rm -rf "$stage"
mkdir -p "$stage"
cp -R "$appdir/usr/." "$stage/"
install -m 755 "$here/install.sh" "$stage/install.sh"
tar -C "$out" -czf "$tarball" "opendtf-$version"
rm -rf "$stage"

if command -v appimagetool >/dev/null 2>&1; then
    echo "==> AppImage"
    ARCH="$arch" appimagetool "$appdir" "$out/OpenDTF-$version-$arch.AppImage"
else
    echo "(appimagetool not found: AppDir left at $appdir)"
fi

echo
du -sh "$appdir" | sed 's/^/AppDir: /'
du -h "$tarball" | sed 's/^/tarball: /'
