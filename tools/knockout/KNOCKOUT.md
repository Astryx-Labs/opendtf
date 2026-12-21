# Garment knockouts and live halftones

What OpenDTF does to let the shirt show through the print, how, and why the defaults are what they are.
Code: `crates/opendtf-rip/src/knockout.rs` (the knockout), `crates/opendtf-rip/src/art_halftone.rs` (the
artistic halftone), the Halftone tool in the app.

## 1. Why

A DTF print is a film of ink on a solid white underbase. On a dark shirt, the parts of a design that are
already the shirt's color (black backgrounds, deep shadows) are printed anyway: ink and white the garment
doesn't need, and a heavier, stiffer, less breathable transfer. Removing them ("knocking them out") lets the
shirt itself provide that color. The edge between kept and removed areas has to fade, but DTF can't print
partial transparency: a semi-transparent pixel prints as thin ink over full white, a speckled halo. So the
fade is made of halftone dots: every pixel is either printed solid or left clear.

This is the standard DTF/DTG halftone workflow in Photoshop, as taught by commercial action sets such as
ActionSeps DTX: a mask from the difference between the art and the shirt color, adjusted with Levels,
converted to a 1-bit bitmap (halftone or diffusion dither) and applied to the art, with the white base taken
from the result and choked by a pixel. OpenDTF implements the technique itself, as one non-destructive
setting per item; nothing from those products is used.

## 2. The knockout

For each pixel of the edited artwork (after every other edit):

1. **Difference to the garment.** `d = alpha × rms(|r − R|, |g − G|, |b − B|) / 255`, where `RGB` is the
   shirt color. That is the pixel composited over the shirt and compared with it (a "difference" blend),
   reduced to one number. On grays it equals the brightness difference (what a grayscale difference gives,
   as in the Photoshop workflow); unlike brightness alone it also keeps colors that differ from the shirt in
   hue but not in lightness (blue art on a red shirt).
2. **Range.** `d ≤ start`: knocked out; `d ≥ end`: kept solid; linear in between (the Levels step).
3. **Screen.** The keep amount becomes solid or clear pixels:
   * **Dots / Lines / Grid:** an amplitude-modulated screen at `lpi` cells per inch and an angle, with the
     shapes of the artistic halftone (each shape's area in its cell equals the keep amount);
   * **FM:** Floyd–Steinberg error diffusion (fine, scattered dots).
4. Kept pixels keep their color and become fully opaque; the rest become fully transparent. The white
   underbase is made from alpha, so it follows the dots, and the sheet's choke applies as usual (the
   Photoshop workflow's "choke 1 pixel" step).

Black, white and any other shirt color are the same calculation (black and white are presets; any color can
be picked on the artwork with the eyedropper).

**The panel** (Halftone tool → Knockout, `crates/opendtf-app/src/knockout_ui.rs` and `view_knockout.rs`) is a
short flow: **Design** (click a design on the sheet) → **Shirt** (Black, White or Color…; Color arms the
eyedropper on the sheet, Esc stops it, with a hex field, the color picker and recent shirt colors) → **Tune**.
The shirt is a draft until "Next: Tune" turns the knockout on (one undo step); a design that already has a
knockout opens on Tune. Tune has:

* **Presets** for the two thresholds: Subtle 5 % / 25 %, Balanced 10 % / 40 % (the default), Strong
  20 % / 60 %. Changing a threshold by hand deselects the preset.
* **The ramp**: the design's own colors on the 0–100 % difference scale, from the shirt color (left) to its
  farthest color (right), each step the average of the design's colors at that difference (colorful pixels
  weigh more), from a ≤ 480 px copy of the edited artwork, cached per item, edits and shirt. The left handle
  is the start ("Shirt shows", hatched), the right one the end ("Solid from"); between them the fade is
  dotted. The values can also be typed.
* **Highlight on the sheet** (on by default): the selected design's dropped areas in pink on the canvas,
  stronger where more drops. A view-only overlay element: it never touches the item, its image or the job.
* **Fade pattern** (Dots, Lines, Grid, FM), frequency and angle; **Preview on shirt** (the garment preview
  in this shirt color, or back to film) and **Remove** (undoable). A double-click on a setting's name,
  slider or ramp handle puts just that setting back to its default.

| Default | Value | Why |
|---|---|---|
| Shirt | black | the most common case for DTF knockouts |
| Knock out / Keep solid | 10 % / 40 % | removes near-shirt colors completely and fades shadows, keeps midtones and highlights solid |
| Screen | round dots, 35 lpi, 22.5° | every dot spans several printer pixels and holds powder (DTF practice is 25–45 lpi); off-axis so rows don't line up with print passes or the knit |

