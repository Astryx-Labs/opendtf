//! Handing pages to the computer's printer driver.
//!
//! **macOS and Linux (CUPS).** Printers come from `lpstat -l -p -d` (their
//! state and `printer-state-reasons` alerts too); a job is
//! `lp -d <printer> -n <copies> -t <title> -o media=<size> -o
//! print-scaling=none -- <file.pdf>`. `media` takes a standard name
//! (`Letter`, `A4`) or `Custom.WIDTHxLENGTHin` (CUPS "Command-Line Printing
//! and Options", <https://www.cups.org/doc/options.html>, which also gives
//! `lpstat -p -d`). `fit-to-page` is never passed, so CUPS keeps "the size
//! specified in the file" (same page). `print-scaling=none` is the IPP job
//! attribute of PWG 5100.13 (IPP Job Extensions) that driverless and IPP
//! Everywhere queues honor; queues that don't know it ignore it.
//!
//! **Windows.** Printers come from `EnumPrintersW`, and the rendered pages go
//! (`EnumPrintersW` level 2, with each one's status bits), and the rendered
//! pages go straight to the driver through GDI at 100% ([`opendtf_win::print`]: the
//! paper set in the `DEVMODEW`, each page placed from the paper's corner with
//! `GetDeviceCaps`, refused if it falls outside the printable area). No
//! files are needed; a dry run still writes the PDF to look at.
//!
//! The driver's own settings chosen in Settings ([`super::driver`]) go
//! with every job: `-o KEY=VALUE` for CUPS, the saved `DEVMODEW` on Windows.
//!
//! Every send has a dry run ([`Send::DryRun`]) that only says what it would
//! do.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use opendtf_protocol::paper::Paper;
use opendtf_win::driver::DevMode;
use opendtf_win::print as win;

use super::{Canvas, JobFiles, PageSetup};

/// A printer the computer knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPrinter {
    /// The id used to print (the CUPS queue name, or the Windows printer
    /// name).
    pub name: String,
    /// The name people know it by (CUPS `Description:`; on Windows the
    /// printer name). Never empty.
    pub description: String,
    pub default: bool,
    pub state: PrinterState,
}

/// What the computer says about a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrinterState {
    Ready,
    Printing,
    NoPaper,
    /// Off, offline, paused or disabled.
    Off,
    /// A jam, an open cover, out of ink, or another error.
    Attention,
    #[default]
    Unknown,
}

impl PrinterState {
    pub fn label(self) -> &'static str {
        match self {
            PrinterState::Ready => "ready",
            PrinterState::Printing => "printing",
            PrinterState::NoPaper => "no paper",
            PrinterState::Off => "off",
            PrinterState::Attention => "needs attention",
            PrinterState::Unknown => "unknown",
        }
    }

    /// From Windows' `PRINTER_INFO_2W` `Status` bits and `Attributes`.
    pub fn from_windows(status: u32, attributes: u32) -> Self {
        // PRINTER_STATUS_* and PRINTER_ATTRIBUTE_WORK_OFFLINE (winspool.h).
        const PAUSED: u32 = 0x1;
        const ERROR: u32 = 0x2;
        const PAPER_JAM: u32 = 0x8;
        const PAPER_OUT: u32 = 0x10;
        const PAPER_PROBLEM: u32 = 0x40;
        const OFFLINE: u32 = 0x80;
        const PRINTING: u32 = 0x400;
        const NOT_AVAILABLE: u32 = 0x1000;
        const NO_TONER: u32 = 0x40000;
        const USER_INTERVENTION: u32 = 0x10_0000;
        const DOOR_OPEN: u32 = 0x40_0000;
        const WORK_OFFLINE: u32 = 0x400;
        if status & (PAPER_OUT | PAPER_PROBLEM) != 0 {
            PrinterState::NoPaper
        } else if status & (OFFLINE | NOT_AVAILABLE | PAUSED) != 0 || attributes & WORK_OFFLINE != 0
        {
            PrinterState::Off
        } else if status & (ERROR | PAPER_JAM | NO_TONER | USER_INTERVENTION | DOOR_OPEN) != 0 {
            PrinterState::Attention
        } else if status & PRINTING != 0 {
            PrinterState::Printing
        } else {
            PrinterState::Ready
        }
    }
}

/// What a job asks the driver for.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub printer: String,
    pub title: String,
    pub copies: u32,
    pub driver: DriverSettings,
}

/// The driver settings saved for a printer (only those changed).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DriverSettings {
    /// CUPS option → choice; on Windows `dmMediaType` and `dmPrintQuality`.
    pub options: BTreeMap<String, String>,
    /// Windows: the DEVMODE from the driver's own window.
    pub devmode: Option<DevMode>,
}

