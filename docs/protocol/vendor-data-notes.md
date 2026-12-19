# Notes from Vendor Data Files

> **Provenance.** On 2026-12-18 the project owner decided to consult vendor **data** files from their own backup of the software that came with the printer (`BACKUP/DO NOT DELETE/…`), to speed things up. Vendor **programs** (`.exe`/`.dll`) were **not** disassembled. This file records facts only. No vendor file is copied into the repo. See `../CLEAN_ROOM.md`, "Consulted vendor data".

## Sources

| ID | File | What it is |
|---|---|---|
| V1 | `ZIP SOFT…/M1630PRO-V1-Firmware setting.cfg` | GB18030 INI. A **board init script**: 672 entries (342 used) of named register operations |
| V2 | `ZIP SOFT…/M1630PRO-V1-Clean setting.cfg` | INI. Motion and cleaning parameters with a `CRC16` field |
| V3 | `ZIP SOFT…/Usb3CtrlTool-…/RegConfig/MainBoard/TEST666.ini`, `HeadBoard/TX800/TEST777.ini` | Register bit maps for the tool's I/O monitor |
| V4 | `ZIP SOFT…/Usb3CtrlTool-…/CmdsRecord/default` | Paths from the vendor's own PC, e.g. `…\8058DC开机初始化参数0730.cfg` ("8058DC power-on init parameters"), `DC-CleanDownLoad.cfg` |
| V5 | `BACKUP/Colorbox Printer-F1080-DTF-ML-720x1440-4cw-260417.pmm` and `pmm.zip` | Zip archive: `PrinterCalibration.xml` plus ICC profiles |

## 1. The board is register-addressed

The control electronics are a **main board (MB)** and a **head board (HB)**. Board code "8058DC" with DC motors (V4); head board family "TX800" (V3). Both are driven through a flat register space (V1):

| Range | Block | Examples (V1/V3) |
|---|---|---|
| `0x4008–0x400F` | MB main control/status | `MB_MAIN_CTRL_0` 0x4008, `MAIN_CTRL_3` 0x400B, `MB LINK` 0x400C, `MAIN_STATUS_3` 0x400F |
| `0x4013–0x4017` | MB I/O + LED | motor pulse/dir bits 0x4013; limit switches 0x4015/0x4016 (X/Y/Z L/R, UP/DOWN, HEAD); `MB_LED_CTRL` 0x4017 |
| `0x4050–0x405F` | X motor (carriage) | `MOTO_X0_TABLEN`, `MOTO_X0_LEN` (32-bit), `MOTO_X0_DIVIDEND`, `MOTOR_X_AND_0_RATE` |
| `0x4080–0x40A4` | Y0/Y1 motors (feed) | `MOTO_Y0_*`, `MOTO_Y1_*`, `MOTOR_Y_CTRL_0`, `MOTOR_Y0_Y1_TRIG_CTRL`, status 0x40A0/0x40A2 |
| `0x4074–0x407B`, `0x40B0–0x40C6` | Z motor (cap/station?) | `MOTOR_Z_1_GEAR`, `_TABLEN`, `_RUN_LEN`, `_DIVIDEND`, `_CTRL` 0x40C2, status 0x40B3 |
| `0x40C0–0x40C1` | Motor control | `MOTOR_0_CTRL`, `MOTOR_1_CTRL` |
| `0x4108–0x4177` | HB control | `HB_HEAD_CTRL_0` 0x4108, `HB LINK` 0x410C, `HB_LED_CTRL` 0x4117, `HB_MIC_SIG_DIV` 0x4128 |
| `0x4208–0x420B` | HB control (second bank) | `HB Ctrl02…32` |

Multi-byte registers are written one byte at a time, low byte first (`…[7:0]` at N, `…[15:8]` at N+1).

### Operations (V1 `OptType`)

| Op | Meaning (inferred) |
|---|---|
| `RegWrite addr, v` | `reg[addr] = v` |
| `WriteOR addr, m` | `reg[addr] \|= m` |
| `WriteAnd addr, m` | `reg[addr] &= m` |
| `ReadAnd addr, m` | poll until `reg[addr] & m != 0` (a wait/handshake) |
| `InitEnd` | end of sequence marker |

Sequences (V1 `KeyName`): `InitMovement00` (56 ops), `InitMovement` (219), `InitDone` (38), `MHB_LED` (26), `InitEnd` (3). The vendor tool **downloads** these to the board (V4 says "DownLoad"). So motion calibration most likely lives **on the board**, and OpenDTF should not need to rewrite it.

**Still unknown:** how one register op is framed on USB (control vs bulk transfer, packet layout), and how raster data is sent. Only traffic captures can show that.

## 2. Motion parameters (V2)

`[PARAMS_MOMENT]`: X gear rate 1.8829, Y gear rate 285.8, max X move 1800, X speed 400 (250 when ready), Y speed 100 (28 when ready), X accel distance 60, machine type 2. `[PARAMS_CLEAR]` holds the cleaning-station moves (Moto0 = cap up/down positions 1550/3350/4000; carriage wipe/blow positions 55/118). `[PARAMS_CLEAR2]` holds cleaning step timings (300–8000, probably ms). The file carries a `CRC16`. **Do not send edited values to the board** until the checksum and the semantics are understood.

## 3. Print modes (V5)

| Field | Value |
|---|---|
| Ink set | **KCMYW** (W is "Special") |
| Media | `F1080-DTF` (F1080 = XP600 head family) |
| Modes shipped | `ML 720×1080`, `SML 720×1080`, `SML 720×1440`, `SML 720×2160`, all "4CW (Mirror)"; plus `ML-720x1440-4cw` (the user's tuned file) |
| DPI / passes / direction | `720,1440`; **8 passes**; **bidirectional** |
| Variable dot | `VSD 2`; drop weights **0 / 5 pl (0.667) / 7.5 pl (1.0)**, so **3 states = 2 bits per nozzle** |
| Screening | FM (error diffusion style), `DotMax 0.6` |
| Total ink limit | **180 %** |
| Linearization | Per channel (L*, ISO 20654 SCTV, ΔE), max ink volume 20→120 % |
| Colour | Output ICC "VISU CMYK+W 720×1440"; source reference ISO Coated v2 (ECI); Perceptual intent; black generation with start 20 % |
| Measured with | X-Rite i1 Pro 2 |

Inferred: Colorbox appears to be a rebrand of a commercial RIP. The job cache path `C:/Users/Public/PrintFactory/Work` from the manual and the `.pmm` format both point that way. This only affects the RIP side. OpenDTF builds its own color pipeline and its own profiles.

## 4. What this changes

- `opendtf-rip` halftoning defaults to **3 levels** (none / small / large) for this machine.
- The protocol crate gets a register-op model (`RegOp`) now. Only the USB framing remains open.
- Mode presets: 720×1080 and 720×1440 at 8 passes are the first targets.
