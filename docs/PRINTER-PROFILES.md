# Printer profiles

OpenDTF drives printers through **profiles**: short text files that say how one printer differs from another on the same kind of controller board. This guide explains the format, the safety limits, what the statuses mean, and how to check and try a profile. Submitting new printers opens soon.

## How it fits together

| Layer | What it is | Who can add one |
|---|---|---|
| **Backend** | The code for one controller board family: how OpenDTF talks to it over USB, starts it, reads its position and status, and sends print passes. Every safety rule lives here. | The OpenDTF project, through a reviewed pull request with simulator tests. |
| **Profile** | A TOML file of values for one printer on a backend: its pump signal and timings, print motion, carriage travel, print start, head layout and cutter. | Anyone. |

A profile **only sets values**. It can't hold code, scripts or raw USB commands, and every value is checked against hard limits the backend declares. A bad profile is refused before it can move anything.

Today OpenDTF has one backend, **`wly-fx3`**: the WLY / Cypress FX3 board (USB `04b4:00f1`) in both Lancelot M1630 models. Another printer with the same controller board may work with a profile of its own. A printer on any other board needs a new backend (code) first.

## Statuses

| Status | Meaning |
|---|---|
| **Stable** | Tested by the OpenDTF team on the real printer. |
| **Beta** | Tried by the printer's owner (start-up, Measure…, a head clean and prints), with support bundles reviewed by the OpenDTF team; not tested by the team. |
| **Alpha** | Values from a capture or a draft, not yet tried on the real printer. Watch the first moves, the first head clean and the first print. |

Settings › Printers › M1630 shows the status beside each profile, with this line under the list: "OpenDTF comes with no warranty (AGPL v3). Alpha and beta profiles haven't been tested by the OpenDTF team." A profile **loaded from a file is always Alpha**, whatever the file says, and OpenDTF asks you to confirm before its first move.

The built-in profiles:

| Profile | Status |
|---|---|
| Lancelot M1630 Pro (`m1630-pro`) | Stable |
| Lancelot M1630 (`m1630`) | Alpha. It has printed on a real M1630, but print position, Measure… and color still need work. Its values come from a capture of the vendor app. |

### How a profile moves from alpha to stable

1. **Alpha:** the profile passes `opendtf profile check`. Its values come from a capture or a draft and haven't been tried on the printer. Every new profile starts here.
2. **Beta:** the printer's owner tried it on the real printer and sent support bundles: start-up, **Measure…** (saved), a nozzle check, a head clean with ink reaching the waste bottle, a small two-way and a one-way print, and the two-way alignment test. The OpenDTF team reviewed the bundles and the print photos. The team changes the status in the built-in profile.
3. **Stable:** the OpenDTF team tested it on the real printer itself (the same list, plus long prints and the queue).

A profile drops back a step if a release changes how it drives the printer in a way it hasn't been tried with.

## The format

[`profiles/TEMPLATE.toml`](../profiles/TEMPLATE.toml) has every field with an explanation. The sections:

- **`[printer]`**: `id` (never changes; lowercase letters, digits and `-`), `name`, optional `short_name`, `status` (`alpha`, `beta` or `stable`), `backend`, `usb` (vendor:product in hex), `version`, `tested_by`.
- **`[head]`**: `model` and the ink `layout` across the head's rows.
- **`[pump]`**: the `0x401E` pump `bit`; the head clean's runs (`clean_pulse_ms`, `clean_drain_ms`, `clean_mic_ms`, `clean_final_drain_ms`, 0 = none); the power `flush` (`soak-then-clean` or `capped-run`) with `flush_pump_ms` and `flush_soak_ms`; `load_ink_ms`.
- **`[motion]`**: `speeds` (`["high", "medium", "low"]` for the backend's decoded print moves, or `["one"]` with this printer's own `print_table` and `print_divider`), `overrun` (run-up and run-out, encoder counts), `fast_return`, `settle_max_ms`.
- **`[carriage]`**: `travel_default` (until measured), `print_start_mm`, and `origin_offset_counts` (0 if absent): counts added to the print origin so a print start lands where the vendor app's does (the original M1630: 720, from Wellprint's 3 328 for 92 mm).
- **`[cutter]`**: `present`.
- **`[color]`**: `builtin`, the built-in color profile used when no profile package is loaded: `"m1630-pro"` (the default when absent) or `"m1630-original"` ([how they were made](../tools/color/BUILTIN_PROFILE.md)). A loaded `.pmm` or `.icc` still takes over.
- **`[text]`**: optional short lines for Settings.