/// Run it, or only say what would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Send {
    DryRun,
    Print,
    /// Windows only: the driver writes the job into this file instead of
    /// printing it (`DOCINFOW.lpszOutput`; with "Microsoft Print to PDF",
    /// a PDF).
    ToFile(PathBuf),
}

// ── CUPS ──────────────────────────────────────────────────────────────

/// Printers from `lpstat -l -p -d` output: each `printer NAME is idle.` /
/// `now printing` / `disabled` line, and the IPP `printer-state-reasons` on
/// its `Alerts:` line (`media-empty`, `media-needed`, `offline-report`, …).
pub fn parse_lpstat(out: &str) -> Vec<SystemPrinter> {
    let default = out.lines().find_map(|l| {
        l.strip_prefix("system default destination: ")
            .map(|d| d.trim().to_string())
    });
    let mut v: Vec<SystemPrinter> = Vec::new();
    for l in out.lines() {
        if let Some(rest) = l.strip_prefix("printer ") {
            let Some(name) = rest.split_whitespace().next() else {
                continue;
            };
            let after = &rest[name.len()..];
            let state = if after.contains("disabled") {
                PrinterState::Off
            } else if after.contains("now printing") {
                PrinterState::Printing
            } else if after.contains("is idle") {
                PrinterState::Ready
            } else {
                PrinterState::Unknown
            };
            if v.iter().all(|p| p.name != name) {
                v.push(SystemPrinter {
                    name: name.to_string(),
                    description: name.to_string(),
                    default: default.as_deref() == Some(name),
                    state,
                });
            }
        } else if let Some(d) = l.trim().strip_prefix("Description:")
            && let Some(p) = v.last_mut()
            && !d.trim().is_empty()
        {
            p.description = d.trim().to_string();
        } else if let Some(alerts) = l.trim().strip_prefix("Alerts:")
            && let Some(p) = v.last_mut()
            && p.state != PrinterState::Off
        {
            let a = alerts.to_ascii_lowercase();
            if a.contains("media-empty") || a.contains("media-needed") {
                p.state = PrinterState::NoPaper;
            } else if a.contains("offline") || a.contains("shutdown") {
                p.state = PrinterState::Off;
            } else if a.contains("jam")
                || a.contains("door-open")
                || a.contains("cover-open")
                || a.contains("marker-supply-empty")
            {
                p.state = PrinterState::Attention;
            }
        }
    }
    v
}

/// The request id in `lp`'s answer ("request id is QUEUE-29 (1 file(s))").
pub fn request_id(lp_output: &str) -> Option<String> {
    let rest = lp_output.split("request id is ").nth(1)?;
    rest.split_whitespace().next().map(str::to_string)
}

/// Whether `lpstat -o QUEUE` output still lists the job `id`.
pub fn job_listed(lpstat_o: &str, id: &str) -> bool {
    lpstat_o
        .lines()
        .any(|l| l.split_whitespace().next() == Some(id))
}

/// Whether the CUPS job `id` is still in `queue` (`lpstat -o QUEUE`). An
/// error reads as gone, so a watcher never waits forever.
pub fn job_waiting(queue: &str, id: &str) -> bool {
    if cfg!(windows) {
        return false;
    }
    let mut c = Command::new("lpstat");
    c.args(["-o", queue]).env("LC_ALL", "C");
    run(c).is_ok_and(|o| job_listed(&o, id))
}

/// The default paper in `lpoptions -p QUEUE` output (`media=iso_a4_…`,
/// `PageSize=A4`, `media=na_letter_…`), when it's A4 or Letter.
pub fn parse_default_paper(lpoptions: &str) -> Option<Paper> {
    lpoptions.split_whitespace().find_map(|t| {
        let v = t
            .strip_prefix("media=")
            .or_else(|| t.strip_prefix("PageSize="))?
            .to_ascii_lowercase();
        if v.contains("a4") {
            Some(Paper::A4)
        } else if v.contains("letter") {
            Some(Paper::Letter)
        } else {
            None
        }
    })
}

/// A CUPS queue's default paper (`lpoptions -p QUEUE`), when it's A4 or
/// Letter. `None` on Windows or when CUPS doesn't say.
pub fn default_paper(queue: &str) -> Option<Paper> {
    if cfg!(windows) {
        return None;
    }
    let mut c = Command::new("lpoptions");
    c.args(["-p", queue]).env("LC_ALL", "C");
    run(c).ok().and_then(|o| parse_default_paper(&o))
}

