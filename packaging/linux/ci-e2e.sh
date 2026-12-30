#!/usr/bin/env bash
# CI only (ubuntu runner): the Linux keep-awake and USB-rule paths of the
# built app, end to end.
#
# 1. Keep awake: `opendtf-app --self-test-keep-awake 6` takes logind's sleep
#    inhibitor (org.freedesktop.login1.Manager.Inhibit over the system bus)
#    for 6 s; `systemd-inhibit --list` must show OpenDTF's sleep block while
#    it holds and not after.
# 2. USB rule: the rule text, the root script and its arguments exactly as
#    "Set up USB access…" hands them to pkexec, run with sudo instead (the
#    same script, the same file). The file must hold exactly the expected
#    lines, `udevadm verify` must accept it, and the app's read-only check
#    must then report every built-in printer covered (before: missing).
#    The file is removed at the end.
#
#   packaging/linux/ci-e2e.sh target/debug/opendtf-app
set -euo pipefail
app="$(realpath "$1")"
fail=0
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; fail=1; }

# 1. Keep awake. A CI runner has no login session, so polkit refuses logind's
# sleep block to the runner user (a desktop user's active session is allowed):
# take it as root here. The code path is the same.
out="$(mktemp)"
sudo env HOME="$(mktemp -d)" "$app" --self-test-keep-awake 6 >"$out" 2>&1 &
pid=$!
sleep 3
list="$(systemd-inhibit --list --no-pager || true)"
echo "$list"
if echo "$list" | grep -Eq 'OpenDTF.*sleep.*block'; then ok "OpenDTF's sleep block is listed while held"; else bad "no OpenDTF sleep block while held"; fi
if wait "$pid"; then ok "the keep-awake self-test exited 0"; else bad "the keep-awake self-test failed"; fi
cat "$out"
if systemd-inhibit --list --no-pager | grep -q 'OpenDTF'; then bad "OpenDTF's block is still listed after"; else ok "released after"; fi

# 2. The USB rule.
rule=/etc/udev/rules.d/60-opendtf.rules
if [ -e "$rule" ]; then echo "$rule already exists on the runner"; exit 1; fi
if "$app" --udev check; then bad "the check says covered before the rule exists"; else ok "missing before the rule"; fi
script="$("$app" --udev print-script)"
read -r -a vendors <<<"$("$app" --udev print-vendors)"
"$app" --udev print-rules | sudo sh -c "$script" opendtf-udev "$rule" "${vendors[@]}"
expected='SUBSYSTEM=="usb", ATTR{idVendor}=="04b4", ATTR{idProduct}=="00f1", TAG+="uaccess", MODE="0660", GROUP="plugdev"
SUBSYSTEM=="usb", ATTR{idVendor}=="04b8", ATTR{idProduct}=="1187", TAG+="uaccess", MODE="0660", GROUP="plugdev"'
got="$(grep -v '^#' "$rule")"
if [ "$got" = "$expected" ]; then ok "$rule holds exactly the two expected rules"; else bad "$rule: $got"; fi
if [ "$(stat -c %a "$rule")" = 644 ]; then ok "mode 644"; else bad "mode $(stat -c %a "$rule")"; fi
if [ -e "$rule.tmp" ]; then bad "the temp file was left"; fi
if udevadm verify --help >/dev/null 2>&1; then
  if udevadm verify "$rule"; then ok "udevadm verify accepts it"; else bad "udevadm verify rejects it"; fi
else
  echo "(udevadm verify not available on this systemd)"
fi
if "$app" --udev check; then ok "the check reports every built-in printer covered"; else bad "the check still reports missing ids"; fi
sudo rm -f "$rule"
sudo udevadm control --reload

[ "$fail" = 0 ] && echo "Linux end to end: OK"
exit "$fail"
