# Vendor colour profile package: structure notes

This file describes the **structure** of the vendor profile package
(`Colorbox Printer-F1080-DTF-ML-720x1440-4cw-*.pmm`). It contains no profile
data. The package is the user's own file and is read only at run time.
Nothing derived from it is committed to this repo.

## The `.pmm` container

A plain zip archive (deflate). Members:

| Member | What it is |
|---|---|
| `VISU CMYK+W - 720 x 1440.icc` | Printer output profile |
| `Perceptual > ISO Coated v2 (ECI).icc` | Device link (tuning / normalisation) |
| `PrinterCalibration.xml` | Linearisation, ink limits, RIP set-up, profile settings |
| `VISU Target.txt` | CGATS.17 characterisation measurements (CMYK → Lab + 36-band spectra, 380–730 nm, i1 Pro v2, M0) |

OpenDTF reads it with a small built-in zip reader (`opendtf_rip::color::unzip`):
stored or deflate members only, no ZIP64.

## Printer profile (`VISU CMYK+W …icc`)

* ICC v2.4, class `prtr` (output), colour space **CMYK** (4 channels), PCS **Lab**.
* **Not a 5-channel / 5CLR profile.** "CMYK+W" names the print mode: white is
  a separate coat, not a colorant in the profile.
* Tags: `desc`, `cprt`, `wtpt`, `bkpt`, `kTRC`, `A2B0/A2B1/A2B2`,
  `B2A0/B2A1/B2A2` (all `mft2` 16-bit LUTs; B2A grids 33 / 33 / 17, A2B grids
  13 / 13 / 11), `gamt`, plus private `Info` / `evts` text tags.
* Intents: perceptual (0), relative colorimetric (1), saturation (2).
  Absolute colorimetric is derived by LittleCMS from relative and `wtpt`.
* The profile describes the **linearised** printer: the characterisation
  target was printed through the calibration curves below. So the curves are
  applied *after* the ICC transform.

## Device link (`Perceptual > ISO Coated v2 (ECI).icc`)

* ICC v2.4, class `link`, CMYK → CMYK, one `A2B0` (`mft2`, grid 25), with `psid`
  / `pseq`.
* Role (from `PrinterCalibration.xml` → `Tunings/Tuning/Normalization` +
  `DeviceLink`): maps CMYK artwork in ISO Coated v2 (ECI) to the printer's
  CMYK, perceptual. That is the "source reference" in the vendor notes.