/// The `lp` arguments for a job.
pub fn lp_args(job: &Job, paper: Paper, pdf: &Path) -> Vec<String> {
    [
        "-d".into(),
        job.printer.clone(),
        "-n".into(),
        job.copies.max(1).to_string(),
        "-t".into(),
        job.title.clone(),
        "-o".into(),
        format!("media={}", paper.cups_media()),
        "-o".into(),
        "print-scaling=none".into(),
    ]
    .into_iter()
    .chain(
        super::driver::lp_options(&job.driver.options)
            .into_iter()
            .flat_map(|o| ["-o".to_string(), o]),
    )
    .chain(["--".into(), pdf.display().to_string()])
    .collect()
}

fn run(mut c: Command) -> Result<String, String> {
    let out = c.output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        Ok(text)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        Err(format!("{} ({})", line.trim(), out.status))
    }
}

// ── Windows ───────────────────────────────────────────────────────────

/// The paper as GDI asks for it.
pub fn win_paper(p: Paper) -> win::PaperRequest {
    match p {
        Paper::Letter => win::PaperRequest::Letter,
        Paper::Legal => win::PaperRequest::Legal,
        Paper::Tabloid => win::PaperRequest::Tabloid,
        Paper::A4 => win::PaperRequest::A4,
        Paper::A3 => win::PaperRequest::A3,
        p => {
            let (w, h) = p.size_in();
            win::PaperRequest::Custom(w, h)
        }
    }
}

// ── either ────────────────────────────────────────────────────────────

/// The printers this computer knows.
pub fn printers() -> Result<Vec<SystemPrinter>, String> {
    if cfg!(windows) {
        win::printers()
            .map(|v| {
                v.into_iter()
                    .map(|p| SystemPrinter {
                        state: PrinterState::from_windows(p.status, p.attributes),
                        description: p.name.clone(),
                        name: p.name,
                        default: p.default,
                    })
                    .collect()
            })
            .map_err(|e| e.to_string())
    } else {
        let mut c = Command::new("lpstat");
        c.args(["-l", "-p", "-d"]).env("LC_ALL", "C");
        // No printers set up: lpstat exits non-zero; that's an empty list.
        match run(c) {
            Ok(o) => Ok(parse_lpstat(&o)),
            Err(e) if e.contains("No destinations") => Ok(Vec::new()),
            Err(e) => Err(format!("lpstat: {e}")),
        }
    }
}

/// What sending a job does (or did), for the log and a dry run.
#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    /// What runs, readable.
    pub command: String,
    /// `lp`'s "request id is …", or the Windows spooler's job id; empty in
    /// a dry run.
    pub output: String,
}