The screen is sized for the edited artwork's resolution (`Item::edit_dpi`), so a 35 lpi screen is 35 lpi on
the garment. Low-resolution art gives coarse dots; upscale it first (Upscale in the item panel).

## 3. Live halftone

The artistic halftone (the whole design as a dot screen) is now a live, non-destructive setting like the
other edits: a switch turns it on or off (undoable), and pattern, frequency, angle and "knock out" change the
selected item while you drag (on the display proxy, with the same dots per inch as the full-resolution
result via `edit::proxy_factor`; full resolution on release or after a pause; one undo step per drag).
The editing tool bar's **Reset halftone** removes the halftone and the knockout together (one undo step; the
design's other edits stay), and its change count reads "Halftone on", "Knockout on" or "Halftone and
knockout". **Before / Split / After** in the tool bar show the design without the halftone and knockout (the
display proxy with the other edits, made off the UI thread and cached): a view only, never printed or saved.

**Dots from dark or light areas.** By default a cell's dot grows with the art's darkness (right for white
and light shirts: the shirt is the light). For a dark shirt with Knock out, choose **Dots from: Light
areas**: the dot grows with lightness, so highlights print as big dots and the shadows drop out into the
shirt, instead of printing dark ink the shirt already provides.

The choice follows the shirt automatically: the item's knockout garment if it has one, else the
previewed garment. On a dark shirt (CIE L* below 50) the dots come from the light areas; on a light one,
from the dark areas. A new halftone starts that way too. Picking Dots from by hand pins the item's choice
(saved in the project as `dots_pinned`); it then stays put when the shirt changes, until the halftone is
switched off and on again. The tooltip ends in "· auto" while the choice is still automatic.

## 4. Garment preview

Preview → **On garment** (black, white, heather gray, navy, red; or the knockout's picked color via
"Preview on shirt" in the Knockout panel) shows the whole sheet as the shirt, on the canvas and in the Preview panel's Image
view: the sheet itself takes the shirt color and every design composites over it, so knocked-out areas and
the gaps between halftone dots show the shirt. It is saved with the sheet settings and changes nothing that
prints. The Knockout panel's Color… step starts from the previewed shirt color when it isn't black or white.

The Print view's composite is a soft proof on the same shirt: thin white shows the shirt through, and ink
without white mixes with it. A render keeps each item's ink coverage per preview cell (after dot gain) and,
with a printer profile, its proof colors (`render::ProofCells`), so a garment change only re-composites
(`render::composite`), off the UI thread, after 200 ms without another change (a quick run through the
swatches makes only the last one). Each item keeps its last four garment proofs, so switching back is
instant; until a new proof is ready, the previous one stays on screen. Film shows the film look, as
before. Every item gets a proof, since the navigator shows the whole sheet.

## 4b. Halftoned white underbase

A per-sheet option in the White section (`Print::white_screen`, saved with projects and presets):
under solid color only `coverage` of the area gets white, as a screen of full-white dots, so large designs
are lighter and softer and use less white. It runs on the device-grid white plane after its mode, choke,
spread and calibration (`underbase::screen_white`, called from `job::build_job`), so the print job, the
Preview panel's W and Print views and the ink and cost estimates all see the same white. CMYK is untouched.

* **Physical screen on a non-square grid.** The printer's grid is 720 × 1440 dpi; positions are converted
  to inches before the screen (frequency in lines per inch on the film, angle on the film), so dots are round
  on the film even though a dot spans twice as many rows as columns.
* **Dots are full white.** Where the screen is on the pixel gets full white (large drops); elsewhere none.
  Partial white (gradient modes, under darks) gets proportionally fewer dots.
* **Solid rim.** A band of `solid_edge_px` (720 dpi pixels, like the inflation; an ellipse in device pixels,
  round on film) along the white's edge stays solid, so outlines stay crisp.
* **Off is unchanged.** With the option off the job is byte-identical to before (locked job hashes).

| Default | Value | Why |
|---|---|---|
| Coverage | 70 % | a clearly lighter, softer print that still keeps colors bright on dark shirts |
| Screen | round dots, 45 lpi, 22.5° | finer than the knockout screen: under color the dots should read as a lighter base, not a pattern |
| Solid edge | 6 px at 720 dpi (≈ 0.2 mm) | enough to keep outlines and small text crisp |

## 5. Performance

Release build, Apple M-series: the knockout takes about 16 ms on a 1600 × 1067 display proxy (both screens)
and 90 ms (dots) / 165 ms (FM) on a 6000 × 4000 image. Live dragging runs on the proxy only.

## 6. Not yet

* A separate "white knockout" of white areas on light shirts beyond the white-shirt preset. Per-ink
  knockouts are not planned: a whole-design knockout (as in common garment separation tools) is the
  standard workflow, and the halftoned underbase (4b) covers the white-only case.
