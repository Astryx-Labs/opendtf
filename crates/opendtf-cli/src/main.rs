use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use opendtf_capture::{Direction, Transfer, TransferType};
use opendtf_rip::{halftone, separation, underbase};

#[derive(Parser)]
#[command(
    name = "opendtf",
    version = opendtf_protocol::version::long_str(),
    about = "OpenDTF: driver and RIP for the M1630 Pro DTF printer"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List USB devices of a vendor (default Cypress 04b4) with interfaces and endpoints. Read-only.
    Probe {
        #[arg(long, default_value = "04b4", value_parser = parse_hex16)]
        vid: u16,
    },
    /// Protocol research on USB captures (USBPcap / usbmon, pcap or pcapng).
    Capture {
        #[command(subcommand)]
        cmd: CaptureCmd,
    },
    /// Show a vendor board-init script (e.g. "M1630PRO-V1-Firmware setting.cfg") as register ops. Read-only.
    BoardScript {
        file: PathBuf,
        /// Only show this sequence (e.g. InitMovement).
        #[arg(long)]
        sequence: Option<String>,
    },
    /// Inspect a layer-A job file (the RIP's output to TCP :9100): header, ink stats, previews.
    Job {
        file: PathBuf,
        /// Write one downsampled density preview PNG per channel here.
        #[arg(long)]
        previews: Option<PathBuf>,
    },
    /// Build a layer-A job file (vendor :9100 format) from an image.
    MakeJob {
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Printed width in millimetres (height follows the aspect ratio).
        #[arg(long)]
        width_mm: f32,
        #[arg(long)]
        no_mirror: bool,
        /// Max dot coverage per CMYK channel (vendor DotMax 0.6).
        #[arg(long, default_value_t = 0.6)]
        dot_max: f32,
        /// White choke in device pixels (vendor uses 0).
        #[arg(long, default_value_t = 0)]
        choke: usize,
    },
    /// Build a synthetic layer-A job from explicit dots, for protocol experiments.
    TestJob {
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        width: u32,
        #[arg(long)]
        rows: u32,
        /// Dot as CH,X,Y[,V] (CH = K|C|M|Y|W, V = wire value 2 or 3, default 2). Repeatable.
        #[arg(long = "dot")]
        dots: Vec<String>,
        /// Horizontal line as CH,Y[,V] across the full width. Repeatable.
        #[arg(long = "hline")]
        hlines: Vec<String>,
        /// Vertical line as CH,X[,V] down the full height. Repeatable.
        #[arg(long = "vline")]
        vlines: Vec<String>,
    },
    /// Run the board start-up sequence, replayed from YOUR OWN capture of the vendor
    /// driver starting (e.g. capture 005). Dry run unless --i-am-at-the-printer.
    /// THIS MOVES THE PRINTER (carriage homing, capping station).
    Init {
        /// USBPcap capture that includes the vendor driver starting. Without
        /// one, the built-in start-up OpenDTF generates itself is used.
        #[arg(long)]
        capture: Option<PathBuf>,
        /// USB device address of the printer in the capture.
        #[arg(long, default_value_t = 4)]
        device: u16,
        /// Window start, seconds after the first register command in the capture.
        #[arg(long, default_value_t = 0.0)]
        from: f64,
        /// Window end, seconds after the first register command (capture 005: 10.42, before
        /// the vendor's flash bookkeeping).
        #[arg(long, default_value_t = 10.42)]
        to: f64,
        /// Also replay the vendor control (authentication) exchanges.
        #[arg(long)]
        with_auth: bool,
        /// Extract the script and save it (no USB, nothing moves) instead of
        /// running it. Without a path: the app's script location
        /// (~/Library/Application Support/OpenDTF/startup-script.bin on macOS).
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        save_script: Option<PathBuf>,
        /// Fast built-in start-up: pack each head waveform byte's
        /// write, address and read-back into one transfer, K bytes per
        /// transfer (default 1). Every byte is still read back and compared.
        #[arg(long, value_name = "K", num_args = 0..=1, default_missing_value = "1")]
        fast: Option<usize>,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Read the carriage position over USB (read-only; nothing moves).
    Position,
    /// Move the carriage by a small number of position counts, planned from the LIVE
    /// position and refused outside the safe range. Dry run unless --i-am-at-the-printer.
    MoveX {
        /// Counts to move: positive = away from home, negative = toward home.
        #[arg(long, allow_hyphen_values = true)]
        by: i32,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Feed the film forward in moves of at most 5 mm, each confirmed busy
    /// -> idle. --reverse pulls it back instead, as one media feed of at
    /// most 60 mm (40A1=0x18, CAPTURE009 §3.2), only with the carriage at
    /// home; refused above 60 mm. Dry run (simulated board, no USB) unless
    /// --i-am-at-the-printer.
    Feed {
        #[arg(long)]
        mm: f64,
        /// Pull the film back (at most 60 mm).
        #[arg(long)]
        reverse: bool,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Cut the film (automatic cutter, CAPTURE009 §3): from home, feed
    /// 100 mm, cutter on, carriage across (≤ 12 000 counts), cutter off,
    /// home, pull back 60 mm, cap. Dry run (simulated board, no USB) unless
    /// --i-am-at-the-printer.
    Cut {
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Nudge the carriage by --mm (positive = away from home, negative =
    /// toward home), at most 100 mm, clamped to the calibrated travel; the cap
    /// tray goes down first. --home-and-cap brings it home and caps instead.
    /// Dry run (simulated board, no USB) unless --i-am-at-the-printer.
    Jog {
        #[arg(
            long,
            allow_hyphen_values = true,
            required_unless_present = "home_and_cap"
        )]
        mm: Option<f64>,
        /// Carriage home, park, cap (after jogging).
        #[arg(long, conflicts_with = "mm")]
        home_and_cap: bool,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Print one pass of a solid test block from our own data. Dry run unless --i-am-at-the-printer.
    PrintBlock {
        /// Block width in mm (0.5 in tall; 90 nozzles at 1/180 in).
        #[arg(long, default_value_t = 12.7)]
        width_mm: f64,
        /// Ink: k, c, m or y.
        #[arg(long, default_value = "k")]
        ink: String,
        /// Pattern: block (solid, large drops) or staircase (4 dashes, small drops).
        #[arg(long, default_value = "block")]
        pattern: String,
        /// Write the pass buffer here (for checking with tools/raster_model.py).
        #[arg(long)]
        save_buffer: Option<std::path::PathBuf>,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Print a solid test square with the full 8-pass weave. Dry run unless --i-am-at-the-printer.
    PrintWeave {
        /// Pattern: square (one ink) or colors (K C M Y patches, then the same over white, plus white alone).
        #[arg(long, default_value = "square")]
        pattern: String,
        /// Square size in mm.
        #[arg(long, default_value_t = 12.7)]
        size_mm: f64,
        /// Ink: k, c, m or y.
        #[arg(long, default_value = "k")]
        ink: String,
        /// Drop size: small or large.
        #[arg(long, default_value = "small")]
        drop: String,
        /// Print start margin from the home end, mm (Colorbox default 105).
        #[arg(long, default_value_t = 105.0)]
        margin_mm: f64,
        /// Move the white layer up by this many 1/1440-in rows (printer calibration).
        #[arg(long, default_value_t = opendtf_protocol::job::DEFAULT_WHITE_SHIFT_ROWS)]
        white_shift: u32,
        /// White ink volume: normal, or double (every white pixel twice per
        /// white head row; finer weave, about 2.5x the passes).
        #[arg(long, default_value = "normal")]
        white_volume: opendtf_protocol::weave::WhiteVolume,
        /// Feather (weave step): standard (Colorbox 70, 40-row step) or
        /// fine (Colorbox 100, 16-row step, about 2.5x the passes). Double
        /// white always uses the fine step.
        #[arg(long, default_value = "standard")]
        feather: opendtf_protocol::weave::WeaveStep,
        /// Print direction: bi (both ways) or uni (every pass away from
        /// home, with a return move between passes; about 1.75x the time).
        #[arg(long, default_value = "bi")]
        direction: opendtf_protocol::weave::PrintDirection,
        /// Run the automatic cutter after the last pass.
        #[arg(long)]
        cut: bool,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Final capping step (vendor job end): motor released + seek 3350. Only at home.
    Cap {
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Travel test: move the carriage to an absolute position at slow speed
    /// (hard ceiling = TRAVEL_CEILING, 13 900 counts). Dry run unless --i-am-at-the-printer.
    MoveTo {
        #[arg(long)]
        target: i32,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Calibrate the carriage travel: step the carriage out from its current
    /// position (or from --from, at most 13 000) in --step increments to --to,
    /// reading 0x400F after every step and stopping at the first sign of the
    /// far-end sensor; then home, park, cap, and save
    /// max_travel = last clear position - 30 (never above 13 900) to the
    /// printer profile. Hitting the sensor latches the printer until a power
    /// cycle. Dry run (simulated, no USB) unless --i-am-at-the-printer.
    TravelTest {
        /// Furthest position to try (at most 13 930).
        #[arg(long)]
        to: i32,
        #[arg(long, default_value_t = opendtf_usb::travel::DEFAULT_STEP)]
        step: i32,
        /// Go here first in one move (at most 13 000, the travel proven safe).
        #[arg(long)]
        from: Option<i32>,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Find where the far-end sensor trips: from 13 900 in 5-count steps,
    /// never past 14 000; saves nothing, then tries home and cap. Dry run on
    /// the simulated carriage unless --i-am-at-the-printer.
    EndProbe {
        /// One move here first (10 000..=14 000, the distance cleared).
        #[arg(long, default_value_t = opendtf_usb::travel::PROBE_FROM)]
        from: i32,
        /// Furthest position to try (at most 14 600).
        #[arg(long, default_value_t = opendtf_usb::travel::PROBE_MAX)]
        to: i32,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Print a nozzle check (all 180 nozzles of every ink row). Dry run unless --i-am-at-the-printer.
    NozzleCheck {
        /// Write the pass buffer here (for checking with tools/raster_model.py).
        #[arg(long)]
        save_buffer: Option<std::path::PathBuf>,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Head cleaning (vendor-equivalent, computed: pump 18.3 s, wipe, ≈ 37 s,
    /// ends capped). Dry run on the simulated printer unless --i-am-at-the-printer.
    Clean {
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Load ink: 5 s pump through the cap (≈ 6 s, nothing moves unless the head
    /// must be capped first). Dry run unless --i-am-at-the-printer.
    LoadInk {
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Tray test, NO pump: raise the cap tray to 1900 or 2000 from its sensor
    /// with the carriage at home, hold 5 s (look at the cap), lower, cap.
    /// Dry run unless --i-am-at-the-printer.
    TrayTest {
        #[arg(long)]
        height: u32,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// White-ink circulation: switch the idle-motor mode off and back on with
    /// the vendor's values (as around a clean), so the firmware starts a run.
    /// No pump, no moves. Dry run unless --i-am-at-the-printer.
    WhiteLoop {
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Set the white-ink stir and circulation timing (intervals in minutes,
    /// run times in seconds; defaults are the vendor's: stir 60 s every
    /// 30 min, circulate 60 s every 1438 min). No pump, no moves. Dry run
    /// unless --i-am-at-the-printer.
    WhiteTiming {
        #[arg(long, default_value_t = 30)]
        stir_every_min: u16,
        #[arg(long, default_value_t = 60)]
        stir_for_s: u16,
        #[arg(long, default_value_t = 1438)]
        circulate_every_min: u16,
        #[arg(long, default_value_t = 60)]
        circulate_for_s: u16,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Park the carriage from near home (16..200 counts) to 0 at very slow speed.
    Park {
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Write the printer's front-panel display (nothing moves).
    Display {
        /// Up to four lines; default is the ready screen.
        lines: Vec<String>,
        /// Keep the panel alive (it falls back to "Offline Mode" when the host
        /// stops refreshing): seconds, or no value = until Ctrl-C.
        #[arg(long, num_args = 0..=1, default_missing_value = "0")]
        hold: Option<u64>,
    },
    /// Watch the front-panel keys and the Film Cutting Switch (CAPTURE010
    /// §7): keeps the panel showing a key-test screen, polls 400D 4008 4A0D
    /// 40B3 (plus any registers given) and prints every change, each key
    /// decoded by name and the cut switch bits (4A0D bit 5, 40B3 bit 4).
    /// Without --ack no register is ever written (read-only; the panel
    /// frames only). Nothing moves: the firmware acts on no key.
    WatchKeys {
        /// How long to watch, in seconds.
        #[arg(long, default_value_t = 120)]
        seconds: u64,
        /// Poll interval, milliseconds (a short tap of the cut switch
        /// lasts less than 100 ms: keep this at 30–50).
        #[arg(long, default_value_t = 30)]
        every_ms: u64,
        /// Acknowledge a pending key as the vendor does (4008=15, then
        /// 4008=11): the one non-motion register write of CAPTURE010 §7
        /// step B. Touches no motor, pump or cutter register.
        #[arg(long)]
        ack: bool,
        /// More registers to poll (hex), e.g. 400f 4a0c.
        #[arg(value_parser = parse_hex16)]
        addrs: Vec<u16>,
    },
    /// Print an image (or a ruler square) through the computer's own printer
    /// driver, at 100%: any printer on this computer. Without --send it's
    /// a dry run: it writes the PDF and says what it would send.
    PrintSystem {
        /// The image (PNG, JPEG, TIFF, …). Leave out with --ruler.
        file: Option<PathBuf>,
        /// Print a ruler square this many mm on a side instead (100 checks
        /// 100%: measure it).
        #[arg(long)]
        ruler: Option<f32>,
        /// The image's printed width, e.g. 4in or 100mm (default: its pixels
        /// at 300 ppi).
        #[arg(long)]
        width: Option<String>,
        /// A system profile id (see `opendtf profile list`).
        #[arg(long, default_value = "system-printer")]
        profile: String,
        /// Paper: letter, legal, tabloid, 13x19, a4, a3, a3plus, or WxHin / WxHmm.
        #[arg(long)]
        paper: Option<String>,
        /// Margin on each side, inches.
        #[arg(long)]
        margin: Option<f32>,
        /// 300, 600 or 720.
        #[arg(long)]
        dpi: Option<u32>,
        /// Mirror the page (sublimation and other transfer paper).
        #[arg(long)]
        mirror: bool,
        /// Don't mirror, whatever the profile says.
        #[arg(long)]
        no_mirror: bool,
        /// An RGB output ICC profile (the printer and ink's).
        #[arg(long)]
        icc: Option<PathBuf>,
        /// perceptual or relative.
        #[arg(long, default_value = "perceptual")]
        intent: String,
        /// Split content bigger than the page across pages.
        #[arg(long)]
        tile: bool,
        #[arg(long, default_value_t = 1)]
        copies: u32,
        /// The printer's name (default: the computer's default printer).
        #[arg(long)]
        printer: Option<String>,
        /// List the computer's printers and stop.
        #[arg(long)]
        list: bool,
        /// Where the PDF goes.
        #[arg(long, default_value = ".")]
        out: PathBuf,
        /// Really print. Without it nothing is sent.
        #[arg(long)]
        send: bool,
        /// Windows: have the driver print into this file instead of paper.
        #[arg(long)]
        to_file: Option<PathBuf>,
    },
    /// Printer profiles: check a profile file, or list the built-in ones. Read-only.
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    /// Read board registers directly over USB (read-only; nothing moves).
    RegRead {
        /// Register addresses in hex, e.g. 4008 400f 400d
        #[arg(required = true, value_parser = parse_hex16)]
        addrs: Vec<u16>,
    },
    /// Send a job file to the vendor driver app (or a sink) over TCP. THIS PRINTS if the driver is connected.
    SendJob {
        file: PathBuf,
        /// host:port, e.g. 192.168.1.50:9100
        #[arg(long)]
        to: String,
        /// Required to actually send.
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
    /// Separate a PNG into CMYK + white underbase and write halftone previews.
    Rip {
        input: PathBuf,
        #[arg(long, default_value = "rip-out")]
        out: PathBuf,
        #[arg(long, default_value_t = 2)]
        choke: usize,
        #[arg(long, default_value_t = 0.6)]
        gcr: f32,
        #[arg(long, default_value_t = 280)]
        ink_limit: u32,
        /// Drop-size levels including "no drop". 3 = none / 5 pl / 7.5 pl (M1630 VSD2 mode); 2 = binary.
        #[arg(long, default_value_t = 3)]
        levels: u8,
    },
    /// Print the K C M Y ink fractions of fixed sRGB swatches through a printer
    /// profile, per color chain, to compare chains numerically. Read-only.
    ColorCheck {
        /// Printer profile package (.pmm) or CMYK output profile (.icc).
        #[arg(long)]
        pmm: PathBuf,
        /// CMYK reference profile (e.g. ISOcoated_v2_eci.icc) for the reference chain.
        #[arg(long = "ref")]
        reference: Option<PathBuf>,
        /// direct, reference or both (default: both when --ref is given, else direct).
        #[arg(long)]
        chain: Option<String>,
        /// Intent of the direct chain: perceptual, relative, saturation, absolute.
        #[arg(long, default_value = "perceptual")]
        intent: String,
        /// Variant of the reference chain: perceptual, relative, saturation.
        #[arg(long, default_value = "perceptual")]
        variant: String,
    },
}

#[derive(Subcommand)]
enum ProfileCmd {
    /// Check a printer profile (TOML) against its backend's limits.
    Check { file: PathBuf },
    /// List the built-in printer profiles.
    List,
}

#[derive(Subcommand)]
enum CaptureCmd {
    /// Print a transfer log of a capture file.
    Decode {
        file: PathBuf,
        /// Only show this USB device address.
        #[arg(long)]
        device: Option<u16>,
        /// Hex bytes to show per transfer.
        #[arg(long, default_value_t = 32)]
        bytes: usize,
        /// Include control transfers (enumeration noise).
        #[arg(long)]
        control: bool,
    },
    /// Re-send the host→device bulk payloads of a capture, in order.
    /// Dry run unless --i-am-at-the-printer is given. THIS CAN MOVE THE CARRIAGE.
    Replay {
        file: PathBuf,
        /// USB device address of the printer *in the capture*.
        #[arg(long)]
        device: u16,
        #[arg(long, value_parser = parse_hex16)]
        pid: u16,
        #[arg(long, default_value = "04b4", value_parser = parse_hex16)]
        vid: u16,
        #[arg(long, default_value_t = 0)]
        interface: u8,
        #[arg(long)]
        i_am_at_the_printer: bool,
    },
}

fn parse_hex16(s: &str) -> Result<u16, String> {
    u16::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|e| e.to_string())
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Probe { vid } => probe(vid),
        Cmd::Capture {
            cmd:
                CaptureCmd::Decode {
                    file,
                    device,
                    bytes,
                    control,
                },
        } => decode(&file, device, bytes, control),
        Cmd::Capture {
            cmd:
                CaptureCmd::Replay {
                    file,
                    device,
                    pid,
                    vid,
                    interface,
                    i_am_at_the_printer,
                },
        } => replay(&file, device, vid, pid, interface, i_am_at_the_printer),
        Cmd::MakeJob {
            input,
            out,
            width_mm,
            no_mirror,
            choke,
            dot_max,
        } => make_job(&input, &out, width_mm, !no_mirror, choke, dot_max),
        Cmd::TestJob {
            out,
            width,
            rows,
            dots,
            hlines,
            vlines,
        } => test_job(&out, width, rows, &dots, &hlines, &vlines),
        Cmd::PrintSystem {
            file,
            ruler,
            width,
            profile,
            paper,
            margin,
            dpi,
            mirror,
            no_mirror,
            icc,
            intent,
            tile,
            copies,
            printer,
            list,
            out,
            send,
            to_file,
        } => print_system(PrintSystemArgs {
            file,
            ruler,
            width,
            profile,
            paper,
            margin,
            dpi,
            mirror,
            no_mirror,
            icc,
            intent,
            tile,
            copies,
            printer,
            list,
            out,
            send,
            to_file,
        }),
        Cmd::Profile { cmd } => profile_cmd(cmd),
        Cmd::RegRead { addrs } => reg_read(&addrs),
        Cmd::Position => {
            let mut p = opendtf_usb::printer::Printer::open()?;
            println!("carriage position: {} counts", p.position()?);
            Ok(())
        }
        Cmd::MoveX {
            by,
            i_am_at_the_printer,
        } => move_x(by, i_am_at_the_printer),
        Cmd::PrintBlock {
            width_mm,
            ink,
            pattern,
            save_buffer,
            i_am_at_the_printer,
        } => print_block(width_mm, &ink, &pattern, save_buffer, i_am_at_the_printer),
        Cmd::WatchKeys {
            seconds,
            every_ms,
            ack,
            addrs,
        } => watch_keys(seconds, every_ms, ack, addrs),
        Cmd::Display { lines, hold } => {
            use opendtf_protocol::display::centred;
            let mut l: Vec<String> = if lines.is_empty() {
                vec![
                    centred("Ready"),
                    centred("OpenDTF"),
                    String::new(),
                    String::new(),
                ]
            } else {
                lines
            };
            l.resize(4, String::new());
            let mut p = opendtf_usb::printer::Printer::open()?;
            p.show([&l[0], &l[1], &l[2], &l[3]])?;
            let end = match hold {
                None => Some(std::time::Instant::now()),
                Some(0) => None,
                Some(s) => Some(std::time::Instant::now() + std::time::Duration::from_secs(s)),
            };
            if end.is_none() {
                println!("keeping the panel alive; Ctrl-C to stop");
            }
            let mut beat = std::time::Instant::now();
            while end.is_none_or(|e| std::time::Instant::now() < e) {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if beat.elapsed() >= std::time::Duration::from_secs(3) {
                    p.panel_heartbeat()?;
                    beat = std::time::Instant::now();
                }
                p.show([&l[0], &l[1], &l[2], &l[3]])?;
            }
            for line in p.panel_log.iter().take(8) {
                println!("  {line}");
            }
            println!("display updated ({} frames)", p.panel_log.len());
            Ok(())
        }
        Cmd::PrintWeave {
            pattern,
            size_mm,
            ink,
            drop,
            margin_mm,
            white_shift,
            white_volume,
            feather,
            direction,
            cut,
            i_am_at_the_printer,
        } => print_weave(
            &pattern,
            size_mm,
            &ink,
            &drop,
            margin_mm,
            white_shift,
            opendtf_protocol::weave::WeaveParams::new(feather, white_volume, direction),
            cut,
            i_am_at_the_printer,
        ),
        Cmd::Cap {
            i_am_at_the_printer,
        } => {
            anyhow::ensure!(
                i_am_at_the_printer,
                "dry run: re-run with --i-am-at-the-printer to cap"
            );
            let mut p = opendtf_usb::printer::Printer::open()?;
            let before = p.read(&[0x400F, 0x40C0])?;
            p.cap()?;
            let after = p.read(&[0x400F, 0x40C0])?;
            println!(
                "capped: 400f {:#04x} -> {:#04x}, 40c0 {:#04x} -> {:#04x}, carriage at {}",
                before[0],
                after[0],
                before[1],
                after[1],
                p.position()?
            );
            Ok(())
        }
        Cmd::MoveTo {
            target,
            i_am_at_the_printer,
        } => {
            use opendtf_protocol::motion::{Limits, PROFILE_SLOW, plan_x_with};
            let limits = Limits {
                min_target: 40,
                max_target: opendtf_protocol::motion::TRAVEL_CEILING,
                plausible: (-50, 14_000),
                max_step: 11_000,
            };
            let mut p = opendtf_usb::printer::Printer::open()?;
            let from = p.position()?;
            let m = plan_x_with(from, target, &limits, PROFILE_SLOW)?;
            println!("plan: {from} -> {target} ({} steps, slow)", m.steps);
            if !i_am_at_the_printer {
                println!("dry run. Re-run with --i-am-at-the-printer to move.");
                return Ok(());
            }
            let got = p.execute_x(&m)?;
            println!("moved: carriage now at {got} counts (target {target})");
            Ok(())
        }
        Cmd::TravelTest {
            to,
            step,
            from,
            i_am_at_the_printer,
        } => travel_test(to, step, from, i_am_at_the_printer),
        Cmd::EndProbe {
            from,
            to,
            i_am_at_the_printer,
        } => end_probe(from, to, i_am_at_the_printer),
        Cmd::NozzleCheck {
            save_buffer,
            i_am_at_the_printer,
        } => {
            let (pass, buf) = opendtf_protocol::pass::nozzle_check();
            println!(
                "nozzle check: {} columns, fire window {}..{}, pre-roll {}, run-out {}",
                pass.columns(),
                pass.fire_start(),
                pass.fire_end(),
                pass.pre_roll(),
                pass.run_out()
            );
            if let Some(p) = save_buffer {
                std::fs::write(&p, &buf)?;
            }
            if !i_am_at_the_printer {
                println!("dry run. Re-run with --i-am-at-the-printer to print.");
                return Ok(());
            }
            let mut p = opendtf_usb::printer::Printer::open()?;
            p.print_one_pass(&pass, &buf, &mut |l| println!("  {l}"))?;
            println!("done: nozzle check printed, head capped");
            Ok(())
        }
        Cmd::Clean {
            i_am_at_the_printer,
        } => maintenance(Maint::Clean, i_am_at_the_printer),
        Cmd::LoadInk {
            i_am_at_the_printer,
        } => maintenance(Maint::LoadInk, i_am_at_the_printer),
        Cmd::TrayTest {
            height,
            i_am_at_the_printer,
        } => maintenance(Maint::TrayTest(height), i_am_at_the_printer),
        Cmd::WhiteLoop {
            i_am_at_the_printer,
        } => maintenance(Maint::WhiteLoop, i_am_at_the_printer),
        Cmd::WhiteTiming {
            stir_every_min,
            stir_for_s,
            circulate_every_min,
            circulate_for_s,
            i_am_at_the_printer,
        } => maintenance(
            Maint::WhiteTiming(opendtf_usb::maint::WhiteTiming {
                loop_every_min: circulate_every_min,
                loop_for_s: circulate_for_s,
                stir_every_min,
                stir_for_s,
            }),
            i_am_at_the_printer,
        ),
        Cmd::Park {
            i_am_at_the_printer,
        } => {
            anyhow::ensure!(
                i_am_at_the_printer,
                "dry run: re-run with --i-am-at-the-printer to park"
            );
            let mut p = opendtf_usb::printer::Printer::open()?;
            println!("parked at {}", p.park()?);
            Ok(())
        }
        Cmd::Feed {
            mm,
            reverse: true,
            i_am_at_the_printer,
        } => feed_reverse(mm, i_am_at_the_printer),
        Cmd::Feed {
            mm,
            reverse: false,
            i_am_at_the_printer,
        } => feed(mm, i_am_at_the_printer),
        Cmd::Cut {
            i_am_at_the_printer,
        } => cut(i_am_at_the_printer),
        Cmd::Jog {
            mm,
            home_and_cap,
            i_am_at_the_printer,
        } => jog(mm, home_and_cap, i_am_at_the_printer),
        Cmd::Init {
            capture,
            device,
            from,
            to,
            with_auth,
            save_script,
            fast,
            i_am_at_the_printer,
        } => match (save_script, capture) {
            (Some(_), _) | (None, Some(_)) if fast.is_some() => {
                bail!("--fast is for the built-in start-up only")
            }
            (Some(path), Some(capture)) => save_startup_script(&capture, device, from, to, path),
            (Some(_), None) => bail!("--save-script needs --capture"),
            (None, capture) => init(
                capture.as_deref(),
                device,
                from,
                to,
                with_auth,
                fast,
                i_am_at_the_printer,
            ),
        },
        Cmd::SendJob {
            file,
            to,
            i_am_at_the_printer,
        } => send_job(&file, &to, i_am_at_the_printer),
        Cmd::Job { file, previews } => job(&file, previews.as_deref()),
        Cmd::BoardScript { file, sequence } => board_script(&file, sequence.as_deref()),
        Cmd::Rip {
            input,
            out,
            choke,
            gcr,
            ink_limit,
            levels,
        } => rip(&input, &out, choke, gcr, ink_limit, levels),
        Cmd::ColorCheck {
            pmm,
            reference,
            chain,
            intent,
            variant,
        } => color_check(
            &pmm,
            reference.as_deref(),
            chain.as_deref(),
            &intent,
            &variant,
        ),
    }
}

fn parse_intent(s: &str) -> Result<opendtf_rip::color::Intent> {
    use opendtf_rip::color::Intent;
    Ok(match s.to_ascii_lowercase().as_str() {
        "perceptual" | "p" => Intent::Perceptual,
        "relative" | "relative-colorimetric" | "r" => Intent::RelativeColorimetric,
        "saturation" | "s" => Intent::Saturation,
        "absolute" | "absolute-colorimetric" | "a" => Intent::AbsoluteColorimetric,
        _ => bail!("unknown intent {s:?}: perceptual, relative, saturation or absolute"),
    })
}

/// The swatches `color-check` prints, sRGB.
const SWATCHES: [(&str, [u8; 3]); 8] = [
    ("red", [255, 0, 0]),
    ("green", [0, 255, 0]),
    ("blue", [0, 0, 255]),
    ("skin tone", [224, 172, 138]),
    ("mid gray", [128, 128, 128]),
    ("dark gray", [64, 64, 64]),
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
];

fn color_check(
    pmm: &Path,
    reference: Option<&Path>,
    chain: Option<&str>,
    intent: &str,
    variant: &str,
) -> Result<()> {
    use opendtf_rip::color::{ColorChain, ColorOptions, PrinterProfile, ReferenceProfile};
    let printer = std::sync::Arc::new(
        PrinterProfile::load(pmm).with_context(|| format!("loading {}", pmm.display()))?,
    );
    let chains: &[&str] = match (chain, reference.is_some()) {
        (None, true) | (Some("both"), _) => &["direct", "reference"],
        (None, false) | (Some("direct"), _) => &["direct"],
        (Some("reference"), _) => &["reference"],
        (Some(c), _) => bail!("--chain must be direct, reference or both, not {c:?}"),
    };
    println!("Printer profile: {}", printer.name);
    match &printer.calibration {
        Some(c) => println!(
            "Calibration: {} curves, total ink limit {}",
            c.curves.iter().flatten().count(),
            c.total_ink_limit
                .map_or("none".into(), |l| format!("{l:.0} %"))
        ),
        None => println!("Calibration: none"),
    }
    match &printer.device_link {
        Some(l) => println!(
            "Device link: {} (for {}, tuning {})",
            l.name,
            l.normalization.as_deref().unwrap_or("?"),
            l.tuning.as_deref().unwrap_or("?")
        ),
        None => println!("Device link: none"),
    }
    // The built-in conversion (no profile), for comparison: the job's
    // default gray replacement and ink limit.
    let jo = opendtf_rip::job::JobOptions::default();
    println!();
    println!(
        "== Built-in conversion, no profile (gray replacement {}, ink limit {} %)",
        jo.gcr, jo.ink_limit
    );
    println!(
        "   {:<10} {:>13}  {:>5} {:>5} {:>5} {:>5} {:>6}",
        "swatch", "sRGB", "K", "C", "M", "Y", "sum"
    );
    for (label, rgb) in SWATCHES {
        let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
        let p = separation::naive_cmyk(&img, jo.gcr, jo.ink_limit);
        let v =
            [p.k.data[0], p.c.data[0], p.m.data[0], p.y.data[0]].map(|x| x as f32 / 255.0 * 100.0);
        println!(
            "   {:<10} {:>13}  {:>5.1} {:>5.1} {:>5.1} {:>5.1} {:>6.1}",
            label,
            format!("{},{},{}", rgb[0], rgb[1], rgb[2]),
            v[0],
            v[1],
            v[2],
            v[3],
            v.iter().sum::<f32>()
        );
    }
    for &name in chains {
        let mut o = ColorOptions::new(printer.clone());
        o.intent = parse_intent(intent)?;
        if name == "reference" {
            let path = reference.context("--chain reference needs --ref")?;
            let profile = ReferenceProfile::load(path)
                .with_context(|| format!("loading {}", path.display()))?;
            o.chain = ColorChain::Reference {
                profile,
                variant: parse_intent(variant)?,
            };
        }
        println!();
        match name {
            "direct" => println!("== Direct ({})", o.intent.name()),
            _ => println!("== Reference ({})", parse_intent(variant)?.name()),
        }
        println!("   {}", o.route_note());
        println!(
            "   ink % after calibration + limit        | profile output % (before the curves)"
        );
        println!(
            "   {:<10} {:>13}  {:>5} {:>5} {:>5} {:>5} {:>6} | {:>5} {:>5} {:>5} {:>5} {:>6}",
            "swatch", "sRGB", "K", "C", "M", "Y", "sum", "K", "C", "M", "Y", "sum"
        );
        let mut raw = o.clone();
        raw.calibration = false;
        raw.ink_limit = false;
        for (label, rgb) in SWATCHES {
            let ink = o.ink_for(rgb)?;
            let dev = raw.ink_for(rgb)?;
            let pct = |v: [f32; 4]| v.map(|x| x * 100.0);
            let [k, c, m, y] = pct(ink);
            let [dk, dc, dm, dy] = pct(dev);
            println!(
                "   {:<10} {:>13}  {k:>5.1} {c:>5.1} {m:>5.1} {y:>5.1} {:>6.1} | {dk:>5.1} {dc:>5.1} {dm:>5.1} {dy:>5.1} {:>6.1}",
                label,
                format!("{},{},{}", rgb[0], rgb[1], rgb[2]),
                k + c + m + y,
                dk + dc + dm + dy,
            );
        }
    }
    Ok(())
}

fn probe(vid: u16) -> Result<()> {
    let devices = opendtf_usb::probe(vid)?;
    if devices.is_empty() {
        println!("No USB devices with vendor id {vid:04x}. Is the printer on and plugged in?");
        return Ok(());
    }
    for d in devices {
        println!(
            "{:04x}:{:04x}  {} / {}  serial={}  speed={}",
            d.vendor_id,
            d.product_id,
            d.manufacturer.as_deref().unwrap_or("?"),
            d.product.as_deref().unwrap_or("?"),
            d.serial.as_deref().unwrap_or("-"),
            d.speed.as_deref().unwrap_or("?")
        );
        if d.is_fx3_bootloader {
            println!(
                "  ⚠ FX3 ROM bootloader PID: the board is waiting for a host firmware upload (see docs/SCOPE.md risk #2)"
            );
        }
        if let Some(e) = &d.open_error {
            println!("  could not read descriptors: {e}");
        }
        for i in d.interfaces.iter().flatten() {
            println!(
                "  interface {} alt {}  class {:02x}/{:02x}/{:02x}",
                i.number, i.alt_setting, i.class, i.subclass, i.protocol
            );
            for e in &i.endpoints {
                let dir = if e.address & 0x80 != 0 { "IN " } else { "OUT" };
                println!(
                    "    ep 0x{:02x} {dir} {:<11} max_packet={}",
                    e.address, e.transfer_type, e.max_packet_size
                );
            }
        }
    }
    Ok(())
}

fn load_transfers(file: &Path) -> Result<Vec<Transfer>> {
    let buf = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let pkts = opendtf_capture::read_capture(&buf)?;
    Ok(opendtf_capture::decode(&pkts)?)
}

fn decode(file: &Path, device: Option<u16>, bytes: usize, control: bool) -> Result<()> {
    let transfers = load_transfers(file)?;
    let t0 = transfers.first().map(|t| t.ts_us).unwrap_or(0);
    let mut shown = 0;
    for t in &transfers {
        if device.is_some_and(|d| d != t.device)
            || (!control && t.kind == TransferType::Control)
            || t.data.is_empty()
        {
            continue;
        }
        let arrow = match t.direction {
            Direction::Out => "H→D",
            Direction::In => "D→H",
        };
        let hex: Vec<String> = t
            .data
            .iter()
            .take(bytes)
            .map(|b| format!("{b:02x}"))
            .collect();
        let more = if t.is_truncated() {
            " …(truncated)"
        } else if t.data.len() > bytes {
            " …"
        } else {
            ""
        };
        println!(
            "{:>10.3}ms  {}.{:<3} ep{:02x} {:?} {arrow} {:>7}B  {}{more}",
            (t.ts_us - t0) as f64 / 1000.0,
            t.bus,
            t.device,
            t.endpoint,
            t.kind,
            t.orig_len,
            hex.join(" ")
        );
        shown += 1;
    }
    eprintln!(
        "{shown} transfers with payload ({} events total)",
        transfers.len()
    );
    Ok(())
}

fn replay(file: &Path, device: u16, vid: u16, pid: u16, interface: u8, live: bool) -> Result<()> {
    use opendtf_protocol::{DryRun, OperatorConfirmed, Transport};

    // Host→device bulk payloads appear on the submission event.
    let outs: Vec<Transfer> = load_transfers(file)?
        .into_iter()
        .filter(|t| {
            t.device == device
                && t.kind == TransferType::Bulk
                && t.direction == Direction::Out
                && !t.is_completion
                && !t.data.is_empty()
        })
        .collect();
    if let Some(t) = outs.iter().find(|t| t.is_truncated()) {
        bail!(
            "capture is truncated ({} of {} bytes on ep {:02x}); re-capture with a larger snap length before replaying",
            t.data.len(),
            t.orig_len,
            t.endpoint
        );
    }
    let total: usize = outs.iter().map(|t| t.data.len()).sum();
    println!("{} bulk OUT transfers, {total} bytes", outs.len());

    if !live {
        let mut dry = DryRun::default();
        for t in &outs {
            dry.bulk_out(t.endpoint, &t.data, Duration::ZERO)?;
        }
        println!("dry run only. Re-run with --i-am-at-the-printer to send to {vid:04x}:{pid:04x}.");
        return Ok(());
    }
    let _confirmed = OperatorConfirmed::acknowledge();
    if outs.is_empty() {
        bail!("nothing to send");
    }
    let mut board = opendtf_usb::Board::open(vid, pid, interface)?;
    for (i, t) in outs.iter().enumerate() {
        board
            .bulk_out(t.endpoint, &t.data, Duration::from_secs(10))
            .with_context(|| format!("transfer {i} to ep {:02x}", t.endpoint))?;
    }
    println!("sent.");
    Ok(())
}

fn rip(input: &Path, out: &Path, choke: usize, gcr: f32, ink_limit: u32, levels: u8) -> Result<()> {
    let img = image::open(input)
        .with_context(|| format!("opening {}", input.display()))?
        .to_rgba8();
    std::fs::create_dir_all(out)?;
    let cmyk = separation::naive_cmyk(&img, gcr, ink_limit);
    let white = underbase::white_underbase(
        &img,
        underbase::UnderbaseOptions {
            choke_px: choke,
            ..Default::default()
        },
    );
    let scale = 255 / (levels.max(2) - 1);
    for (name, plane) in [
        ("c", &cmyk.c),
        ("m", &cmyk.m),
        ("y", &cmyk.y),
        ("k", &cmyk.k),
        ("w", &white),
    ] {
        plane
            .to_preview()
            .save(out.join(format!("{name}-contone.png")))?;
        let mut ht = halftone::floyd_steinberg(plane, levels);
        ht.data.iter_mut().for_each(|v| *v *= scale);
        ht.to_preview()
            .save(out.join(format!("{name}-halftone.png")))?;
    }
    println!("wrote 10 planes to {}", out.display());
    Ok(())
}

fn board_script(file: &Path, only: Option<&str>) -> Result<()> {
    use opendtf_protocol::regs::{RegOp, parse_init_script};
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    // Vendor files are GB18030 (Simplified Chinese Windows); plain ASCII decodes the same.
    let (text, _, _) = encoding_rs::GB18030.decode(&bytes);
    let entries = parse_init_script(&text)?;
    let mut current = "";
    for e in entries
        .iter()
        .filter(|e| only.is_none_or(|s| s == e.sequence))
    {
        if e.sequence != current {
            current = &e.sequence;
            println!("── {current}");
        }
        let op = match e.op {
            RegOp::Write { addr, value } => format!("0x{addr:04x}  = 0x{value:02x}"),
            RegOp::Or { addr, mask } => format!("0x{addr:04x} |= 0x{mask:02x}"),
            RegOp::And { addr, mask } => format!("0x{addr:04x} &= 0x{mask:02x}"),
            RegOp::WaitAny { addr, mask } => format!("0x{addr:04x} wait & 0x{mask:02x}"),
            RegOp::End => "end".into(),
        };
        println!("  {op:<22} {}", e.reg_name);
    }
    eprintln!("{} ops", entries.len());
    Ok(())
}

fn job(file: &Path, previews: Option<&Path>) -> Result<()> {
    use opendtf_protocol::job::{Job, pixel};
    let buf = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let job = Job::parse(&buf)?;
    let h = job.header;
    println!(
        "{}×{} dpi, {} px × {} rows ({:.2} × {:.2} in, width {:.4} m), {} ch × {} bpp, {} passes, {} B/row",
        h.dpi_x,
        h.dpi_y,
        h.width_px,
        h.rows,
        h.width_px as f64 / h.dpi_x as f64,
        h.rows as f64 / h.dpi_y as f64,
        h.width_m,
        h.channels,
        h.bits,
        h.passes,
        h.row_bytes
    );
    const NAMES: [&str; 5] = ["K", "C", "M", "Y", "W"];
    // Downsample factors for previews: keep physical aspect (dpi_y / dpi_x).
    let sx = 16u32;
    let sy = sx * h.dpi_y / h.dpi_x;
    let (pw, ph) = (h.width_px.div_ceil(sx), h.rows.div_ceil(sy));
    let levels = 1u32 << h.bits;
    for c in 0..h.channels {
        let mut hist = vec![0u64; levels as usize];
        let mut acc = vec![0u32; (pw * ph) as usize];
        let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
        for y in 0..h.rows {
            let row = job.row(c, y);
            if row.iter().all(|&b| b == 0) {
                hist[0] += h.width_px as u64;
                continue;
            }
            for x in 0..h.width_px {
                let v = pixel(row, x, h.bits);
                hist[v as usize] += 1;
                if v != 0 {
                    (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
                    acc[((y / sy) * pw + x / sx) as usize] += v as u32;
                }
            }
        }
        let name = NAMES.get(c as usize).copied().unwrap_or("?");
        let inked: u64 = hist[1..].iter().sum();
        let bbox = if inked == 0 {
            "empty".to_string()
        } else {
            format!("x {x0}..={x1}, rows {y0}..={y1}")
        };
        println!(
            "  ch{c} ({name}): {:.2}% of pixels inked, levels {:?}, {bbox}",
            inked as f64 * 100.0 / (h.width_px as f64 * h.rows as f64),
            hist
        );
        if let Some(dir) = previews {
            std::fs::create_dir_all(dir)?;
            let max = (sx * sy * (levels - 1)) as f32;
            let img = image::GrayImage::from_fn(pw, ph, |x, y| {
                image::Luma([
                    255 - (acc[(y * pw + x) as usize] as f32 / max * 255.0).min(255.0) as u8
                ])
            });
            img.save(dir.join(format!("ch{c}-{name}.png")))?;
        }
    }
    Ok(())
}

fn make_job(
    input: &Path,
    out: &Path,
    width_mm: f32,
    mirror: bool,
    choke: usize,
    dot_max: f32,
) -> Result<()> {
    use opendtf_rip::job::{JobOptions, build_job};
    let img = image::open(input)
        .with_context(|| format!("opening {}", input.display()))?
        .to_rgba8();
    let mut opt = JobOptions {
        width_mm,
        mirror,
        dot_max,
        ..Default::default()
    };
    opt.underbase.choke_px = choke;
    let bytes = build_job(&img, &opt);
    std::fs::write(out, &bytes)?;
    println!("wrote {} ({} bytes)", out.display(), bytes.len());
    job(out, None)
}

fn send_job(file: &Path, to: &str, live: bool) -> Result<()> {
    use std::io::Write;
    let bytes = std::fs::read(file)?;
    let job = opendtf_protocol::job::Job::parse(&bytes)?;
    // An all-zero job hangs the vendor driver in "printing" forever (capture 005).
    if job.data.iter().all(|&b| b == 0) {
        bail!("refusing to send an empty job: it hangs the vendor driver (capture 005)");
    }
    let h = job.header;
    println!(
        "{} bytes, {}×{} px at {}×{} dpi → {to}",
        bytes.len(),
        h.width_px,
        h.rows,
        h.dpi_x,
        h.dpi_y
    );
    if !live {
        println!("dry run. Re-run with --i-am-at-the-printer to send.");
        return Ok(());
    }
    let mut s = std::net::TcpStream::connect(to).with_context(|| format!("connecting to {to}"))?;
    s.write_all(&bytes)?;
    s.shutdown(std::net::Shutdown::Write)?;
    println!("sent.");
    Ok(())
}

fn test_job(
    out: &Path,
    width: u32,
    rows: u32,
    dots: &[String],
    hlines: &[String],
    vlines: &[String],
) -> Result<()> {
    use opendtf_protocol::job::{JOB_HEADER_LEN, JobHeader};
    let ch = |s: &str| -> Result<u32> {
        Ok(match s {
            "K" => 0,
            "C" => 1,
            "M" => 2,
            "Y" => 3,
            "W" => 4,
            o => bail!("bad channel {o:?}"),
        })
    };
    let row_bytes = JobHeader::row_bytes_for(width, 2);
    let h = JobHeader {
        dpi_x: 720,
        dpi_y: 1440,
        row_bytes,
        rows,
        width_px: width,
        width_m: (width as f64 / 720.0 * 0.0254) as f32,
        channels: 5,
        bits: 2,
        passes: 8,
        vsd: 2,
    };
    let mut buf = vec![0u8; JOB_HEADER_LEN + h.data_len() as usize];
    buf[..JOB_HEADER_LEN].copy_from_slice(&h.encode());
    let mut set = |c: u32, x: u32, y: u32, v: u8| -> Result<()> {
        if x >= width || y >= rows || !(1..=3).contains(&v) {
            bail!("dot out of range: ch{c} x{x} y{y} v{v}");
        }
        let i = JOB_HEADER_LEN + ((y * 5 + c) * row_bytes) as usize + (x / 4) as usize;
        buf[i] |= v << (6 - 2 * (x % 4));
        Ok(())
    };
    let parse = |s: &str, n: usize| -> Result<(u32, Vec<u32>, u8)> {
        let f: Vec<&str> = s.split(',').collect();
        if f.len() != n + 1 && f.len() != n + 2 {
            bail!("bad spec {s:?}");
        }
        let nums = f[1..=n]
            .iter()
            .map(|v| v.parse::<u32>())
            .collect::<Result<Vec<_>, _>>()?;
        let v = f
            .get(n + 1)
            .map(|v| v.parse::<u8>())
            .transpose()?
            .unwrap_or(2);
        Ok((ch(f[0])?, nums, v))
    };
    for d in dots {
        let (c, n, v) = parse(d, 2)?;
        set(c, n[0], n[1], v)?;
    }
    for l in hlines {
        let (c, n, v) = parse(l, 1)?;
        for x in 0..width {
            set(c, x, n[0], v)?;
        }
    }
    for l in vlines {
        let (c, n, v) = parse(l, 1)?;
        for y in 0..rows {
            set(c, n[0], y, v)?;
        }
    }
    std::fs::write(out, &buf)?;
    println!("wrote {} ({} bytes)", out.display(), buf.len());
    Ok(())
}

/// USB endpoints of the M1630 Pro board (capture 004/005).
const EP_CMD_OUT: u8 = 0x02;
const EP_CMD_IN: u8 = 0x82;

fn reg_read(addrs: &[u16]) -> Result<()> {
    use opendtf_protocol::Transport;
    let mut board =
        opendtf_usb::Board::open(0x04b4, 0x00f1, 0).context("opening the printer (04b4:00f1)")?;
    drain_replies(&mut board);
    for &a in addrs {
        // [value][addr_lo][addr_hi][0x81 = read]; the reply echoes it with the value filled in.
        let [lo, hi] = a.to_le_bytes();
        board.bulk_out(EP_CMD_OUT, &[0x00, lo, hi, 0x81], Duration::from_secs(1))?;
        let r = board.bulk_in(EP_CMD_IN, 512, Duration::from_secs(1))?;
        match r.as_slice() {
            [v, rl, rh, 0x81, ..] if u16::from_le_bytes([*rl, *rh]) == a => {
                println!("0x{a:04x} = 0x{v:02x}  ({v:08b})")
            }
            other => println!("0x{a:04x}: unexpected reply {:02x?}", other),
        }
    }
    Ok(())
}

/// `opendtf init --save-script`: extract and save, never touches USB.
fn save_startup_script(
    capture: &Path,
    device: u16,
    from: f64,
    to: f64,
    path: PathBuf,
) -> Result<()> {
    let script = opendtf_capture::startup::script_from_file(capture, device, from, to)
        .with_context(|| format!("reading {}", capture.display()))?;
    // Same guard as a live run: a script the app could never run isn't saved.
    opendtf_usb::startup::validate(&script)?;
    let path = if path.as_os_str().is_empty() {
        opendtf_usb::startup::default_script_path().context("no home directory")?
    } else {
        path
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(&path, script.to_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    println!(
        "saved {} start-up steps to {} (nothing was sent to the printer)",
        script.steps.len(),
        path.display()
    );
    Ok(())
}

fn init(
    capture: Option<&Path>,
    device: u16,
    from: f64,
    to: f64,
    with_auth: bool,
    fast: Option<usize>,
    live: bool,
) -> Result<()> {
    use opendtf_capture::startup::Step;
    use opendtf_usb::startup::{Event, RunOptions};

    let script = match (capture, fast) {
        (Some(capture), _) => opendtf_capture::startup::script_from_file(capture, device, from, to)
            .with_context(|| format!("reading {}", capture.display()))?,
        (None, Some(k)) => {
            let k = k.clamp(1, opendtf_protocol::startup_m1630::FAST_MAX_BYTES);
            println!(
                "built-in start-up, FAST: {k} waveform byte{} per transfer",
                if k == 1 { "" } else { "s" }
            );
            opendtf_usb::startup::builtin_fast(k)
        }
        (None, None) => {
            println!("built-in start-up (generated by OpenDTF, no capture)");
            opendtf_usb::startup::builtin()
        }
    };
    let steps = &script.steps;

    let (mut outs, mut polls, mut ctrls, mut sleeps, mut ops, mut bulk) =
        (0, 0, 0, 0u64, 0, 0usize);
    for s in steps {
        ops += s.ops();
        match s {
            Step::Out { .. } | Step::ReadModify { .. } => outs += 1,
            Step::Poll { .. } => polls += 1,
            Step::Ctrl { .. } => ctrls += 1,
            Step::Sleep { ms } => sleeps += ms,
            Step::Bulk { data, .. } => bulk += data.len(),
        }
    }
    println!(
        "script: {} steps · {outs} transfers · {polls} waits · {ctrls} control exchanges{} · {ops} register ops · {:.1} s of pauses · {bulk} bytes of print data",
        steps.len(),
        if with_auth { "" } else { " (skipped)" },
        sleeps as f64 / 1000.0
    );
    if !live {
        for s in steps
            .iter()
            .filter(|s| matches!(s, Step::Poll { .. }))
            .take(12)
        {
            if let Step::Poll {
                data,
                until,
                mask,
                captured_repeats,
                ..
            } = s
            {
                println!(
                    "  wait: read {:02x?} until {:02x?} on bits {:02x?} (driver polled {captured_repeats}×)",
                    &data[..data.len().min(3)],
                    until
                        .iter()
                        .zip(mask)
                        .map(|(u, m)| u & m)
                        .collect::<Vec<_>>(),
                    mask
                );
            }
        }
        println!("dry run. Re-run with --i-am-at-the-printer to send. The carriage WILL move.");
        return Ok(());
    }

    // SAFETY: the library refuses print data and windows past 12.5 s (head
    // crash 2026-12-18); check before even opening the device.
    opendtf_usb::startup::validate(&script)?;
    let mut printer =
        opendtf_usb::printer::Printer::open().context("opening the printer (04b4:00f1)")?;
    let total = steps.len();
    let mut shown = 0usize;
    let mut tenth = 0u32;
    let report = opendtf_usb::startup::run(
        &mut printer,
        &script,
        match (capture, fast) {
            (None, Some(_)) => RunOptions::fast(),
            (None, None) => RunOptions::builtin(),
            (Some(_), _) => RunOptions {
                with_auth,
                ..RunOptions::default()
            },
        },
        &mut |e| match e {
            Event::Drained(n) => eprintln!(
                "(discarded {n} stale repl{} from an earlier session)",
                if n == 1 { "y" } else { "ies" }
            ),
            Event::Mismatch {
                step,
                got,
                expected,
            } => {
                shown += 1;
                if shown <= 10 {
                    println!("  step {step}: reply {got:02x?} (driver saw {expected:02x?})");
                }
            }
            Event::Step { step, fraction, .. } => {
                let t = (fraction * 10.0) as u32;
                if t > tenth {
                    tenth = t;
                    println!("  … {step}/{total} steps");
                }
            }
        },
    )?;
    println!(
        "start-up complete: {} transfers in {:.1} s, {} replies differed from the capture",
        report.sent,
        report.elapsed.as_secs_f64(),
        report.mismatches
    );
    println!("  {}", report.timing.summary());
    Ok(())
}

/// Discard register replies left queued on EP 0x82 by an earlier session, so
/// each read gets its own answer.
fn drain_replies(board: &mut opendtf_usb::Board) {
    use opendtf_protocol::Transport;
    let mut n = 0;
    while n < 64 {
        match board.bulk_in(EP_CMD_IN, 512, Duration::from_millis(30)) {
            Ok(r) if !r.is_empty() => n += 1,
            _ => break,
        }
    }
    if n > 0 {
        eprintln!(
            "(discarded {n} stale repl{} from an earlier session)",
            if n == 1 { "y" } else { "ies" }
        );
    }
}

fn move_x(by: i32, live: bool) -> Result<()> {
    use opendtf_protocol::motion::{Limits, plan_x, x_move_writes};
    let mut p = opendtf_usb::printer::Printer::open()?;
    let from = p.position()?;
    let limits = Limits::default();
    let m = plan_x(from, from + by, &limits)?;
    println!(
        "plan: {} → {} counts ({:?}, {} motor steps); safe range {}..={}, max single move {}",
        m.from, m.to, m.direction, m.steps, limits.min_target, limits.max_target, limits.max_step
    );
    let writes: Vec<String> = x_move_writes(&m)
        .iter()
        .map(|(a, v)| format!("{a:04x}={v:02x}"))
        .collect();
    println!("writes: {}", writes.join(" "));
    if !live {
        println!("dry run. Re-run with --i-am-at-the-printer to move the carriage.");
        return Ok(());
    }
    let got = p.execute_x(&m)?;
    println!("moved: carriage now at {got} counts (target {})", m.to);
    Ok(())
}

fn feed(mm: f64, live: bool) -> Result<()> {
    use opendtf_protocol::motion::y_feed_writes;
    use opendtf_usb::jog::plan_feed_moves;
    let moves = plan_feed_moves(mm).map_err(anyhow::Error::msg)?;
    println!(
        "plan: feed film forward {mm} mm in {} move(s) of at most 5 mm",
        moves.len()
    );
    for (k, f) in moves.iter().enumerate() {
        println!(
            "  move {}: {} steps (ramp table {}, divider {:#x})",
            k + 1,
            f.steps,
            f.table_len,
            f.divider
        );
        for (i, g) in y_feed_writes(f).iter().enumerate() {
            let w: Vec<String> = g.iter().map(|(a, v)| format!("{a:04x}={v:02x}")).collect();
            println!("    transfer {}: {}", i + 1, w.join(" "));
        }
    }
    let mut log = |l: &str| println!("  {l}");
    if !live {
        println!("DRY RUN on a simulated printer (no USB):");
        let (mut p, sim) = opendtf_usb::sim_wire::sim_printer(13_000);
        p.feed_film(mm, &mut log)?;
        drop(p);
        let s = sim.lock().map_err(|_| anyhow::anyhow!("simulator lock"))?;
        anyhow::ensure!(
            s.violations.is_empty(),
            "the simulator saw rule breaks: {:?}",
            s.violations
        );
        println!(
            "simulated: feeds {:?} steps, {:.1} s. Re-run with --i-am-at-the-printer to feed the film.",
            s.feeds,
            s.t as f64 / 1000.0
        );
        return Ok(());
    }
    let mut p = opendtf_usb::printer::Printer::open()?;
    p.feed_film(mm, &mut log)?;
    println!("fed: every move went busy and returned to idle");
    Ok(())
}

/// `opendtf feed --reverse`: one media feed back of at most 60 mm, from
/// home; simulated unless `live`.
fn feed_reverse(mm: f64, live: bool) -> Result<()> {
    use opendtf_protocol::motion::{FeedDirection, Y_STEPS_PER_MM, plan_media_feed, y_feed_writes};
    let steps = (mm * Y_STEPS_PER_MM).round() as u32;
    let f = plan_media_feed(steps, FeedDirection::Reverse)?;
    println!(
        "plan: pull the film back {mm} mm = {} steps (table {}, divider {}, 40A1=18), then 40A1=1A",
        f.steps, f.table_len, f.divider
    );
    for (i, g) in y_feed_writes(&f).iter().enumerate() {
        let w: Vec<String> = g.iter().map(|(a, v)| format!("{a:04x}={v:02x}")).collect();
        println!("  transfer {}: {}", i + 1, w.join(" "));
    }
    let mut log = |l: &str| println!("  {l}");
    if !live {
        println!("DRY RUN on a simulated printer (no USB):");
        let (mut p, sim) = opendtf_usb::sim_wire::sim_printer(13_000);
        // The simulator only lets a reverse feed pull back what was fed.
        p.feed_media(mm, FeedDirection::Forward, &mut |_| {})?;
        p.feed_media(mm, FeedDirection::Reverse, &mut log)?;
        drop(p);
        let s = sim.lock().map_err(|_| anyhow::anyhow!("simulator lock"))?;
        anyhow::ensure!(
            s.violations.is_empty(),
            "the simulator saw rule breaks: {:?}",
            s.violations
        );
        println!(
            "simulated: reverse feeds {:?} steps; direction back to {:#04x}. Re-run with \
             --i-am-at-the-printer (carriage at home) to pull the film back.",
            s.reverse_feeds,
            s.reg(0x40A1)
        );
        return Ok(());
    }
    let mut p = opendtf_usb::printer::Printer::open()?;
    p.feed_media(mm, FeedDirection::Reverse, &mut log)?;
    println!("pulled back: the feed went busy and returned to idle; direction forward again");
    Ok(())
}

/// `opendtf cut`: the cutter sequence, simulated unless `live`.
fn cut(live: bool) -> Result<()> {
    use opendtf_usb::cutter::{CUT_APPROACH_STEPS, CUT_HARD_LIMIT, CUT_TRAVERSE_STEPS};
    println!(
        "plan: from home, film +100 mm, X away {CUT_APPROACH_STEPS} steps, cutter on (401E=10), \
         X away {CUT_TRAVERSE_STEPS} steps (limit {CUT_HARD_LIMIT} counts), cutter off, home, \
         film -60 mm, cap"
    );
    let mut log = |l: &str| println!("  {l}");
    let ctl = opendtf_usb::control::JobControl::new();
    if !live {
        println!("DRY RUN on a simulated printer (no USB):");
        let (mut p, sim) = opendtf_usb::sim_wire::sim_printer(13_000);
        let r = p.cut(&mut log, &ctl)?;
        drop(p);
        let s = sim.lock().map_err(|_| anyhow::anyhow!("simulator lock"))?;
        anyhow::ensure!(
            s.violations.is_empty(),
            "the simulator saw rule breaks: {:?}",
            s.violations
        );
        s.safe_at_rest().map_err(anyhow::Error::msg)?;
        println!(
            "simulated: fed {} / pulled back {} steps, cutter on {} ms, carriage up to {:.0} counts, \
             {:.1} s. Re-run with --i-am-at-the-printer (printer started, film loaded) to cut.",
            r.fed_steps,
            r.retracted_steps,
            r.cutter_ms,
            s.x_max,
            s.t as f64 / 1000.0
        );
        return Ok(());
    }
    let mut p = opendtf_usb::printer::Printer::open()?;
    if let Some(w) = &p.profile_warning {
        println!("WARNING: {w}");
    }
    let r = p.cut(&mut log, &ctl)?;
    println!(
        "cut done: fed {} steps, pulled back {} steps, cutter on {} ms, far end {}",
        r.fed_steps, r.retracted_steps, r.cutter_ms, r.far_count
    );
    Ok(())
}

/// `opendtf jog`: carriage nudge or home & cap, on the simulated board
/// unless `live`.
fn jog(mm: Option<f64>, home_and_cap: bool, live: bool) -> Result<()> {
    use opendtf_usb::jog::{JOG_MAX_MM, mm_to_counts};
    if let Some(mm) = mm {
        anyhow::ensure!(
            mm.is_finite() && mm.abs() <= JOG_MAX_MM && mm != 0.0,
            "--mm must be non-zero and at most {JOG_MAX_MM} mm either way"
        );
    }
    let (profile, warning) = opendtf_protocol::profile::PrinterProfile::load();
    if let Some(w) = warning {
        println!("WARNING: {w}");
    }
    let limits = profile.limits();
    println!(
        "travel limits {}..={} counts (printer profile)",
        limits.min_target, limits.max_target
    );
    let mut log = |l: &str| println!("  {l}");
    let act = |p: &mut opendtf_usb::printer::Printer,
               log: &mut dyn FnMut(&str)|
     -> Result<i32, opendtf_usb::one_pass::PassError> {
        match mm {
            Some(mm) => p.jog(mm_to_counts(mm), log),
            None => p.home_and_cap(log),
        }
    };
    if !live {
        println!("DRY RUN on a simulated printer (started, capped, carriage at home; no USB):");
        let (mut p, sim) = opendtf_usb::sim_wire::sim_printer(limits.max_target);
        let r = act(&mut p, &mut log);
        drop(p);
        let s = sim.lock().map_err(|_| anyhow::anyhow!("simulator lock"))?;
        let at = r?;
        anyhow::ensure!(
            s.violations.is_empty(),
            "the simulator saw rule breaks: {:?}",
            s.violations
        );
        println!(
            "simulated: carriage at {at}, tray {:.0}; {:.1} s. Re-run with --i-am-at-the-printer \
             (printer started, cover closed).",
            s.tray,
            s.t as f64 / 1000.0
        );
        return Ok(());
    }
    let mut p = opendtf_usb::printer::Printer::open()?;
    let at = act(&mut p, &mut log)?;
    println!("carriage at {at}");
    if !home_and_cap {
        println!(
            "the head is uncapped: run `opendtf jog --home-and-cap --i-am-at-the-printer` when done"
        );
    }
    Ok(())
}

fn print_block(
    width_mm: f64,
    ink: &str,
    pattern: &str,
    save: Option<std::path::PathBuf>,
    live: bool,
) -> Result<()> {
    use opendtf_protocol::motion::Direction;
    use opendtf_protocol::pass::{Drop, HeadRow, test_block};
    let row = match ink {
        "k" => HeadRow::K,
        "c" => HeadRow::C,
        "m" => HeadRow::M,
        "y" => HeadRow::Y,
        _ => anyhow::bail!("--ink must be k, c, m or y"),
    };
    anyhow::ensure!(
        (1.0..=50.0).contains(&width_mm),
        "--width-mm must be 1..50 for a test block"
    );
    let cols = (width_mm / 25.4 * 720.0).round() as u32;
    // Home-ward pass, as in the spec's worked example.
    let (pass, buf) = match pattern {
        "block" => {
            println!(
                "test block: {ink} large drops, {cols} columns ({width_mm} mm) x 90 nozzles (12.7 mm tall)"
            );
            test_block(cols, row, Drop::Large, Direction::Toward)
        }
        "staircase" => {
            println!(
                "staircase: {ink} large drops, 12-column dashes at 0/120/240/348, 16 nozzles each, stepping down"
            );
            opendtf_protocol::pass::staircase(row, Direction::Toward)
        }
        _ => anyhow::bail!("--pattern must be block or staircase"),
    };
    println!(
        "pass: {} columns, fire window {}..{}, pre-roll {}, run-out {}, buffer {} bytes",
        pass.columns(),
        pass.fire_start(),
        pass.fire_end(),
        pass.pre_roll(),
        pass.run_out(),
        buf.len()
    );
    if let Some(p) = save {
        std::fs::write(&p, &buf)?;
        println!("buffer written to {}", p.display());
    }
    if !live {
        println!(
            "dry run. Re-run with --i-am-at-the-printer (film loaded, after `opendtf init`) to print."
        );
        return Ok(());
    }
    let mut p = opendtf_usb::printer::Printer::open()?;
    p.print_one_pass(&pass, &buf, &mut |l| println!("  {l}"))?;
    println!("done: pass printed and carriage parked");
    Ok(())
}

// One argument per `print-weave` flag.
#[allow(clippy::too_many_arguments)]
fn print_weave(
    pattern: &str,
    size_mm: f64,
    ink: &str,
    drop: &str,
    margin_mm: f64,
    white_shift: u32,
    params: opendtf_protocol::weave::WeaveParams,
    auto_cut: bool,
    live: bool,
) -> Result<()> {
    let white_volume = params.white;
    use opendtf_protocol::job::{Job, JobHeader};
    use opendtf_protocol::weave;
    let ch = match ink {
        "k" => 0u32,
        "c" => 1,
        "m" => 2,
        "y" => 3,
        _ => anyhow::bail!("--ink must be k, c, m or y"),
    };
    let v: u8 = match drop {
        "small" => 2,
        "large" => 3,
        _ => anyhow::bail!("--drop must be small or large"),
    };
    // Pixel function (channel 0..5 = K C M Y W, x, y) -> 2-bit value.
    let mm = |v: f64| (v / 25.4 * 720.0).round() as u32;
    let mmy = |v: f64| (v / 25.4 * 1440.0).round() as u32;
    type PixelFn = Box<dyn Fn(u32, u32, u32) -> u8>;
    let (width, rows, f): (u32, u32, PixelFn) = match pattern {
        "square" => {
            anyhow::ensure!(
                (2.0..=50.0).contains(&size_mm),
                "--size-mm must be 2..50 for a test square"
            );
            (
                mm(size_mm),
                mmy(size_mm),
                Box::new(move |c, _, _| if c == ch { v } else { 0 }),
            )
        }
        "colors" => {
            // 8 mm patches, 2 mm gaps; row 1 = K C M Y; row 2 = same over white + white alone.
            let (p, g) = (mm(8.0), mm(2.0));
            let (py, gy) = (mmy(8.0), mmy(3.0));
            let f = move |c: u32, x: u32, y: u32| -> u8 {
                let col = x / (p + g);
                if x % (p + g) >= p {
                    return 0;
                }
                let row = if y < py {
                    0
                } else if y >= py + gy {
                    1
                } else {
                    return 0;
                };
                match (row, col, c) {
                    (_, 0..=3, c) if c == col => 2,
                    (1, 0..=4, 4) => 3, // white underneath (large drops)
                    _ => 0,
                }
            };
            (5 * p + 4 * g, 2 * py + gy, Box::new(f))
        }
        "white-offset" => {
            // 7 K patches (6 mm, 3 mm gaps) with white behind, white shifted
            // UP by 6, 8, 10 ... 18 rows (0.11 .. 0.32 mm at 1440 dpi). Patch
            // number i (1..7) = shift 6 + 2*(i-1) rows. Printed without the
            // default white shift.
            let (p, g) = (mm(6.0), mm(3.0));
            let (top, py) = (mmy(1.0), mmy(6.0));
            let f = move |c: u32, x: u32, y: u32| -> u8 {
                let i = x / (p + g);
                if i > 6 || x % (p + g) >= p {
                    return 0;
                }
                let shift = 6 + 2 * i;
                match c {
                    0 if (top..top + py).contains(&y) => 2,
                    4 if (top..top + py).contains(&(y + shift)) => 3,
                    _ => 0,
                }
            };
            (7 * p + 6 * g, top + py + mmy(1.0), Box::new(f))
        }
        "orient" => {
            // A 20 mm tall letter "F" (stroke 4 mm) in image coordinates:
            // stem on the left (x small), top bar at the top (y small).
            // Seeing how it reads on the film tells us the mirroring.
            let (wd, ht, st) = (mm(14.0), mmy(20.0), (mm(4.0), mmy(4.0)));
            let f = move |c: u32, x: u32, y: u32| -> u8 {
                if c != 0 {
                    return 0;
                }
                let stem = x < st.0;
                let top = y < st.1;
                let mid = (ht * 2 / 5..ht * 2 / 5 + st.1).contains(&y) && x < wd * 3 / 4;
                if stem || top || mid { 2 } else { 0 }
            };
            (wd, ht, Box::new(f))
        }
        _ => anyhow::bail!("--pattern must be square, colors, white-offset or orient"),
    };
    let row_bytes = JobHeader::row_bytes_for(width, 2);
    let header = JobHeader {
        dpi_x: 720,
        dpi_y: 1440,
        row_bytes,
        rows,
        width_px: width,
        width_m: width as f32 / 720.0 * 0.0254,
        channels: 5,
        bits: 2,
        passes: 8,
        vsd: 2,
    };
    let mut data = vec![0u8; (row_bytes * rows * 5) as usize];
    for y in 0..rows {
        for c in 0..5u32 {
            let start = ((y * 5 + c) * row_bytes) as usize;
            let row = &mut data[start..start + row_bytes as usize];
            for x in 0..width {
                let val = f(c, x, y);
                if val != 0 {
                    row[(x / 4) as usize] |= val << (6 - 2 * (x % 4));
                }
            }
        }
    }
    let shift = if pattern == "white-offset" {
        0
    } else {
        white_shift
    };
    opendtf_protocol::job::shift_channel_up(&header, &mut data, 4, shift);
    let job = Job {
        header,
        data: &data,
    };
    let t = std::time::Instant::now();
    let mut passes = weave::encode_with(&job, params);
    let origin = opendtf_protocol::pass::margin_mm_to_origin(margin_mm);
    for p in &mut passes {
        p.pass.origin = origin;
    }
    let feeds = weave::feed_steps(params, &passes);
    println!(
        "weave: {pattern} {width} x {rows} px, white {white_volume}, feather {} ({}-row step), {} -> {} passes (n {}..{}), encoded in {} ms",
        params.effective_step(),
        params.step_rows(),
        params.direction,
        passes.len(),
        passes.first().map(|p| p.n).unwrap_or(0),
        passes.last().map(|p| p.n).unwrap_or(0),
        t.elapsed().as_millis()
    );
    let (profile, warning) = opendtf_protocol::profile::PrinterProfile::load();
    if let Some(w) = warning {
        println!("WARNING: {w}");
    }
    let limits = profile.limits();
    let max_target = passes
        .iter()
        .flat_map(|p| [p.pass.pre_roll(), p.pass.run_out()])
        .max()
        .unwrap_or(0);
    println!(
        "largest carriage target {max_target} (carriage travel limit {}, from {})",
        limits.max_target,
        opendtf_protocol::profile::PrinterProfile::default_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "the default".into())
    );
    let geometry: Vec<opendtf_protocol::pass::Pass> = passes.iter().map(|p| p.pass).collect();
    opendtf_usb::one_pass::validate_job_dir(&geometry, &feeds, &limits, params.direction)?;
    let total_feed: u32 = feeds.iter().sum();
    println!(
        "film feed total {total_feed} steps ({:.1} mm); largest pass {} columns",
        total_feed as f64 / opendtf_protocol::motion::Y_STEPS_PER_MM,
        passes.iter().map(|p| p.pass.columns()).max().unwrap_or(0)
    );
    if auto_cut {
        println!("then the automatic cutter: film +100 mm, cut, film -60 mm");
    }
    let ctl = opendtf_usb::control::JobControl::new();
    let run = |p: &mut opendtf_usb::printer::Printer, log: &mut dyn FnMut(&str)| -> Result<()> {
        let mut it = passes.iter().map(|w| (w.pass, w.buf.clone()));
        let mut next = || it.next();
        p.print_stream_dir(&geometry, &feeds, &mut next, log, &ctl, params.direction)?;
        if auto_cut {
            p.cut(log, &ctl)?;
        }
        Ok(())
    };
    if !live {
        println!("DRY RUN on a simulated printer (no USB):");
        let (mut p, sim) = opendtf_usb::sim_wire::sim_printer(limits.max_target);
        run(&mut p, &mut |_| {})?;
        std::mem::drop(p);
        let s = sim.lock().map_err(|_| anyhow::anyhow!("simulator lock"))?;
        anyhow::ensure!(
            s.violations.is_empty(),
            "the simulator saw rule breaks: {:?}",
            s.violations
        );
        s.safe_at_rest().map_err(anyhow::Error::msg)?;
        println!(
            "simulated: {} passes fired ({} away), {} feeds, {} reverse, {:.1} s on the virtual clock",
            s.passes_done.len(),
            s.passes_done.iter().filter(|a| a.away).count(),
            s.feeds.len(),
            s.reverse_feeds.len(),
            s.t as f64 / 1000.0
        );
        println!("dry run. Re-run with --i-am-at-the-printer to print.");
        return Ok(());
    }
    let mut p = opendtf_usb::printer::Printer::open()?;
    run(&mut p, &mut |l| println!("  {l}"))?;
    println!("done: {} passes printed and carriage parked", passes.len());
    Ok(())
}

/// `opendtf travel-test`: see the command help and `opendtf_usb::travel`.
fn travel_test(to: i32, step: i32, from: Option<i32>, live: bool) -> Result<()> {
    use opendtf_protocol::profile::PrinterProfile;
    use opendtf_usb::travel::{self, sim::SimCarriage};
    let path =
        PrinterProfile::default_path().context("no home directory for the printer profile")?;
    let key = opendtf_protocol::profile::selected_key();
    let current = opendtf_protocol::profile::PrinterFile::load_from(&path)
        .map_err(anyhow::Error::msg)?
        .get(&key);
    println!(
        "printer profile {} [{key}]: max_travel {} (effective {})",
        path.display(),
        current.max_travel,
        current.effective_max_travel()
    );
    let mut log = |l: &str| println!("  {l}");
    if !live {
        println!("DRY RUN on a simulated carriage at home with no end sensor (no USB):");
        let mut sim = SimCarriage::at_home(None);
        let out = travel::run_travel_test(&mut sim, from, to, step, &mut log)
            .map_err(anyhow::Error::msg)?;
        println!(
            "would save max_travel = {:?} (last clear {:?}). Nothing saved.",
            out.max_travel, out.last_clear
        );
        println!(
            "Re-run with --i-am-at-the-printer (printer started, carriage at home, cover closed). \
             If the end sensor trips, the printer latches until you power-cycle it."
        );
        return Ok(());
    }
    let mut p = opendtf_usb::printer::Printer::open()?;
    let out =
        travel::run_travel_test(&mut p, from, to, step, &mut log).map_err(anyhow::Error::msg)?;
    drop(p);
    if let Some(s) = &out.stopped {
        println!("stopped early: {s}");
    } else {
        println!("reached {to} with no sign of the end sensor");
    }
    match out.max_travel {
        Some(m) => {
            // This printer's other values (the feed calibration) and every
            // other printer's are kept.
            let new = PrinterProfile::update_at(&path, &key, |p| p.max_travel = m)
                .map_err(anyhow::Error::msg)?;
            println!(
                "last clear position {}; saved max_travel = {m} (effective {}) to {}",
                out.last_clear.unwrap_or_default(),
                new.effective_max_travel(),
                path.display()
            );
        }
        None => println!("no position was cleared: profile unchanged"),
    }
    if let Err(e) = &out.returned {
        println!(
            "WARNING: could not bring the carriage home: {e}\n\
             Power-cycle the printer, run `opendtf init`, then check `opendtf position`."
        );
    }
    Ok(())
}

fn end_probe(from: i32, to: i32, live: bool) -> Result<()> {
    use opendtf_usb::travel::{self, sim::SimCarriage};
    let mut log = |l: &str| println!("  {l}");
    let out = if live {
        let mut p = opendtf_usb::printer::Printer::open()?;
        travel::run_end_probe_to(&mut p, from, to, &mut log).map_err(anyhow::Error::msg)?
    } else {
        println!("DRY RUN on a simulated carriage with its sensor at 13 950 (no USB):");
        let mut sim = SimCarriage::at_home(Some(13_950));
        travel::run_end_probe_to(&mut sim, from, to, &mut log).map_err(anyhow::Error::msg)?
    };
    println!("last clear: {:?}", out.last_clear);
    match &out.tripped {
        Some((at, why)) => println!("tripped at {at}: {why}"),
        None => println!("reached {to} with nothing tripping"),
    }
    println!(
        "0x400F after the stop: {:?}",
        out.status_after.map(|v| format!("{v:#04x}"))
    );
    match &out.returned {
        Ok(()) => println!("home and capped"),
        Err(e) => println!(
            "could not go home: {e}\nPower-cycle the printer, then: opendtf init && opendtf jog --home-and-cap --i-am-at-the-printer"
        ),
    }
    println!("Nothing was saved.");
    Ok(())
}

#[derive(Clone, Copy)]
enum Maint {
    Clean,
    LoadInk,
    TrayTest(u32),
    WhiteLoop,
    WhiteTiming(opendtf_usb::maint::WhiteTiming),
}

/// Head cleaning, load ink, tray test. Without `live`, the operation runs on
/// the simulated printer (`opendtf_usb::maint::sim`, no USB) and prints every
/// planned step and the safety summary.
fn maintenance(op: Maint, live: bool) -> Result<()> {
    use opendtf_usb::maint::{self, MaintIo, sim::Sim};
    let name = match op {
        Maint::Clean => "head cleaning".to_string(),
        Maint::LoadInk => "load ink".to_string(),
        Maint::TrayTest(h) => format!("tray test at {h} (no pump)"),
        Maint::WhiteLoop => "white-ink circulation restart (no pump, no moves)".to_string(),
        Maint::WhiteTiming(t) => format!(
            "white-ink timing: stir {} s every {} min, circulate {} s every {} min (no pump, no moves)",
            t.stir_for_s, t.stir_every_min, t.loop_for_s, t.loop_every_min
        ),
    };
    let run = |io: &mut dyn MaintIo, log: &mut dyn FnMut(&str)| match op {
        Maint::Clean => maint::clean(io, log),
        Maint::LoadInk => maint::load_ink(io, log),
        Maint::TrayTest(h) => maint::tray_test(io, h, log),
        Maint::WhiteLoop => maint::white_loop_restart(io, log),
        Maint::WhiteTiming(t) => maint::white_timing_set(io, t, log),
    };
    let mut log = |l: &str| println!("  {l}");
    if !live {
        println!("DRY RUN of {name} on a simulated printer (capped, carriage at home; no USB):");
        let mut sim = Sim::capped();
        let r = run(&mut sim, &mut log);
        println!(
            "simulated: {:.1} s, {} writes; pump runs {:?} ms (total {} ms, limit {} ms); \
             tray max {}; carriage {:.0}..{:.0} counts; capped at the end: {}",
            sim.t as f64 / 1000.0,
            sim.writes.len(),
            sim.pump_runs,
            sim.pump_total(),
            maint::PUMP_MAX_TOTAL_MS,
            sim.max_tray,
            sim.x_min,
            sim.x_max,
            sim.capped_now()
        );
        r?;
        anyhow::ensure!(
            sim.violations.is_empty(),
            "the simulator saw rule breaks: {:?}",
            sim.violations
        );
        println!("Re-run with --i-am-at-the-printer to run it on the printer.");
        return Ok(());
    }
    println!("{name}: opening the printer");
    let mut p = opendtf_usb::printer::Printer::open()?;
    let r = match op {
        Maint::Clean => p.clean(&mut log),
        Maint::LoadInk => p.load_ink(&mut log),
        Maint::TrayTest(h) => p.tray_test(h, &mut log),
        Maint::WhiteLoop => p.white_loop_restart(&mut log),
        Maint::WhiteTiming(t) => p.white_timing_set(t, &mut log),
    };
    drop(p);
    r?;
    println!("done: {name}, head capped");
    Ok(())
}

/// `opendtf watch-keys`: see [`Cmd::WatchKeys`].
fn watch_keys(seconds: u64, every_ms: u64, ack: bool, extra: Vec<u16>) -> anyhow::Result<()> {
    use opendtf_protocol::display::centred;
    use opendtf_usb::keys::{
        CUT_LEVEL_BIT, CUT_LEVEL_REG, CUT_SWITCH_BIT, CUT_SWITCH_REG, KEY_IDLE, KEY_REG, Key,
        is_key_code,
    };
    use std::time::{Duration, Instant};
    let mut addrs = vec![KEY_REG, 0x4008, CUT_SWITCH_REG, CUT_LEVEL_REG];
    for a in extra {
        if !addrs.contains(&a) {
            addrs.push(a);
        }
    }
    let lines = [
        centred("Ready"),
        centred("Key test"),
        String::new(),
        centred(if ack {
            "(acknowledging)"
        } else {
            "(read-only)"
        }),
    ];
    let every = Duration::from_millis(every_ms.max(10));
    let mut p = opendtf_usb::printer::Printer::open()?;
    let drained = p.drain();
    p.show([&lines[0], &lines[1], &lines[2], &lines[3]])?;
    let start = Instant::now();
    let end = start + Duration::from_secs(seconds);
    let mut last: Option<Vec<u8>> = None;
    let mut last_panel: Option<Vec<u8>> = None;
    let mut beat = Instant::now();
    let mut acks = 0u32;
    println!(
        "watching {} every {} ms for {seconds} s (drained {drained} stale replies), {}. \
         Press one key at a time.",
        addrs
            .iter()
            .map(|a| format!("{a:04x}"))
            .collect::<Vec<_>>()
            .join(" "),
        every.as_millis(),
        if ack {
            "ACKNOWLEDGING keys (4008=15, 4008=11)"
        } else {
            "read-only (no register writes)"
        }
    );
    let describe = |v: u8| -> String {
        match Key::decode(v) {
            Some(k) => format!("key {} ({v:#04x})", k.name()),
            None if v == KEY_IDLE => format!("idle ({v:#04x})"),
            None if is_key_code(v) => format!("unknown key code {v:#04x}"),
            None => format!("not a key code: {v:#04x}"),
        }
    };
    while Instant::now() < end {
        let t = start.elapsed().as_secs_f32();
        match p.read(&addrs) {
            Ok(v) => {
                let prev = last.clone();
                match &prev {
                    None => {
                        let all: Vec<String> = addrs
                            .iter()
                            .zip(&v)
                            .map(|(a, x)| format!("{a:04x}={x:02x}"))
                            .collect();
                        println!("{t:7.2}s  start  {}", all.join(" "));
                        println!("{t:7.2}s  400d   {}", describe(v[0]));
                    }
                    Some(prev) => {
                        let ch: Vec<String> = addrs
                            .iter()
                            .zip(prev.iter().zip(&v))
                            .filter(|(_, (a, b))| a != b)
                            .map(|(a, (x, y))| format!("{a:04x} {x:02x}->{y:02x}"))
                            .collect();
                        if !ch.is_empty() {
                            println!("{t:7.2}s  change {}", ch.join("  "));
                        }
                        if prev[0] != v[0] {
                            println!("{t:7.2}s  400d   {}", describe(v[0]));
                        }
                    }
                }
                // The cut switch bits, whenever either changes.
                let cut = (v[2] & CUT_SWITCH_BIT != 0, v[3] & CUT_LEVEL_BIT != 0);
                let was = prev
                    .as_ref()
                    .map(|p| (p[2] & CUT_SWITCH_BIT != 0, p[3] & CUT_LEVEL_BIT != 0));
                if was != Some(cut) {
                    println!(
                        "{t:7.2}s  cut switch: 4a0d bit 5 = {}  40b3 bit 4 = {}",
                        cut.0 as u8, cut.1 as u8
                    );
                }
                if ack && is_key_code(v[0]) {
                    match p.ack_key() {
                        Ok(()) => {
                            acks += 1;
                            let after = p.read(&[KEY_REG]).map(|r| describe(r[0]));
                            println!(
                                "{t:7.2}s  ack #{acks} (4008=15, 4008=11); 400d now {}",
                                after.unwrap_or_else(|e| format!("unreadable: {e}"))
                            );
                        }
                        Err(e) => println!("{t:7.2}s  ack failed: {e}"),
                    }
                }
                last = Some(v);
            }
            Err(e) => println!("{t:7.2}s  unexpected reply: {e}"),
        }
        // The front panel's status, as the vendor driver polls it about four
        // times a second: vendor control IN 0xED, wValue 0x001E, wIndex 0x1000,
        // 17 bytes (capture 006).
        match p.board_mut().control(
            [0xC0, 0xED, 0x1E, 0x00, 0x00, 0x10, 0x11, 0x00],
            &[],
            Duration::from_millis(200),
        ) {
            Ok(r) => {
                if last_panel.as_ref() != Some(&r) {
                    println!("{t:7.2}s  panel  {}", hex_bytes(&r));
                    last_panel = Some(r);
                }
            }
            Err(e) => println!("{t:7.2}s  panel read failed: {e}"),
        }
        // Anything the board queued on its own (not an answer to a read).
        while let Ok(r) = p.board_mut().bulk_in(
            opendtf_usb::printer::EP_CMD_IN,
            512,
            Duration::from_millis(5),
        ) {
            if r.is_empty() {
                break;
            }
            println!("{t:7.2}s  unsolicited {:02x?}", r);
        }
        if beat.elapsed() >= Duration::from_secs(3) {
            p.panel_heartbeat()?;
            p.show([&lines[0], &lines[1], &lines[2], &lines[3]])?;
            beat = Instant::now();
        }
        std::thread::sleep(every);
    }
    println!("done ({acks} acknowledges)");
    Ok(())
}

fn hex_bytes(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

struct PrintSystemArgs {
    file: Option<PathBuf>,
    ruler: Option<f32>,
    width: Option<String>,
    profile: String,
    paper: Option<String>,
    margin: Option<f32>,
    dpi: Option<u32>,
    mirror: bool,
    no_mirror: bool,
    icc: Option<PathBuf>,
    intent: String,
    tile: bool,
    copies: u32,
    printer: Option<String>,
    list: bool,
    out: PathBuf,
    send: bool,
    to_file: Option<PathBuf>,
}

/// A length like `4in` or `100mm` (`10cm` is accepted too), in inches.
fn parse_length_in(s: &str) -> Option<f32> {
    let t = s.trim().to_ascii_lowercase();
    let (v, k) = if let Some(v) = t.strip_suffix("mm") {
        (v, 1.0 / 25.4)
    } else if let Some(v) = t.strip_suffix("cm") {
        (v, 1.0 / 2.54)
    } else if let Some(v) = t.strip_suffix("in") {
        (v, 1.0)
    } else {
        (t.as_str(), 1.0)
    };
    let v: f32 = v.trim().parse().ok()?;
    (v.is_finite() && v > 0.0).then_some(v * k)
}

/// The page setup from a system profile and the command line.
fn system_setup(a: &PrintSystemArgs) -> Result<opendtf_rip::sysprint::PageSetup> {
    use opendtf_protocol::{paper::Paper, printers};
    use opendtf_rip::color::{IccProfile, Intent};
    let prof = printers::system_built_in()
        .iter()
        .find(|p| p.id == a.profile)
        .with_context(|| {
            format!(
                "no system profile {:?} (see opendtf profile list)",
                a.profile
            )
        })?;
    let paper = match &a.paper {
        Some(p) => Paper::parse(p).with_context(|| format!("paper {p:?}"))?,
        None => prof.paper,
    };
    let margin_in = a.margin.unwrap_or(prof.margin_in);
    if !(0.0..=printers::SYSTEM_MARGIN_MAX_IN).contains(&margin_in) {
        bail!(
            "margin {margin_in} in: 0 to {} in",
            printers::SYSTEM_MARGIN_MAX_IN
        );
    }
    let dpi = a.dpi.unwrap_or(prof.dpi);
    if !printers::SYSTEM_DPI.contains(&dpi) {
        bail!("dpi {dpi}: use 300, 600 or 720");
    }
    let intent = match a.intent.as_str() {
        "perceptual" => Intent::Perceptual,
        "relative" | "relative-colorimetric" => Intent::RelativeColorimetric,
        o => bail!("intent {o:?}: perceptual or relative"),
    };
    let output = match &a.icc {
        Some(p) => Some((
            std::sync::Arc::new(
                IccProfile::load(p).with_context(|| format!("loading {}", p.display()))?,
            ),
            intent,
        )),
        None => None,
    };
    Ok(opendtf_rip::sysprint::PageSetup {
        paper,
        margin_in,
        dpi,
        mirror: (prof.mirror || a.mirror) && !a.no_mirror,
        tile: a.tile,
        output,
    })
}

/// `opendtf print-system`.
fn print_system(a: PrintSystemArgs) -> Result<()> {
    use opendtf_rip::export::{Canvas, Placement};
    use opendtf_rip::sysprint::{self, os};
    if a.list {
        let ps = os::printers().map_err(anyhow::Error::msg)?;
        if ps.is_empty() {
            println!("no printers set up on this computer");
        }
        for p in ps {
            println!("{}{}", p.name, if p.default { "  (default)" } else { "" });
        }
        return Ok(());
    }
    let setup = system_setup(&a)?;
    let (canvas, stem) = match (&a.file, a.ruler) {
        (None, Some(mm)) => {
            if !(5.0..=250.0).contains(&mm) {
                bail!("--ruler {mm}: 5 to 250 mm");
            }
            (
                sysprint::ruler_square(mm, setup.dpi),
                format!("ruler-{mm}mm"),
            )
        }
        (Some(f), None) => {
            let img = image::open(f)
                .with_context(|| format!("reading {}", f.display()))?
                .to_rgba8();
            let (iw, ih) = img.dimensions();
            let w_in = match &a.width {
                Some(w) => parse_length_in(w).with_context(|| format!("width {w:?}"))?,
                None => iw as f32 / 300.0,
            };
            let h_in = w_in * ih as f32 / iw.max(1) as f32;
            let px = |v: f32| ((v as f64 * setup.dpi as f64).round() as u32).max(1);
            let (w, h) = (px(w_in), px(h_in));
            let mut c = Canvas::new(w, h, setup.dpi);
            c.items.push(Placement {
                image: std::sync::Arc::new(img),
                x: 0,
                y: 0,
                w,
                h,
                dots: false,
            });
            let stem = f
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "print".into());
            (c, stem)
        }
        _ => bail!("give an image file or --ruler <mm> (not both)"),
    };
    let files = sysprint::write_job(&canvas, &setup, &a.out, &stem).map_err(anyhow::Error::msg)?;
    println!(
        "{}: {} page(s), {}, {:.2} in margins, {} dpi, {}{}, at 100%",
        files.pdf.display(),
        files.pages,
        setup.paper.label(),
        setup.margin_in,
        setup.dpi,
        if setup.mirror {
            "mirrored"
        } else {
            "not mirrored"
        },
        match &setup.output {
            Some((p, i)) => format!(", {} ({})", p.name, i.name()),
            None => ", sRGB".into(),
        }
    );
    let how = match (&a.to_file, a.send) {
        (Some(f), _) => os::Send::ToFile(f.clone()),
        (None, true) => os::Send::Print,
        (None, false) => os::Send::DryRun,
    };
    let printer = match &a.printer {
        Some(p) => p.clone(),
        None => os::printers()
            .ok()
            .and_then(|v| v.into_iter().find(|p| p.default).map(|p| p.name))
            .unwrap_or_default(),
    };
    if printer.is_empty() && how != os::Send::DryRun {
        bail!("no default printer: pass --printer (see --list)");
    }
    let job = os::Job {
        printer: if printer.is_empty() {
            "<default printer>".into()
        } else {
            printer
        },
        title: stem,
        copies: a.copies,
        driver: os::DriverSettings::default(),
    };
    let sent = os::send(&job, &setup, &canvas, &files, &how).map_err(anyhow::Error::msg)?;
    match how {
        os::Send::DryRun => println!(
            "dry run, nothing sent; --send would run:\n  {}",
            sent.command
        ),
        _ => println!("sent: {}\n  {}", sent.command, sent.output.trim()),
    }
    Ok(())
}

/// `opendtf profile check` / `list`.
fn profile_cmd(cmd: ProfileCmd) -> Result<()> {
    use opendtf_protocol::printers;
    match cmd {
        ProfileCmd::Check { file } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let (out, ok) = profile_check_text(&text);
            print!("{out}");
            if !ok {
                bail!("{}: not usable", file.display());
            }
            Ok(())
        }
        ProfileCmd::List => {
            for p in printers::built_in() {
                println!(
                    "{:<12} {:<22} {:<13} {} {}",
                    p.key,
                    p.name,
                    p.status.label(),
                    p.backend.id,
                    p.version
                );
            }
            for p in printers::system_built_in() {
                println!(
                    "{:<12} {:<22} {:<13} {} {}",
                    p.key,
                    p.name,
                    "-",
                    printers::SYSTEM_BACKEND,
                    p.version
                );
            }
            Ok(())
        }
    }
}

/// The check's report and whether the profile is usable (as a loaded file
/// it would always be Alpha).
fn profile_check_text(text: &str) -> (String, bool) {
    use opendtf_protocol::printers::{self, Status};
    match printers::check_any(text, Some("file")) {
        Ok((p, notes)) => {
            let mut out = printers::report(&notes);
            match p.status() {
                // A printer on the computer's own driver: no status.
                None => out.push_str("OK: usable\n"),
                Some(st) => {
                    let as_status = match st {
                        Status::Alpha => "ALPHA".to_string(),
                        s => format!(
                            "{} once shipped built in; as a loaded file, ALPHA",
                            s.label().to_uppercase()
                        ),
                    };
                    out.push_str(&format!("OK: usable as {as_status}\n"));
                }
            }
            (out, true)
        }
        Err(notes) => {
            let mut out = printers::report(&notes);
            out.push_str("NOT USABLE: fix the ✕ lines\n");
            (out, false)
        }
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn the_check_prints_marks_and_a_verdict() {
        let ok = include_str!("../../../profiles/lancelot-m1630.toml");
        let (out, usable) = profile_check_text(ok);
        assert!(usable, "{out}");
        assert!(out.contains("✓ backend wly-fx3 found"), "{out}");
        assert!(out.contains("! cutter not present"), "{out}");
        assert!(out.ends_with("OK: usable as ALPHA\n"), "{out}");
        let bad = ok.replacen("bit = 0x08", "bit = 0x10", 1);
        let (out, usable) = profile_check_text(&bad);
        assert!(!usable);
        assert!(out.contains("✕ pump.bit 0x10"), "{out}");
        assert!(out.ends_with("NOT USABLE: fix the ✕ lines\n"), "{out}");
    }

    #[test]
    fn the_check_reads_system_profiles_too() {
        let ok = include_str!("../../../profiles/system-printer.toml");
        let (out, usable) = profile_check_text(ok);
        assert!(usable, "{out}");
        assert!(out.contains("✓ backend system"), "{out}");
        assert!(out.contains("! no output ICC profile"), "{out}");
        assert!(out.ends_with("OK: usable\n"), "no status: {out}");
        let bad = ok.replacen("dpi = 300", "dpi = 1440", 1);
        let (out, usable) = profile_check_text(&bad);
        assert!(!usable);
        assert!(out.contains("✕ page.dpi 1440"), "{out}");
    }

    #[test]
    fn lengths_read_in_any_unit() {
        assert_eq!(parse_length_in("4in"), Some(4.0));
        assert_eq!(parse_length_in("4"), Some(4.0));
        assert!((parse_length_in("100mm").unwrap() - 3.937).abs() < 1e-3);
        assert!((parse_length_in("2.54cm").unwrap() - 1.0).abs() < 1e-5);
        assert_eq!(parse_length_in("-1in"), None);
    }
}