/// Send a job to the printer (or only describe it). CUPS prints
/// `files.pdf`; Windows renders the pages from `canvas` again, straight to
/// the driver, one at a time.
pub fn send(
    job: &Job,
    setup: &PageSetup,
    canvas: &Canvas,
    files: &JobFiles,
    how: &Send,
) -> Result<Sent, String> {
    if job.printer.trim().is_empty() {
        return Err("no printer chosen".into());
    }
    if cfg!(windows) {
        send_windows(job, setup, canvas, files, how)
    } else {
        if matches!(how, Send::ToFile(_)) {
            return Err(
                "printing into a file goes through a Windows driver; here, the PDF is the file"
                    .into(),
            );
        }
        let args = lp_args(job, setup.paper, &files.pdf);
        let command = format!(
            "lp {}",
            args.iter()
                .map(|a| shell_word(a))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let output = match how {
            Send::DryRun => String::new(),
            _ => {
                let mut c = Command::new("lp");
                c.args(&args);
                run(c).map_err(|e| format!("lp: {e}"))?
            }
        };
        Ok(Sent { command, output })
    }
}

/// What a Windows send does, in words.
pub fn windows_command(job: &Job, setup: &PageSetup, pages: usize, how: &Send) -> String {
    let (w, h) = setup.paper.size_in();
    let to = match how {
        Send::ToFile(f) => format!(" into {}", f.display()),
        _ => String::new(),
    };
    let driver = if job.driver.devmode.is_some() || !job.driver.options.is_empty() {
        ", with the driver settings from Settings"
    } else {
        ""
    };
    format!(
        "GDI: {pages} page(s) × {} cop{} to \"{}\"{to}, {} ({w:.2} × {h:.2} in), at 100% from the \
         paper's corner{driver} (CreateDCW, StartDocW, StretchDIBits, EndDoc)",
        job.copies.max(1),
        if job.copies.max(1) == 1 { "y" } else { "ies" },
        job.printer,
        setup.paper.label(),
    )
}

fn send_windows(
    job: &Job,
    setup: &PageSetup,
    canvas: &Canvas,
    files: &JobFiles,
    how: &Send,
) -> Result<Sent, String> {
    let command = windows_command(job, setup, files.pages, how);
    if *how == Send::DryRun {
        return Ok(Sent {
            command,
            output: String::new(),
        });
    }
    let out = match how {
        Send::ToFile(f) => Some(f.as_path()),
        _ => None,
    };
    let base = super::driver::win_devmode(&job.driver.options, job.driver.devmode.clone(), || {
        opendtf_win::driver::default_devmode(&job.printer).ok()
    });
    let mut doc = win::Doc::start_with(
        &job.printer,
        &job.title,
        win_paper(setup.paper),
        out,
        base.as_ref(),
    )
    .map_err(|e| e.to_string())?;
    for _ in 0..job.copies.max(1) {
        super::each_page(canvas, setup, |_, p| {
            doc.page(&win::PageImage {
                rgb: p.image.as_raw(),
                width_px: p.image.width(),
                height_px: p.image.height(),
                dpi: p.dpi,
                x_in: p.x_in,
                y_in: p.y_in,
            })
            .map_err(|e| e.to_string())
        })?;
    }
    let id = doc.finish().map_err(|e| e.to_string())?;
    Ok(Sent {
        command,
        output: format!("job {id}"),
    })
}

/// A word as a shell would need it (for showing the command).
fn shell_word(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:+,@".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job {
            printer: "EPSON_ET_2800_Series".into(),
            title: "Mug wrap".into(),
            copies: 2,
            driver: DriverSettings::default(),
        }
    }

    #[test]
    fn lpstat_lists_printers_and_the_default() {
        let out = "printer EPSON_ET_2800_Series is idle.  enabled since Fri Dec 26 10:00:00 2026\n\
                   printer Office disabled since Thu Dec 25 09:00:00 2026 -\n\
                   \treason unknown\n\
                   system default destination: EPSON_ET_2800_Series\n";
        let p = parse_lpstat(out);
        assert_eq!(p.len(), 2);
        assert!(p[0].default && p[0].name == "EPSON_ET_2800_Series");
        assert!(!p[1].default && p[1].name == "Office");
        assert!(parse_lpstat("no system default destination\n").is_empty());
    }

    #[test]
    fn lpstat_long_output_gives_each_printers_state() {
        let out = "printer EPSON_ET_2800_Series is idle.  enabled since Fri Dec 26 10:00:00 2026\n\
                   \tForm mounted:\n\
                   \tAlerts: media-empty-error media-needed-error\n\
                   printer Canon_G3070_series now printing Canon_G3070_series-12.  enabled since x\n\
                   \tAlerts: none\n\
                   printer Office disabled since Thu Dec 25 09:00:00 2026 -\n\
                   \tAlerts: offline-report\n\
                   printer Spare is idle.  enabled since x\n\
                   \tAlerts: offline-report\n";
        let p = parse_lpstat(out);
        let st: Vec<_> = p.iter().map(|q| q.state).collect();
        assert_eq!(
            st,
            [
                PrinterState::NoPaper,
                PrinterState::Printing,
                PrinterState::Off,
                PrinterState::Off
            ]
        );
    }

    #[test]
    fn lpstat_gives_the_description_people_know() {
        let out = "printer EPSON_ET_2800_Series now printing EPSON_ET_2800_Series-29.  enabled since x\n\
                   \tForm mounted:\n\
                   \tDescription: EPSON ET-2800 Series\n\
                   \tAlerts: none\n\
                   printer Bare is idle.  enabled since x\n\
                   \tDescription: \n";
        let p = parse_lpstat(out);
        assert_eq!(p[0].name, "EPSON_ET_2800_Series");
        assert_eq!(p[0].description, "EPSON ET-2800 Series");
        assert_eq!(p[0].state, PrinterState::Printing);
        assert_eq!(p[1].description, "Bare", "falls back to the queue name");
        // The same printer a moment later: idle.
        let later = parse_lpstat(
            "printer EPSON_ET_2800_Series is idle.  enabled since x\n\tDescription: EPSON ET-2800 Series\n",
        );
        assert_eq!(later[0].state, PrinterState::Ready);
    }

    #[test]
    fn the_default_paper_reads_from_lpoptions() {
        assert_eq!(
            parse_default_paper("copies=1 media=iso_a4_210x297mm printer-is-shared=false"),
            Some(Paper::A4)
        );
        assert_eq!(
            parse_default_paper("PageSize=Letter sides=one-sided"),
            Some(Paper::Letter)
        );
        assert_eq!(parse_default_paper("media=na_legal_8.5x14in"), None);
        assert_eq!(parse_default_paper(""), None);
    }

    #[test]
    fn lp_request_ids_and_the_queue_listing() {
        assert_eq!(
            request_id("request id is EPSON_ET_2800_Series-29 (1 file(s))\n").as_deref(),
            Some("EPSON_ET_2800_Series-29")
        );
        assert_eq!(request_id("nothing"), None);
        let o = "EPSON_ET_2800_Series-29 owner 120832 Fri Dec 26 23:01:00 2026\n";
        assert!(job_listed(o, "EPSON_ET_2800_Series-29"));
        assert!(!job_listed(o, "EPSON_ET_2800_Series-2"));
        assert!(!job_listed("", "EPSON_ET_2800_Series-29"));
    }

    #[test]
    fn windows_status_bits_read_as_states() {
        assert_eq!(PrinterState::from_windows(0, 0), PrinterState::Ready);
        assert_eq!(PrinterState::from_windows(0x10, 0), PrinterState::NoPaper);
        assert_eq!(PrinterState::from_windows(0x80, 0), PrinterState::Off);
        assert_eq!(PrinterState::from_windows(0, 0x400), PrinterState::Off);
        assert_eq!(PrinterState::from_windows(0x8, 0), PrinterState::Attention);
        assert_eq!(PrinterState::from_windows(0x400, 0), PrinterState::Printing);
        assert_eq!(PrinterState::Unknown.label(), "unknown");
    }

    #[test]
    fn lp_asks_for_the_size_and_no_scaling() {
        let a = lp_args(&job(), Paper::Letter, Path::new("/tmp/a b.pdf"));
        let s = a.join(" ");
        assert!(
            s.contains("-d EPSON_ET_2800_Series -n 2 -t Mug wrap"),
            "{s}"
        );
        assert!(s.contains("-o media=Letter -o print-scaling=none"), "{s}");
        assert!(!s.contains("fit-to-page"));
        assert_eq!(a.last().unwrap(), "/tmp/a b.pdf");
        let a = lp_args(&job(), Paper::Super13x19, Path::new("x.pdf"));
        assert!(a.contains(&"media=Custom.13x19in".to_string()));
    }

    #[test]
    fn lp_sends_the_driver_settings_before_the_file() {
        let mut j = job();
        j.driver.options.insert("EPIJ_CMat".into(), "3".into());
        j.driver.options.insert("EPIJ_Medi".into(), "12".into());
        j.driver.options.insert("MediaType".into(), "12".into());
        let a = lp_args(&j, Paper::Letter, Path::new("/tmp/x.pdf"));
        let s = a.join(" ");
        assert!(
            s.ends_with(
                "-o print-scaling=none -o EPIJ_CMat=3 -o EPIJ_Medi=12 -o MediaType=12 -- /tmp/x.pdf"
            ),
            "{s}"
        );
        let w = windows_command(&j, &PageSetup::sublimation(), 1, &Send::DryRun);
        assert!(w.contains("with the driver settings from Settings"), "{w}");
    }

    #[test]
    fn a_dry_run_runs_nothing_and_shows_the_command() {
        let files = JobFiles {
            pdf: "/tmp/x.pdf".into(),
            pages: 1,
        };
        let setup = PageSetup::sublimation();
        let c = super::super::ruler_square(10.0, 300);
        let s = send(&job(), &setup, &c, &files, &Send::DryRun).unwrap();
        assert!(s.output.is_empty());
        if cfg!(windows) {
            assert!(
                s.command.starts_with("GDI: 1 page(s) × 2 copies"),
                "{}",
                s.command
            );
        } else {
            assert!(
                s.command
                    .starts_with("lp -d EPSON_ET_2800_Series -n 2 -t 'Mug wrap'"),
                "{}",
                s.command
            );
            // Printing into a file is the Windows driver's.
            assert!(send(&job(), &setup, &c, &files, &Send::ToFile("x".into())).is_err());
        }
        let none = Job {
            printer: " ".into(),
            ..job()
        };
        assert!(send(&none, &setup, &c, &files, &Send::DryRun).is_err());
    }

    #[test]
    fn papers_map_to_gdi_sizes() {
        assert_eq!(win_paper(Paper::Letter), win::PaperRequest::Letter);
        assert_eq!(
            win_paper(Paper::Super13x19),
            win::PaperRequest::Custom(13.0, 19.0)
        );
        let w = windows_command(&job(), &PageSetup::sublimation(), 1, &Send::DryRun);
        assert!(
            w.contains("Letter (8.5 × 11 in)") && w.contains("at 100%"),
            "{w}"
        );
    }
}
