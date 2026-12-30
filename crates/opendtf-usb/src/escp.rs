//! Sending an `epson-escp` job ([`opendtf_protocol::escp`]): over the
//! network (raw TCP, port 9100) or over USB on the printer's printer-class
//! interface (bulk OUT 0x04, status on IN 0x85), reusing this crate's USB
//! transport. Nothing else of the M1630's backend is involved.
//!
//! Both senders run the checker first and send nothing unless the job is
//! exactly one well-formed page within the profile's bounds; the USB sender
//! also needs the printer to report itself idle first.

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use opendtf_protocol::escp::{EscpProfile, St2, Summary, check, parse_st2};

use crate::{Board, UsbError, Wire};

/// The printer-class interface of the ET-2800 Series (capture 020).
pub const PRINTER_INTERFACE: u8 = 1;
/// Its bulk OUT (print data) and IN (status) endpoints.
pub const EP_OUT: u8 = 0x04;
pub const EP_IN: u8 = 0x85;
/// The raw printing port on the network.
pub const RAW_PORT: u16 = 9100;
/// Bytes per USB write.
const CHUNK: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("not sent: {0}")]
    Refused(String),
    #[error("usb: {0}")]
    Usb(#[from] UsbError),
    #[error("network: {0}")]
    Net(#[from] std::io::Error),
}

/// Send a checked job to `addr` (the printer's raw port). No status comes
/// back on this port.
pub fn send_tcp(
    addr: SocketAddr,
    job: &[u8],
    prof: &EscpProfile,
    timeout: Duration,
) -> Result<Summary, SendError> {
    let (sum, _) = check(job, prof).map_err(SendError::Refused)?;
    let mut s = TcpStream::connect_timeout(&addr, timeout)?;
    s.set_write_timeout(Some(timeout))?;
    s.write_all(job)?;
    s.flush()?;
    s.shutdown(std::net::Shutdown::Write)?;
    Ok(sum)
}

/// A send's progress and its stop request, shared with the UI.
#[derive(Debug, Default)]
pub struct SendControl {
    /// Bytes written so far.
    pub sent: std::sync::atomic::AtomicUsize,
    /// Asked to stop: the send ends the page at the next pass boundary
    /// (the printer ejects the half-printed page).
    pub stop: std::sync::atomic::AtomicBool,
}

/// How a send ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Sent {
    Done(Box<Summary>),
    /// Stopped on request: the page was ended after this many bytes.
    Stopped {
        at: usize,
        of: usize,
    },
}

/// Write a checked job in pieces, honoring a stop request: on stop, the
/// job goes on to the next pass boundary, then jumps to its page end (form
/// feed, reset, job end), so the printer ejects the page cleanly.
fn stream(
    job: &[u8],
    sum: Summary,
    ctl: &SendControl,
    chunk: usize,
    mut write: impl FnMut(&[u8], bool) -> std::io::Result<()>,
) -> Result<Sent, SendError> {
    use std::sync::atomic::Ordering;
    let mut i = 0;
    while i < job.len() {
        if ctl.stop.load(Ordering::SeqCst) && i < sum.end_at {
            let cut = sum.stop_at(i);
            if cut > i {
                write(&job[i..cut], false)?;
            }
            write(&job[sum.end_at..], true)?;
            ctl.sent.store(job.len(), Ordering::SeqCst);
            return Ok(Sent::Stopped {
                at: cut,
                of: job.len(),
            });
        }
        let end = (i + chunk).min(job.len());
        write(&job[i..end], end == job.len())?;
        i = end;
        ctl.sent.store(i, Ordering::SeqCst);
    }
    Ok(Sent::Done(Box::new(sum)))
}

/// [`send_tcp`] with progress and a stop request.
pub fn send_tcp_ctl(
    addr: SocketAddr,
    job: &[u8],
    prof: &EscpProfile,
    timeout: Duration,
    ctl: &SendControl,
) -> Result<Sent, SendError> {
    let (sum, _) = check(job, prof).map_err(SendError::Refused)?;
    let mut s = TcpStream::connect_timeout(&addr, timeout)?;
    s.set_write_timeout(Some(timeout))?;
    let r = stream(job, sum, ctl, CHUNK, |c, _| s.write_all(c))?;
    s.flush()?;
    s.shutdown(std::net::Shutdown::Write)?;
    Ok(r)
}

