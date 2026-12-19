#!/usr/bin/env bash
# Install OpenDTF from the tarball into a prefix (default /usr/local) and set
# up the udev rule so the printer works without sudo.
#   sudo ./install.sh              # /usr/local, udev rule in /etc/udev/rules.d
#   ./install.sh ~/.local          # per user; prints the udev step to run with sudo
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
prefix="${1:-/usr/local}"
app_id="org.opendtf.OpenDTF"

install -Dm 755 "$here/bin/opendtf-app" "$prefix/bin/opendtf-app"
install -Dm 755 "$here/bin/opendtf" "$prefix/bin/opendtf"
install -Dm 644 "$here/share/applications/$app_id.desktop" "$prefix/share/applications/$app_id.desktop"
install -Dm 644 "$here/share/mime/packages/$app_id.xml" "$prefix/share/mime/packages/$app_id.xml"
(cd "$here/share/icons" && find . -type f) | while read -r f; do
    install -Dm 644 "$here/share/icons/$f" "$prefix/share/icons/$f"
done

command -v update-mime-database >/dev/null && update-mime-database "$prefix/share/mime" || true
command -v update-desktop-database >/dev/null && update-desktop-database "$prefix/share/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qtf "$prefix/share/icons/hicolor" || true

rule="$here/lib/udev/rules.d/70-opendtf.rules"
if [ "$(id -u)" = 0 ]; then
    install -Dm 644 "$rule" /etc/udev/rules.d/70-opendtf.rules
    udevadm control --reload && udevadm trigger || true
    echo "udev rule installed; unplug and replug the printer."
else
    echo "For printer access without sudo, run once:"
    echo "  sudo install -Dm 644 '$rule' /etc/udev/rules.d/70-opendtf.rules"
    echo "  sudo udevadm control --reload && sudo udevadm trigger"
fi
echo "Installed to $prefix."