Unknown fields are refused, so a typo can't silently do nothing.

**Missing sections fall back to safe values:** no `[motion]` uses the backend's slowest print move at one speed; no `[carriage]` uses a short 12,000-count travel until you measure it; no `[cutter]` leaves the cutter off. A profile with no `[pump]` is refused, since OpenDTF can't clean or flush without it.

## The limits (`wly-fx3`)

| Value | Limit |
|---|---|
| Pump bit | `0x02` or `0x08` only (never the cutter's `0x10`) |
| One pump run | ≤ 8,100 ms; no required run may be 0 |
| One head clean, total pump time | ≤ 20,000 ms |
| One power flush, total pump time | ≤ 24,000 ms |
| Print move | table 800–4,000 steps; divider 8–40 million |
| Overrun | 500–2,500 counts, and at least the print move's ramp (table ÷ 1.8829) |
| Settle wait | ≤ 5,000 ms |
| Carriage travel | 10,000 up to the 13,900-count ceiling, leaving room for the overrun |
| Print start | 50–150 mm |
| Origin offset | 0–1,500 counts, leaving at least 4 in of printable width with the print start and overrun |

Things no profile can do, whatever it says: write the board's flash, replay captured motion, or skip pump-off on every exit, the arrival check after every move, or Preflight's travel and width checks.

## Printers on this computer (`system`)

Printers on the computer's own driver use backend `system` and a `[page]` section instead of the board sections: `paper`, `margin_in`, `dpi` (300, 600 or 720), `mirror`, `white = "none"` and an optional `icc` file name. These printers have no Alpha / Beta / Stable status (a `status` line is ignored). The built-in one is `profiles/system-printer.toml`. How to use these printers is in the user guide, under Printers on this computer.

## Checking a profile

```sh
opendtf profile check my-printer.toml
```

Each line is marked ✓ (passed), ! (a note, for example "cutter not present: auto-cut stays off") or ✕ (refused). The last line says whether the profile is usable. `opendtf profile list` lists the built-in profiles.

## Trying a profile on your printer

1. Run `opendtf profile check` until there are no ✕ lines.
2. In OpenDTF, open **Settings › Printers › M1630** and choose **Load a profile file…**. OpenDTF checks it again, keeps a copy in its settings folder, and selects it as Alpha.
3. The first time it would move the printer, OpenDTF asks **Try this profile on the printer?** Stay at the printer with a hand near the power switch.
4. Test in this order, and stop at the first surprise:
   - start-up;
   - **Settings › Printers › Calibration › Measure…**, and save the result;
   - a nozzle check;
   - a head clean: ink should reach the waste bottle;
   - a small two-way print, then a one-way print;
   - the two-way alignment test.
5. Save a support bundle (**Help › Export support bundle…**) after the tests.

## Adding a new printer

**Submitting new printers opens soon.** We're still setting up a private way to send us what a new printer needs, so please don't send USB captures yet. The format, limits and check above stay the same, and you can already try a profile file on your own printer (see [Trying a profile on your printer](#trying-a-profile-on-your-printer)).

A printer on a controller board OpenDTF doesn't know needs a new backend (code) first; [open an issue](https://github.com/Astryx-Labs/opendtf/issues) if you'd like to plan one with us.

## License

Profiles are part of OpenDTF and licensed under the [GNU Affero General Public License v3 or later](../LICENSE), like the rest of the project.
