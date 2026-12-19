# Packaging

Everything here builds from the **release** profile with the pinned toolchain
(`OPENDTF_TOOLCHAIN`, default `1.99.1`). Build outputs land under `target/`
and are never committed.

## Icon (`icon/`)

`gen_icon.rs` draws the OpenDTF mark (three overlapping process-ink circles,
cyan `#00a8e6`, magenta `#e0008c`, yellow `#f9d600`, mixed subtractively,
on a dark rounded square on the macOS icon grid). It needs nothing but
`rustc`:

```sh
packaging/icon/generate.sh                 # rewrites icon/opendtf.svg and icon/opendtf-<N>.png
packaging/icon/generate.sh target/X.iconset  # plus a macOS iconset
```

The committed PNGs (16–1024) and SVG are used by the Linux packages and by
the app itself (`rune::set_app_icon` when it runs outside a bundle, e.g.
`cargo run`, so the Dock / taskbar shows the mark too).

## macOS (`macos/`)

```sh
packaging/macos/build.sh          # SKIP_DMG=1 for the .app only
```

Produces `target/release/bundle/OpenDTF.app` and
`target/release/bundle/OpenDTF-<version>.dmg` (with an `/Applications`
link to drag onto).

- `Info.plist.in`: bundle id `org.opendtf.app`, version from the workspace
  `Cargo.toml`, `LSMinimumSystemVersion` 11.0 (`MACOSX_DEPLOYMENT_TARGET`
  overrides), high-resolution capable. Document types: `.odtf` projects
  (exported type `org.opendtf.project`, role Editor, owner) and PNG / JPEG /
  TIFF artwork (Viewer, alternate), so files can be dropped on the Dock icon or
  opened with "Open With"; the app receives them through `App::on_open_files`.
- Signing is **ad hoc** (`codesign -s -`), with the hardened runtime and no
  entitlements. Downloaded copies need right-click → Open the first time (or
  `xattr -dr com.apple.quarantine /Applications/OpenDTF.app`). Developer ID
  signing and notarization need an Apple account and are not scripted here.

### The CLI

The `opendtf` command ships inside the app at
`OpenDTF.app/Contents/MacOS/opendtf`. To put it on your PATH:

```sh
sudo ln -sf /Applications/OpenDTF.app/Contents/MacOS/opendtf /usr/local/bin/opendtf
# or, without sudo:
mkdir -p ~/.local/bin && ln -sf /Applications/OpenDTF.app/Contents/MacOS/opendtf ~/.local/bin/opendtf
```

### USB access

The printer board (04b4:00f1) is a vendor-class device that `nusb` opens
through IOKit. A non-sandboxed app needs **no entitlement and no privacy
prompt** for that: `com.apple.security.device.usb` only matters inside the
App Sandbox, which OpenDTF does not use, and the hardened runtime has no USB
restriction. macOS has no kernel driver claiming the board, so there is
nothing to detach. Only one program can hold the device at a time: quit the
app before using `opendtf` commands that talk to the printer (they report
"in use" otherwise).

## Linux (`linux/`)

```sh
packaging/linux/build.sh          # on Linux
```

Produces `target/release/linux/OpenDTF.AppDir` (AppImage-ready: `AppRun`,
desktop entry, icon, `.DirIcon`), `opendtf-<version>-linux-<arch>.tar.gz`
and, when `appimagetool` is installed, an `.AppImage`.

| File | Installs to |
| --- | --- |
| `org.opendtf.OpenDTF.desktop` | `share/applications/` (`Exec=opendtf-app %U`; the app id matches `rune::set_app_id`) |
| `org.opendtf.OpenDTF.xml` | `share/mime/packages/`: `application/x-opendtf-project` for `*.odtf` |
| `../icon/opendtf-<N>.png`, `opendtf.svg` | `share/icons/hicolor/<N>x<N>/apps/org.opendtf.OpenDTF.png`, `scalable/apps/…svg` |
| `70-opendtf.rules` | `/etc/udev/rules.d/` (tarball) or `/usr/lib/udev/rules.d/` (.deb) |
| `install.sh` | in the tarball: `sudo ./install.sh` installs to `/usr/local` and the udev rule |

The udev rule tags the board `uaccess`, so systemd-logind gives the user at
the seat access when it's plugged in: no sudo and no group membership. It
keeps `GROUP="plugdev"` as a fallback for systems without logind. It must
sort before `73-seat-late.rules`, hence the `70-` prefix. Replug the printer
after installing it.

A `.deb`: `cargo install cargo-deb && cargo deb -p opendtf-app` (metadata
in `crates/opendtf-app/Cargo.toml`; it bundles the CLI, desktop entry, MIME
type, icons and the udev rule). Run `packaging/linux/build.sh` or
`cargo build --release -p opendtf-cli` first so the CLI binary exists.

These scripts were written on macOS and are not yet exercised on Linux.
