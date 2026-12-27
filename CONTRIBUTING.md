# Contributing to OpenDTF

Thanks for helping. Bug reports, printer reports, captures analysis, code and docs are all welcome.

## 1. The source rules (required)

OpenDTF stays legal because of how it's built. Read [docs/CLEAN_ROOM.md](docs/CLEAN_ROOM.md). In short:

- **Never** disassemble, decompile or debug vendor software or firmware, and never contribute anything that came from doing so.
- **Never** commit vendor material: binaries, firmware, installers, ICC profiles, calibration tables, start-up scripts, or raw USB captures (`.gitignore` blocks the common types).
- Protocol knowledge comes only from **observing the printer's USB traffic** (USBPcap or usbmon) and from public documents such as user manuals. Write what you observed into a spec under `tools/` together with a verify script that checks each claim against the capture. Mark each claim *proven* or *inferred*.
- Product names are used only to describe compatibility.

Pull requests that break these rules are closed, and their history is removed.

## 2. Hardware safety (required for anything that moves the printer)

OpenDTF drives real motors and an ink pump. Code that talks to the printer must:
- Compute every move from the **live, latched position**, within the limits of the printer profile. Never replay captured motion.
- Lower the capping tray before any carriage move, and never raise it with the carriage out.
- Switch the ink pump off on **every** exit path, errors included, and keep every pump action time-limited.
- Never write board flash.
- Default to a **dry run on the simulated board** (`opendtf-usb`'s `SimWire`), and only touch USB with `--i-am-at-the-printer`.
- Come with simulator tests: fault injection at every I/O step must never leave the pump on, a pass armed, or the carriage outside its limits.

If you test on a real printer, say so in the PR, with the model, what you ran and what happened.

## 3. Adding a printer

Most printers need only a **printer profile**: a TOML file of values (pump signal and timings, print motion, carriage travel, print start, cutter) for a controller board OpenDTF already has a backend for. Start from [`profiles/TEMPLATE.toml`](profiles/TEMPLATE.toml), check it with `opendtf profile check`, test it on your printer (a loaded profile is always alpha), and open a pull request with your test notes and print photos. Never attach USB captures publicly; share them privately. The full guide, including how to capture a printer and the "New printer" issue for non-developers, is [docs/PRINTER-PROFILES.md](docs/PRINTER-PROFILES.md).

A printer on a board OpenDTF doesn't know needs a new **backend** (code), with simulator tests and the hardware safety rules above. Open an issue first so we can plan it together.

## 4. Building and testing

```sh
cargo +1.99.1 test --workspace
cargo +1.99.1 clippy --workspace --all-targets -- -D warnings
cargo +1.99.1 fmt --all
```

**The app:**
- Develop it with hot reload: `rune dev` in `crates/opendtf-app`.
- Render any screen headless with `cargo run -p opendtf-app -- --snap out.png --scene <name>`. The scene list is in `crates/opendtf-app/src/scenes.rs`. Add a scene for any new UI and look at it before you open a PR.

**Optional local data, never committed:**
- `OPENDTF_PMM`: path to your printer's profile package, for the color tests and scenes.
- `OPENDTF_CAPTURES`: the folder holding your USB captures, for the scripts in `tools/`.

## 5. Style

- Use American English in code, UI text and docs.
- Keep the UI text short and plain.
- Keep commits focused, with messages that explain *why*.

## 6. License

By contributing, you agree that your contributions are licensed under the [GNU Affero General Public License v3 or later](LICENSE), the license of the project.