/// [`send_usb`] with progress and a stop request.
pub fn send_usb_ctl<W: Wire + ?Sized>(
    w: &mut W,
    job: &[u8],
    prof: &EscpProfile,
    ctl: &SendControl,
) -> Result<Sent, SendError> {
    let (sum, _) = check(job, prof).map_err(SendError::Refused)?;
    match (0..3).find_map(|_| read_status(w, Duration::from_millis(1500))) {
        Some(st) if st.idle() => {}
        Some(st) => {
            return Err(SendError::Refused(format!(
                "the printer isn't idle (status {:?})",
                st.status
            )));
        }
        None => return Err(SendError::Refused("the printer sent no status".into())),
    }
    stream(job, sum, ctl, CHUNK, |c, last| {
        let r = if last {
            w.bulk_out_end(EP_OUT, c, Duration::from_secs(30))
        } else {
            w.bulk_out(EP_OUT, c, Duration::from_secs(30))
        };
        r.map_err(|e| std::io::Error::other(e.to_string()))
    })
}

/// The printer's status, if it sends a block within `timeout`.
pub fn read_status<W: Wire + ?Sized>(w: &mut W, timeout: Duration) -> Option<St2> {
    w.bulk_in(EP_IN, 512, timeout)
        .ok()
        .and_then(|b| parse_st2(&b))
}

/// Send a checked job on the printer-class interface. The printer must
/// report itself idle first; the status blocks read along the way are
/// returned.
pub fn send_usb<W: Wire + ?Sized>(
    w: &mut W,
    job: &[u8],
    prof: &EscpProfile,
) -> Result<(Summary, Vec<St2>), SendError> {
    let (sum, _) = check(job, prof).map_err(SendError::Refused)?;
    let mut seen = Vec::new();
    let first = (0..3).find_map(|_| read_status(w, Duration::from_millis(1500)));
    match first {
        Some(st) if st.idle() => seen.push(st),
        Some(st) => {
            return Err(SendError::Refused(format!(
                "the printer isn't idle (status {:?})",
                st.status
            )));
        }
        None => return Err(SendError::Refused("the printer sent no status".into())),
    }
    let n = job.len().div_ceil(CHUNK);
    for (k, c) in job.chunks(CHUNK).enumerate() {
        if k + 1 == n {
            w.bulk_out_end(EP_OUT, c, Duration::from_secs(30))?;
        } else {
            w.bulk_out(EP_OUT, c, Duration::from_secs(30))?;
        }
        if let Some(st) = read_status(w, Duration::from_millis(1)) {
            seen.push(st);
        }
    }
    Ok((sum, seen))
}

/// Open the profile's printer on its printer-class interface.
pub fn open_usb(prof: &EscpProfile) -> Result<Board, SendError> {
    Ok(Board::open(prof.usb.0, prof.usb.1, PRINTER_INTERFACE)?)
}

// ── finding and checking printers (read-only) ──────────────────────────

/// The multicast DNS group and port.
pub const MDNS: (std::net::Ipv4Addr, u16) = (std::net::Ipv4Addr::new(224, 0, 0, 251), 5353);

