# OpenDTF capture helper

`opendtf-capture.ps1` records what a printer's own software sends to the printer over USB, with a timestamp for each step you mark, and saves it all in one zip on your Desktop. The OpenDTF team uses that to write a [printer profile](../../docs/PRINTER-PROFILES.md) for your printer.

> **Submitting new printers opens soon.** You can already make a capture, but keep the zip for now: opendtf.dev will say how to send it privately.

## Before you start

- **Read the privacy notes.** While it records, everything on the printer's USB connection is captured: the data of whatever is printed (**print a test pattern, never customer artwork**), the names and sometimes serial numbers of other USB devices on the same connection, and keystrokes if a keyboard shares it (don't type passwords while it records). The helper records only the printer when it can find it, which keeps other devices out, plus anything newly plugged into that connection while it records (so the printer is still caught after it restarts): don't plug in phones, drives or other devices until you press **D** for Done. If no print data arrives that way, the helper says so and offers **W** to record the whole USB connection instead; keystrokes of a keyboard on that connection are then recorded too.
- **Nothing is uploaded.** The zip stays on your computer. Only ever share it **privately** with the OpenDTF team (once submissions open), never on a public GitHub issue.
- **Install USBPcap** (free) from [desowin.org/usbpcap](https://desowin.org/usbpcap/) and **restart Windows**: it only works after a restart.
- Plug the printer in and switch it on. Close OpenDTF; the printer should use its own software's driver.

## Run it

In **PowerShell** on the Windows PC that drives the printer:

```powershell
irm https://github.com/Astryx-Labs/opendtf/raw/main/tools/capture/opendtf-capture.ps1 | iex
```

Or download `opendtf-capture.ps1` and run `powershell -ExecutionPolicy Bypass -File opendtf-capture.ps1`.

It asks for administrator rights (recording USB needs them), then:
1. shows the privacy notes and asks you to agree;
2. finds the printer by its USB ID (`-Vid 04B4` by default; use `-Vid` and `-ProductId` for another printer) and the USB hub it's on, or lets you pick it from a list;
3. asks which software drives the printer and its print settings;
4. starts recording (a small USBPcap window opens minimized: leave it alone);
5. shows the steps to mark: press the number **just before** you do that step in the printer's software, then wait until the printer is quiet;
   it also shows how much print data has arrived, and warns if a step brings none (press **W** then, and do the step again);
6. **D** stops recording and saves `OpenDTF-capture-<printer>-<date>.zip` on your Desktop.

Ctrl+C at any time also stops the recording and saves what was recorded.

## What's in the zip

| File | What it holds |
|---|---|
| `capture.pcap` | The USB recording (USBPcap format, readable with Wireshark); after **W**, `capture-2.pcap` too |
| `markers.txt` | The time of each step you marked |
| `notes.txt` | The software, its settings, and your notes |
| `system.txt` | Windows, PowerShell and USBPcap versions; the printer's name, USB ID and driver; what was recorded and how much print data; the names of the other devices on that USB hub |

Nothing else from the computer goes in.

## Options

| Option | Use |
|---|---|
| `-Vid 04B4` | The printer's USB vendor ID (default `04B4`, the M1630's board) |
| `-ProductId 00F1` | Its product ID, if several devices share the vendor ID |
| `-Interface \\.\USBPcap2` | Use this USBPcap hub instead of finding it |
| `-Address 40` | With `-Interface`: the printer's USB address on that hub |
| `-OutDir <folder>` | Save the zip somewhere other than the Desktop |
| `-SelfTest` | Check the script's parsing code and exit (needs no USBPcap) |
