# Hardware Notes

Public facts only. Mark anything unverified as **(verify)**.

## Printer
- Lancelot M1630 Pro DTF, single printhead configuration.

## Printhead: Epson XP600 (DX11)
- 6 nozzle rows × 180 nozzles = 1080 nozzles **(verify against Epson datasheet)**
- 180 npi per row
- Variable droplet size (piezo, multi-level) **(verify the levels the board exposes)**
- Typical DTF channel use: C, M, Y, K, W, W **(verify the physical mapping on this machine)**

## Control board
- USB bridge: Cypress (Infineon) EZ-USB, VID `0x04B4`, Windows driver `cyusb3` 1.2.3.20
- FX3 = USB 3.0 SuperSpeed (`cyusb3` covers FX2 and FX3) **(verify the speed with `opendtf probe`)**

## Host access
- **macOS:** `nusb` uses IOKit directly. No kext, no driver install. Claiming an interface works as long as no other driver holds it.
- **Linux:** `nusb` uses usbfs. `packaging/linux/70-opendtf.rules` (installed by the .deb, or by `install.sh` from the tarball) grants the logged-in user access through the `uaccess` tag; see `packaging/README.md`.
- **macOS:** nothing to install: the app isn't sandboxed, and IOKit USB access needs no entitlement or permission prompt for a vendor-class device.