* Used by the **reference chain** (`ColorChain::Reference`, app: Conversion →
  "Via reference (like Colorbox)"): RGB → the user's CMYK reference profile
  (e.g. the ECI's `ISOcoated_v2_eci.icc`, chosen at run time, never bundled)
  with the chosen variant → this link → printer CMYK → calibration. One lcms
  multi-profile transform `[source, reference, link]`, cached. The link is
  applied only when its `Normalization` name matches the reference's
  description or file name; otherwise (or without a link) the chain is
  `[source, reference, reference, printer]` through the PCS, and the UI and
  `opendtf color-check` say so. The default (`Direct`) is unchanged: source
  RGB profile → printer profile.

## `PrinterCalibration.xml` schema

```
PrinterCalibration
├─ GUID, Creator@Version@Device, ProfileGroup, Media@Type, Mode,
│  Photospectrometer@Condition, Times/{Creation,Modification}
├─ RIPSetup
│  ├─ DriverSettings/{InkSet "KCMYW", DPI, Passes, VSD, BiDi}
│  ├─ PrintMode/{X, Y, Render}, InkType
│  └─ InkSet/Ink@Name@Type (×5: Black Cyan Magenta Yellow = Process, White = Special)
│       ├─ Color@CIELab_L@CIELab_a@CIELab_b   (nominal ink colour)
│       ├─ ScreenType@DotMax                   (FM screening, dot cap)
│       └─ DotSizes/Weight[@pl]                (none / small / large drop weights)
├─ Linearization@Version
│  ├─ Settings/{TACVersion, TotalInkLimit, BacksidePrint}
│  ├─ ColorSet/Color@Name (×5)
│  │   ├─ Settings/{LinearizeBy, MixType, Target@Lab, MaxInkVolumeStart,
│  │   │            MaxInkVolumeEnd, TargetCurve/Node@X@Y@Corner}
│  │   └─ InkSet/Ink@Name
│  │        ├─ Clip                              (max ink, %)
│  │        ├─ Measurements/Spectrum@Value/Value@nm  (ramp measurements)
│  │        └─ ResultCurve/Node@X@Y@Corner       (the linearisation curve)
│  └─ CoatSet/Ink@Method                         (White, "Shape")
├─ CharacterizationTarget, GamutVolume, Smoothing,
│  SpotBlackStart, SpotBlackMax, SpotStepGradation
├─ Tunings/Tuning@ID@Modification/{Normalization@MD5@Space, DeviceLink}
├─ Profiles/Profile@Name (×6: Visual Match, Visual Match Plus, EcoSave,
│   Perceptual, Colorimetric, Proofing)
│   ├─ Engine, PrinterICC
│   └─ Settings/{ProfileSize, InkType, BlackStart, BlackMaximum, BlackWidth,
│               BlackGeneration, InkLimit, Intent, DeviceLinkType, EcoSave@Accuracy}
└─ SideData/File@Type
```

### What OpenDTF uses

| Element | Use |
|---|---|
| `Linearization/ColorSet/Color/InkSet/Ink/ResultCurve/Node@X@Y` | Per-ink curve, device value (0–1) → ink (0–1). The CMYK curves have about 50 nodes, White has 2. Evaluated piecewise-linearly (`Corner` is ignored; the nodes are dense). |
| `…/Ink/Clip` | Per-ink maximum (% → fraction). |
| `Linearization/Settings/TotalInkLimit` | Total ink limit in % of one solid ink, applied to the **raw** (post-curve) K+C+M+Y sum by proportional scaling. Checked against the package: after the curves, the perceptual, relative and saturation B2A tables stay well under it (about 110–140 %). Only absolute colorimetric goes over it and gets clamped. Before the curves, the profile output reaches 220–300 %, so the limit is not meant for linearised values. |
| `Media`, `Mode` | Shown in the UI. |
| `Profiles/Profile/PrinterICC`, `Tunings/Tuning/DeviceLink` | Locate the members. |
| `SpotBlackStart` | Informational (black generation is inside the ICC B2A tables). |

Not used: `TargetCurve` (the curve the linearisation aimed for, not the
result), `MaxInkVolumeStart/End` (the ramp range used while calibrating), the
spectra, `Profiles/*/Settings` (how the ICC was built: already baked in),
`RIPSetup` (our job builder has its own mode settings; `DotMax 0.6` matches
the job's dot cap).

## White

The profile has no W channel, so white comes from OpenDTF's underbase logic
(alpha / luma: choke, dark-shirt reduction, fill-all, Normal/Double), exactly
as without a profile. The package's White `ResultCurve` (an identity in this
package) is applied to the white plane when calibration is on.

## Calibration direction (audited)

`ResultCurve` maps the **wanted (linearized) tone → raw ink**. Checked against
the package's own ramp measurements (`Measurements/Spectrum`, raw ink 0–100 %
in 31 steps): converting each spectrum to Lab and taking the tone as the Lab
distance from paper over paper-to-solid, the raw ink needed for a tone `t`
matches `ResultCurve(t)` (black within 0.01 everywhere; C/M/Y follow the same
convex shape; their method is ISO 20654 SCTV, not Lab distance). The ink
saturates early (about 95 % of the solid's tone at 50 % raw ink), so the
curves are strongly convex (50 % → about 16–22 % ink). OpenDTF applies them
in that direction, once, then the clip, then the total ink limit. Not
inverted, not doubled.

Consequence: with the profile, raw ink is much lower than with the built-in
conversion (pure red: about 80 % total vs 180 %; mid gray 30 % vs 90 %), and
the job's dot cap (`DotMax`, 0.6 by default) and ink volume still multiply
on top. The curves assume the raw ink scale the ramp was printed with in
the vendor RIP; if OpenDTF's raw 100 % lays down less ink than that, profile
prints come out light. `opendtf color-check` prints both sides.

## Order in the job

```
RGB → [source ICC → printer ICC, intent, BPC] → device CMYK (16-bit)
    → ResultCurve + Clip per ink  [toggle: calibration]
    → TotalInkLimit on the sum     [toggle: ink limit]
    → job dot cap × ink volume → halftone
```