/// Ask the network for printers: one mDNS query for the printer services
/// (answered to us directly), collecting answers for `wait`. `to` is the
/// multicast group normally; tests use a local responder.
pub fn discover_at(
    to: SocketAddr,
    wait: Duration,
) -> std::io::Result<Vec<opendtf_protocol::netfind::Found>> {
    use opendtf_protocol::netfind::{SERVICES, mdns_query, mdns_records, printers};
    let sock = std::net::UdpSocket::bind(("0.0.0.0", 0))?;
    sock.set_multicast_ttl_v4(255).ok();
    sock.set_read_timeout(Some(Duration::from_millis(150)))?;
    let q = mdns_query(&SERVICES);
    let start = std::time::Instant::now();
    let mut recs = Vec::new();
    let mut buf = [0u8; 9000];
    let mut sent = 0u64;
    while start.elapsed() < wait {
        // The query twice (an answer may be lost), early on.
        if sent < 2 && start.elapsed() >= Duration::from_millis(400 * sent) {
            sock.send_to(&q, to)?;
            sent += 1;
        }
        match sock.recv_from(&mut buf) {
            Ok((n, _)) => recs.extend(mdns_records(&buf[..n])),
            // Windows reports an earlier query's "port unreachable" as a
            // reset on the next receive; it says nothing about answers.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionRefused
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(printers(&recs))
}

/// [`discover_at`] on the local network.
pub fn discover(wait: Duration) -> std::io::Result<Vec<opendtf_protocol::netfind::Found>> {
    discover_at(SocketAddr::from(MDNS), wait)
}

/// One IPP request to `addr` and its whole reply (read-only).
fn ipp_ask(addr: SocketAddr, req: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let host = addr.ip().to_string();
    let mut s = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("The printer at {host} didn't answer ({e})."))?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    s.write_all(req).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    let _ = s.take(256 * 1024).read_to_end(&mut resp);
    Ok(resp)
}

/// The model a network printer reports (IPP Get-Printer-Attributes,
/// `printer-make-and-model`, on `addr`, normally port 631). Read-only.
pub fn model_at(addr: SocketAddr, timeout: Duration) -> Result<String, String> {
    let host = addr.ip().to_string();
    let resp = ipp_ask(
        addr,
        &opendtf_protocol::netfind::ipp_model_request(&host),
        timeout,
    )?;
    opendtf_protocol::netfind::ipp_model(&resp).ok_or_else(|| why_not(&host, &resp, "its model"))
}

/// A network printer's model, state and ink levels over IPP (on `addr`,
/// normally port 631). Read-only.
pub fn status_at(
    addr: SocketAddr,
    timeout: Duration,
) -> Result<opendtf_protocol::netfind::IppStatus, String> {
    let host = addr.ip().to_string();
    let resp = ipp_ask(
        addr,
        &opendtf_protocol::netfind::ipp_status_request(&host),
        timeout,
    )?;
    opendtf_protocol::netfind::ipp_status(&resp).ok_or_else(|| why_not(&host, &resp, "its status"))
}

/// Says a printer needs IPP over TLS (HTTP 426 Upgrade Required).
pub const NEEDS_TLS: &str = "HTTP 426";

/// Why a plain-HTTP IPP reply didn't give `what`: its HTTP status (426:
/// the printer only answers over TLS), or that it didn't parse.
fn why_not(host: &str, resp: &[u8], what: &str) -> String {
    match opendtf_protocol::netfind::http_status(resp) {
        Some(200) => format!("The printer at {host} sent a reply that didn't give {what}."),
        Some(426) => {
            format!("The printer at {host} only answers over TLS ({NEEDS_TLS} Upgrade Required).")
        }
        Some(c) => format!("The printer at {host} answered HTTP {c}."),
        None if resp.is_empty() => format!("The printer at {host} closed without a reply."),
        None => format!("The printer at {host} sent something that isn't HTTP."),
    }
}

/// Does a printer answer on its raw printing port? (A connection opened
/// and closed, nothing sent.)
pub fn online(addr: SocketAddr, timeout: Duration) -> bool {
    TcpStream::connect_timeout(&addr, timeout).is_ok()
}

/// Is a device with this USB id plugged in? (Listed only, never opened.)
pub fn usb_present(vid: u16, pid: u16) -> bool {
    use nusb::MaybeFuture;
    nusb::list_devices()
        .wait()
        .map(|mut l| l.any(|d| d.vendor_id() == vid && d.product_id() == pid))
        .unwrap_or(false)
}

/// The printer's status over USB (opens its printer interface briefly).
pub fn usb_status(prof: &EscpProfile) -> Result<Option<St2>, SendError> {
    let mut b = open_usb(prof)?;
    Ok(read_status(&mut b, Duration::from_millis(800)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendtf_protocol::escp::{ET2800, JobInfo, Placement, check_profile, encode};
    use opendtf_protocol::job::{JOB_HEADER_LEN, Job, JobHeader};

    fn job_bytes() -> (EscpProfile, Vec<u8>) {
        job_bytes_h(36)
    }

    fn job_bytes_h(h: u32) -> (EscpProfile, Vec<u8>) {
        let prof = check_profile(ET2800).unwrap();
        let w = 36u32;
        let row_bytes = JobHeader::row_bytes_for(w, 2);
        let hd = JobHeader {
            dpi_x: 360,
            dpi_y: 360,
            row_bytes,
            rows: h,
            width_px: w,
            width_m: 0.0,
            channels: 5,
            bits: 2,
            passes: 2,
            vsd: 1,
        };
        let mut a = vec![0u8; JOB_HEADER_LEN + hd.data_len() as usize];
        a[..JOB_HEADER_LEN].copy_from_slice(&hd.encode());
        for y in 0..h {
            let s = JOB_HEADER_LEN + (y * 5 * row_bytes) as usize;
            a[s..s + 9].fill(0xff);
        }
        let job = Job::parse(&a).unwrap();
        let info = JobInfo {
            time: (2026, 12, 29, 12, 0, 0),
            id: *b"OPENDTF001",
        };
        let out = encode(&job, Placement { x: 360, y: 360 }, &info, &prof).unwrap();
        (prof, out)
    }

    /// A local listener stands in for the printer's port 9100.
    #[test]
    fn tcp_sends_the_checked_job_untouched() {
        let (prof, job) = job_bytes();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            std::io::Read::read_to_end(&mut s, &mut got).unwrap();
            got
        });
        send_tcp(addr, &job, &prof, Duration::from_secs(5)).unwrap();
        assert_eq!(t.join().unwrap(), job);
        // A raw image is refused before connecting.
        let e = send_tcp(
            addr,
            b"\x89PNG\r\n\x1a\nxxxx",
            &prof,
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(matches!(e, SendError::Refused(_)), "{e}");
    }

    /// A fake printer-class interface: reports a status, records the data.
    struct Fake {
        status: u8,
        sent: Vec<u8>,
        ends: usize,
    }
    impl Wire for Fake {
        fn bulk_out(&mut self, ep: u8, d: &[u8], _: Duration) -> Result<(), UsbError> {
            assert_eq!(ep, EP_OUT);
            self.sent.extend_from_slice(d);
            Ok(())
        }
        fn bulk_out_end(&mut self, ep: u8, d: &[u8], t: Duration) -> Result<(), UsbError> {
            self.ends += 1;
            self.bulk_out(ep, d, t)
        }
        fn bulk_in(&mut self, ep: u8, _: usize, _: Duration) -> Result<Vec<u8>, UsbError> {
            assert_eq!(ep, EP_IN);
            let mut b = b"@BDC ST2\r\n".to_vec();
            b.extend_from_slice(&[3, 0, 0x01, 0x01, self.status]);
            Ok(b)
        }
        fn control(&mut self, _: [u8; 8], _: &[u8], _: Duration) -> Result<Vec<u8>, UsbError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn usb_sends_only_to_an_idle_printer() {
        let (prof, job) = job_bytes();
        let mut idle = Fake {
            status: 4,
            sent: Vec::new(),
            ends: 0,
        };
        let (sum, seen) = send_usb(&mut idle, &job, &prof).unwrap();
        assert_eq!(idle.sent, job);
        assert_eq!(idle.ends, 1);
        assert_eq!(sum.pages, 1);
        assert!(seen[0].idle());
        let mut busy = Fake {
            status: 3,
            sent: Vec::new(),
            ends: 0,
        };
        assert!(send_usb(&mut busy, &job, &prof).is_err());
        assert!(busy.sent.is_empty());
        let mut garbage = Fake {
            status: 4,
            sent: Vec::new(),
            ends: 0,
        };
        assert!(send_usb(&mut garbage, &job[..job.len() / 2], &prof).is_err());
        assert!(garbage.sent.is_empty());
    }

    /// Discovery against a local stand-in printer answering the query.
    #[test]
    fn discovery_reads_a_local_responder() {
        let resp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = resp.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let (_, from) = resp.recv_from(&mut buf).unwrap();
            let a = opendtf_protocol::netfind::tests_support::answer(
                "EPSON ET-2800 Series",
                "EPSON ET-2800 Series",
                [192, 168, 1, 72],
                9100,
            );
            resp.send_to(&a, from).unwrap();
        });
        let found = discover_at(addr, Duration::from_millis(700)).unwrap();
        t.join().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].model, "EPSON ET-2800 Series");
        assert_eq!(found[0].raw_port, Some(9100));
    }

    /// The model check against a local stand-in IPP server.
    #[test]
    fn the_model_check_reads_a_local_ipp_server() {
        use std::io::Read;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        assert!(online(addr, Duration::from_millis(500)));
        let t = std::thread::spawn(move || {
            // The online check's connection, then the request.
            let _ = l.accept().unwrap();
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            assert!(buf[..n].starts_with(b"POST /ipp/print"));
            let r = opendtf_protocol::netfind::tests_support::ipp_response(
                "EPSON ET-2800 Series",
                false,
            );
            s.write_all(&r).unwrap();
        });
        let m = model_at(addr, Duration::from_secs(2)).unwrap();
        t.join().unwrap();
        assert_eq!(m, "EPSON ET-2800 Series");
    }

    /// A stopped send ends the page at a pass boundary: what reaches the
    /// printer is the job's start up to a feed, then its page end, which
    /// the checker takes as one whole page.
    #[test]
    fn a_stopped_send_ends_the_page_cleanly() {
        use std::io::Read;
        use std::sync::atomic::Ordering;
        let (prof, job) = job_bytes_h(720);
        let (sum, _) = check(&job, &prof).unwrap();
        assert!(sum.cut_points.len() >= 4 && sum.end_at < job.len());
        // Stop asked once the second pass has started (a byte at a time).
        let ctl = SendControl::default();
        let mut got = Vec::new();
        let at2 = sum.cut_points[1] + 3;
        let r = stream(&job, sum.clone(), &ctl, 1, |c, _| {
            got.extend_from_slice(c);
            if got.len() >= at2 {
                ctl.stop.store(true, Ordering::SeqCst);
            }
            Ok(())
        })
        .unwrap();
        let Sent::Stopped { at, of } = r else {
            panic!("{r:?}")
        };
        assert_eq!(of, job.len());
        assert!(sum.cut_points.contains(&at) || at == sum.end_at);
        assert_eq!(got.len(), at + job.len() - sum.end_at);
        assert!(got.ends_with(&job[sum.end_at..]));
        // What the printer got is one whole page, fewer passes.
        let (s2, _) = check(&got, &prof).unwrap();
        assert_eq!(s2.pages, 1);
        assert!(s2.passes < sum.passes, "{} of {}", s2.passes, sum.passes);
        // Not stopped: all of it, progress at the end.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            s.read_to_end(&mut got).unwrap();
            got
        });
        let ctl = SendControl::default();
        let r = send_tcp_ctl(addr, &job, &prof, Duration::from_secs(2), &ctl).unwrap();
        assert!(matches!(r, Sent::Done(_)));
        assert_eq!(t.join().unwrap(), job);
        assert_eq!(ctl.sent.load(Ordering::SeqCst), job.len());
    }

    /// The status read against a local stand-in IPP server.
    #[test]
    fn the_status_reads_a_local_ipp_server() {
        use opendtf_protocol::netfind::tests_support::{et2800_inks, ipp_status_response};
        use std::io::Read;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            assert!(buf[..n].windows(20).any(|w| w == b"printer-state-reason"));
            let r =
                ipp_status_response("EPSON ET-2800 Series", 4, &[], &et2800_inks(60, 55, 50, 80));
            s.write_all(&r).unwrap();
        });
        let st = status_at(addr, Duration::from_secs(2)).unwrap();
        t.join().unwrap();
        assert_eq!(st.state, Some(4));
        assert_eq!(st.markers.len(), 4);
    }
}
