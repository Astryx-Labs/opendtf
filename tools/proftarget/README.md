# OpenDTF profiling target

Two 8 × 10 in pages at 360 ppi, our own content, for fitting a printer's color conversion from its own prints.

A color conversion fitted from these prints is only valid for the ink and paper they were printed with. The ET-2800 profile's `[color]` set ("Sublimation ink (Hiipoo)") was fitted from prints in Hiipoo sublimation ink on plain paper (both OpenDTF's and Epson's driver), so it isn't valid for other inks.

- **Page A, sRGB** (`target-a.png`): a 7 × 7 × 7 sRGB grid, a 21-step gray ramp, skin tones and memory colors. Each patch is on the page twice, the second copy in reverse order. Print it through the other driver (the look to match) at 100 %, with no scaling and the driver's default color settings.
- **Page B, ink** (`target-b.prn`, for an `epson-escp` printer): raw ink tones, with the color conversion off and the profile's tone curves on. It holds C, M and Y at 6 levels each, a K ramp, K over solids, and single-ink and two-ink ramps, each twice. OpenDTF prints it.

Both pages have solid fiducials in the corners (the top-left one doubled to show orientation), row and column numbers, and the same 27 × 33 grid of 5.9 mm patches. `patches.json` lists every patch: its page, grid cell, rectangle in page pixels and value.

    cargo run --release -p opendtf-rip --example proftarget -- <out dir> [raw]

With `raw`, page B becomes **B2**: the profile's curves are off, so the inks print across their full range, and C, M and Y sit at 7 levels spaced for strong inks (0, 5, 12, 25, 45, 70, 100 %), and patches over 240 % total ink are left out. B2 is what a 3D conversion is fitted from.
