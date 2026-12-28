# Printer profiles

OpenDTF drives printers through **profiles**: short text files that say how one printer differs from another on the same controller board.

## How it fits together

- A **backend** is the code for one controller board. It holds every safety rule. Only the OpenDTF project adds one, with simulator tests.
- A **profile** is a TOML file of values for one printer on a backend. Anyone can write one. It can't hold code or USB commands, and a value outside the backend's limits is refused before anything moves.

The one backend today is **`wly-fx3`**: the board (USB `04b4:00f1`) in both Lancelot M1630 models.

## Statuses

| Status | Meaning |
|---|---|
| **Stable** | Tested by the OpenDTF team on the real printer. |
| **Beta** | Tried by the printer's owner, with support bundles reviewed by the OpenDTF team; not tested by the team. |
| **Alpha** | Values from a capture or a draft, not yet tried on the real printer. Watch the first moves, the first head clean and the first print. |

A profile **loaded from a file is always Alpha**, and OpenDTF asks you to confirm before its first move.

The built-in profiles:

| Profile | Status |
|---|---|
| Lancelot M1630 Pro (`m1630-pro`) | Stable |
| Lancelot M1630 (`m1630`) | Alpha. Tested on a real M1630 by its owner; print quality is still being fine-tuned. |

### How a profile moves from alpha to stable

1. **Alpha:** it passes `opendtf profile check`. Every new profile starts here.
2. **Beta:** the owner ran the [test list](#trying-a-profile-on-your-printer) and sent support bundles and print photos, which the team reviewed.
3. **Stable:** the team ran the same tests itself, plus long prints and the queue.

## The format

[`profiles/TEMPLATE.toml`](../profiles/TEMPLATE.toml) explains every field. The sections:

- **`[printer]`**: `id` (lowercase, digits and `-`; never changes), `name`, `short_name`, `status`, `backend`, `usb` (vendor:product), `version`, `tested_by`.
- **`[head]`**: `model` and the ink `layout` across the head's rows.
- **`[pump]`**: the pump `bit`; head clean times (`clean_pulse_ms`, `clean_drain_ms`, `clean_mic_ms`, `clean_final_drain_ms`); the power `flush` (`soak-then-clean` or `capped-run`) with `flush_pump_ms` and `flush_soak_ms`; `load_ink_ms`; `white_circulation` (default `true`; `false` keeps the white-ink circulation off).
- **`[motion]`**: `speeds` (`["high", "medium", "low"]`, or `["one"]` with `print_table` and `print_divider`), `overrun`, `fast_return`, `settle_max_ms`. Optional `preroll_move` and `return_move` (`[table, divider]`, table 50–4000, divider ≥ 13,000,000; default the slow profile) and `reg_4108_bit4` (accepted, not used yet).
- **`[carriage]`**: `travel_default` (until measured), `print_start_mm`, `origin_offset_counts` (shifts the print start), `home_fire_bias` (one value or one per speed, 540–610; default 574, 572, 570).
- **`[maintenance]`** (optional, defaults are the M1630 Pro's): `wipe_sweep_steps` (3000–4300), `clean_return_divider` (40–400 million), `cap_from_clean`, `job_tray_height` (800–2000), `spit_ms` (2000–6000).
- **`[feed]`**: `steps_per_nozzle = [numerator, denominator]`, the film feed scale (38.4–42.5; default 728091/18000).
- **`[film]`**: `image_rotation`, `0` or `180` (180 prints the sheet bottom-first, each design turned half a turn in place; default 0, the top first).
- **`[cutter]`**: `present`.
- **`[color]`**: `builtin`, the built-in color profile: `"m1630-pro"` (default), `"m1630-pro-1080"` or `"m1630-original"`; or `builtins = [...]`, one per print mode (the first for any other mode, its ink scaled to that mode's rows).
- **`[print]`** (optional): `modes` (`"720x1080"` 6 passes, `"720x1440"` 8 passes; default `["720x1440"]`), `default_mode`, and `three_drops` (modes that may also print with three drop sizes, e.g. `["720x1080"]`).
- **`[text]`**: optional short lines for Settings.

Unknown fields are refused. A missing `[motion]`, `[carriage]` or `[cutter]` falls back to safe values. A profile with no `[pump]` is refused.

## The limits (`wly-fx3`)

| Value | Limit |
|---|---|
| Pump bit | `0x02` or `0x08` only |
| One pump run | ≤ 8,100 ms; no required run may be 0 |
| One head clean, total pump time | ≤ 20,000 ms |
| One power flush, total pump time | ≤ 24,000 ms |
| Print move | table 800–4,000; divider 8–40 million |
| Overrun | 500–2,500 counts |
| Settle wait | ≤ 5,000 ms |
| Carriage travel | 10,000–13,900 counts |
| Print start | 50–150 mm |
| Origin offset | 0–1,500 counts |

No profile can write the board's flash, replay captured motion, or skip pump-off, the arrival check or Preflight's checks.

## Printers on this computer (`system`)

Printers on the computer's own driver use backend `system` and a `[page]` section: `paper`, `margin_in`, `dpi` (300, 600 or 720), `mirror`, `white = "none"` and an optional `icc` file name. They have no status. See `profiles/system-printer.toml` and the user guide.

## Checking a profile

```sh
opendtf profile check my-printer.toml
```

Lines are marked ✓ (passed), ! (a note) or ✕ (refused). `opendtf profile list` lists the built-in profiles.

## Trying a profile on your printer

1. Run `opendtf profile check` until there are no ✕ lines.
2. In **Settings › Printers › M1630**, choose **Load a profile file…**.
3. Before the first move, OpenDTF asks **Try this profile on the printer?** Stay at the printer with a hand near the power switch.
4. Test in this order, and stop at the first surprise:
   - start-up;
   - **Settings › Printers › Calibration › Measure…**, and save the result;
   - a nozzle check;
   - a head clean: ink should reach the waste bottle;
   - a small two-way print, then a one-way print;
   - the two-way alignment test.
5. Save a support bundle (**Help › Export support bundle…**).

## Adding a new printer

**Submitting new printers opens soon.** Please don't send USB captures yet. A printer on another board needs a new backend first: [open an issue](https://github.com/Astryx-Labs/opendtf/issues) to plan it with us.

## License

Profiles are part of OpenDTF and licensed under the [GNU Affero General Public License v3 or later](../LICENSE), like the rest of the project.
