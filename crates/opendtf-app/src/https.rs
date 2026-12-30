//! OpenDTF's own small HTTPS client (rustls with the ring provider, over
//! std::net): the same on every system, no curl or other program needed.
//!
//! Two uses, two certificate rules:
//! - [`verified`]: the update check and update downloads. Certificates are
//!   checked against the bundled Mozilla roots (webpki-roots).
//! - [`printer_status_tls`]: only the read-only IPP Get-Printer-Attributes
//!   request to a printer on the local network. Printers present their own
//!   self-signed certificates (no CA can sign them), so this one client
//!   accepts any certificate ([`PrinterSelfSignedCert`]), while still
//!   checking the handshake's signatures. Nothing but the status request is
//!   sent with it, and nothing it returns is trusted beyond being parsed
//!   as a status.
//!
//! The client sends one HTTP/1.1 request per connection (`Connection:
//! close`) and reads the reply's status, headers and body (Content-Length,
//! chunked, or to the end), never following redirects itself.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};

fn provider() -> Arc<CryptoProvider> {
    static P: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    // The ring provider (the owner's choice: no cmake or C++ toolchain on
    // any build machine). rustls marks it deprecated only because ring has
    // no post-quantum key exchange; classical ECDHE is what printers and
    // GitHub offer here.
    #[allow(deprecated)]
    P.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider()))
        .clone()
}

/// The client for the update check and downloads: certificates verified
/// against the bundled Mozilla roots.
pub fn verified() -> Arc<ClientConfig> {
    static C: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    C.get_or_init(|| {
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(
            ClientConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .expect("ring supports the default TLS versions")
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    })
    .clone()
}

/// Accepts any server certificate. ONLY for [`printer_status_tls`]: the
/// read-only printer status request to a printer on the local network,
/// whose certificate is self-signed by the printer. The handshake's
/// signatures are still verified (with the certificate's key).
#[derive(Debug)]
pub struct PrinterSelfSignedCert(Arc<CryptoProvider>);

impl ServerCertVerifier for PrinterSelfSignedCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The printer-status client (see [`PrinterSelfSignedCert`]).
fn printer_status_config() -> Arc<ClientConfig> {
    static C: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    C.get_or_init(|| {
        Arc::new(
            ClientConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .expect("ring supports the default TLS versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(PrinterSelfSignedCert(provider())))
                .with_no_client_auth(),
        )
    })
    .clone()
}

/// A reply: the status, its headers (names lowercased) and nothing of the
/// body (that went to the caller's sink).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// One request's limits.
pub struct Limits<'a> {
    pub connect: Duration,
    /// The whole exchange.
    pub total: Duration,
    /// The most body bytes taken; more fails the request.
    pub max_body: u64,
    /// Set to stop (an update download when updates are turned off).
    pub cancel: Option<&'a AtomicBool>,
}

/// The parts of an `https://host[:port]/path` URL.
pub fn split_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "only https:// URLs".to_string())?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') || h.ends_with(']') => (
            h,
            p.parse::<u16>().map_err(|_| format!("bad port in {url}"))?,
        ),
        _ => (hostport, 443),
    };
    if host.is_empty() {
        return Err(format!("no host in {url}"));
    }
    Ok((host.to_string(), port, path.to_string()))
}

/// A request over TLS with `config`: `method` `path` with `extra` headers
/// and `body`; the reply's body bytes go to `sink` as they arrive.
#[allow(clippy::too_many_arguments)]
fn exchange(
    config: Arc<ClientConfig>,
    addr: SocketAddr,
    host: &str,
    method: &str,
    path: &str,
    extra: &[(&str, &str)],
    body: &[u8],
    lim: &Limits,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<Reply, String> {
    let start = Instant::now();
    let name = ServerName::try_from(host.to_string()).map_err(|e| format!("{host}: {e}"))?;
    let tcp = TcpStream::connect_timeout(&addr, lim.connect).map_err(|e| e.to_string())?;
    // The handshake and the request with the connect timeout; then short
    // reads, so a cancel or the overall limit is noticed.
    tcp.set_read_timeout(Some(lim.connect)).ok();
    tcp.set_write_timeout(Some(lim.connect.max(Duration::from_secs(5))))
        .ok();
    let conn = ClientConnection::new(config, name).map_err(|e| e.to_string())?;
    let mut tls = StreamOwned::new(conn, tcp);
    while tls.conn.is_handshaking() {
        tls.conn
            .complete_io(&mut tls.sock)
            .map_err(|e| e.to_string())?;
    }
    let host_header = if addr.port() == 443 {
        host.to_string()
    } else {
        format!("{host}:{}", addr.port())
    };
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\
         Accept-Encoding: identity\r\n"
    );
    for (n, v) in extra {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    if method != "GET" || !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    let mut out = req.into_bytes();
    out.extend_from_slice(body);
    tls.write_all(&out).map_err(|e| e.to_string())?;
    tls.flush().map_err(|e| e.to_string())?;
    tls.sock
        .set_read_timeout(Some(Duration::from_millis(500)))
        .ok();

    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let mut read_more = |buf: &mut Vec<u8>| -> Result<bool, String> {
        loop {
            if lim.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err("the download was stopped".into());
            }
            if start.elapsed() > lim.total {
                return Err("timed out".into());
            }
            match tls.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    return Ok(true);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                // Servers that close without a TLS close_notify: the end.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(e) => return Err(e.to_string()),
            }
        }
    };
    // Headers.
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > 64 * 1024 {
            return Err("the reply's headers are too long".into());
        }
        if !read_more(&mut buf)? {
            return Err("the connection closed before a reply".into());
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .filter(|_| status_line.starts_with("HTTP/1."))
        .ok_or_else(|| "not an HTTP reply".to_string())?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let reply = Reply { status, headers };
    let mut rest = buf[head_end + 4..].to_vec();
    let mut taken = 0u64;
    let mut give = |b: &[u8], taken: &mut u64| -> Result<(), String> {
        *taken += b.len() as u64;
        if *taken > lim.max_body {
            return Err("the download is larger than expected".into());
        }
        sink(b)
    };
    if method == "HEAD" || status == 204 || status == 304 || (100..200).contains(&status) {
        return Ok(reply);
    }
    let chunked = reply
        .header("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    if chunked {
        loop {
            // A size line.
            let nl = loop {
                if let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
                    break i;
                }
                if rest.len() > 1024 {
                    return Err("bad chunked reply".into());
                }
                let mut more = Vec::new();
                if !read_more(&mut more)? {
                    return Err("the reply ended early".into());
                }
                rest.extend_from_slice(&more);
            };
            let size = usize::from_str_radix(
                String::from_utf8_lossy(&rest[..nl])
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim(),
                16,
            )
            .map_err(|_| "bad chunked reply".to_string())?;
            rest.drain(..nl + 2);
            if size == 0 {
                return Ok(reply);
            }
            if size as u64 > lim.max_body {
                return Err("the download is larger than expected".into());
            }
            while rest.len() < size + 2 {
                let mut more = Vec::new();
                if !read_more(&mut more)? {
                    return Err("the reply ended early".into());
                }
                rest.extend_from_slice(&more);
            }
            give(&rest[..size], &mut taken)?;
            rest.drain(..size + 2);
        }
    }
    match reply
        .header("content-length")
        .and_then(|v| v.parse::<u64>().ok())
    {
        Some(len) => {
            if len > lim.max_body {
                return Err("the download is larger than expected".into());
            }
            let first = rest.len().min(len as usize);
            give(&rest[..first], &mut taken)?;
            while taken < len {
                let mut more = Vec::new();
                if !read_more(&mut more)? {
                    return Err("the reply ended early".into());
                }
                let n = more.len().min((len - taken) as usize);
                give(&more[..n], &mut taken)?;
            }
            Ok(reply)
        }
        None => {
            give(&rest, &mut taken)?;
            loop {
                let mut more = Vec::new();
                if !read_more(&mut more)? {
                    return Ok(reply);
                }
                give(&more, &mut taken)?;
            }
        }
    }
}

/// Resolve `host:port`.
fn resolve(host: &str, port: u16) -> Result<SocketAddr, String> {
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?
        .next()
        .ok_or_else(|| format!("{host}: no address"))
}

/// GET `url` (https only) with certificates verified; the body goes to
/// `sink`. No redirects followed: a 3xx comes back with its `location`.
pub fn get(
    url: &str,
    extra: &[(&str, &str)],
    lim: &Limits,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<Reply, String> {
    get_with(verified(), url, extra, lim, sink)
}

/// [`get`] with another client (tests: a local server's own root).
pub fn get_with(
    config: Arc<ClientConfig>,
    url: &str,
    extra: &[(&str, &str)],
    lim: &Limits,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<Reply, String> {
    let (host, port, path) = split_url(url)?;
    let addr = resolve(&host, port)?;
    exchange(config, addr, &host, "GET", &path, extra, &[], lim, sink)
}

/// The read-only IPP Get-Printer-Attributes `body` posted to a printer
/// over TLS (`ipps://<ip>:<port>/ipp/print`), its self-signed certificate
/// accepted ([`PrinterSelfSignedCert`]). Returns the reply's IPP body.
pub fn printer_status_tls(
    addr: SocketAddr,
    body: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    // Only an IPP Get-Printer-Attributes request (operation 0x000B).
    if body.len() < 4 || body[2..4] != [0x00, 0x0B] {
        return Err("only a printer status request".into());
    }
    let host = addr.ip().to_string();
    let lim = Limits {
        connect: timeout,
        total: timeout + Duration::from_secs(2),
        max_body: 256 * 1024,
        cancel: None,
    };
    let mut out = Vec::new();
    let r = exchange(
        printer_status_config(),
        addr,
        &host,
        "POST",
        "/ipp/print",
        &[("Content-Type", "application/ipp")],
        body,
        &lim,
        &mut |b| {
            out.extend_from_slice(b);
            Ok(())
        },
    )?;
    if r.status != 200 {
        return Err(format!("HTTP {} over TLS", r.status));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_split() {
        assert_eq!(
            split_url("https://api.github.com/repos/x/releases?per_page=20").unwrap(),
            (
                "api.github.com".into(),
                443,
                "/repos/x/releases?per_page=20".into()
            )
        );
        assert_eq!(
            split_url("https://127.0.0.1:8443/a").unwrap(),
            ("127.0.0.1".into(), 8443, "/a".into())
        );
        assert!(split_url("http://github.com/").is_err());
    }

    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::net::TcpListener;

    /// A local TLS server (a throwaway test root signed its 127.0.0.1
    /// certificate) answering each connection with the next canned reply.
    fn server(replies: Vec<Vec<u8>>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let leaf = CertificateDer::from(include_bytes!("fixtures/test-leaf.der").to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            include_bytes!("fixtures/test-leaf-key.der").to_vec(),
        ));
        let cfg = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![leaf], key)
                .unwrap(),
        );
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let Ok((tcp, _)) = l.accept() else { break };
                let conn = rustls::ServerConnection::new(cfg.clone()).unwrap();
                let mut tls = StreamOwned::new(conn, tcp);
                let mut req = Vec::new();
                let mut b = [0u8; 4096];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match tls.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&b[..n]),
                    }
                }
                seen.push(
                    String::from_utf8_lossy(&req)
                        .lines()
                        .next()
                        .unwrap_or("")
                        .to_string(),
                );
                let _ = tls.write_all(&reply);
                let _ = tls.flush();
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
            seen
        });
        (port, t)
    }

    /// The test root only: certificates verified, as for updates.
    fn test_client() -> Arc<ClientConfig> {
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from(
                include_bytes!("fixtures/test-root.der").to_vec(),
            ))
            .unwrap();
        Arc::new(
            ClientConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    }

    fn ok(body: &[u8], chunked: bool) -> Vec<u8> {
        let mut r = if chunked {
            let mut r = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            for c in body.chunks(1000) {
                r.extend_from_slice(format!("{:x}\r\n", c.len()).as_bytes());
                r.extend_from_slice(c);
                r.extend_from_slice(b"\r\n");
            }
            r.extend_from_slice(b"0\r\n\r\n");
            return r;
        } else {
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes()
        };
        r.extend_from_slice(body);
        r
    }

    fn dest(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("opendtf-https-{tag}-{}", std::process::id()))
    }

    /// The update download path over real TLS: a file within its limit
    /// arrives whole with its progress; over the limit (sized or chunked)
    /// it fails and is deleted; a redirect off GitHub's hosts is refused;
    /// a stop ends it.
    #[test]
    fn downloads_keep_their_limits_and_redirect_rules() {
        let body: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let (port, t) = server(vec![
            ok(&body, false),
            ok(&body, true),
            ok(&body, false),
            ok(&body, true),
            b"HTTP/1.1 302 Found\r\nLocation: https://evil.example/x\r\nContent-Length: 0\r\n\r\n"
                .to_vec(),
        ]);
        let url = format!("https://127.0.0.1:{port}/start");
        let any = |_: &str| true;
        let stop = AtomicBool::new(false);
        for (tag, limit, fine) in [
            ("a", 6000, true),
            ("b", 6000, true),
            ("c", 4000, false),
            ("d", 4000, false),
        ] {
            let d = dest(tag);
            let mut last = 0;
            let r = crate::updater::fetch_hops(
                test_client(),
                &url,
                &d,
                limit,
                &stop,
                &mut |n| last = n,
                &any,
            );
            if fine {
                r.unwrap();
                assert_eq!(std::fs::read(&d).unwrap(), body, "{tag}");
                assert_eq!(last, 5000);
                std::fs::remove_file(&d).ok();
            } else {
                assert!(r.unwrap_err().contains("larger than expected"), "{tag}");
                assert!(!d.exists(), "{tag}: deleted");
            }
        }
        let d = dest("e");
        let r = crate::updater::fetch_hops(test_client(), &url, &d, 6000, &stop, &mut |_| {}, &any);
        assert!(r.unwrap_err().contains("somewhere else"));
        assert!(!d.exists());
        let seen = t.join().unwrap();
        assert!(seen.iter().all(|l| l == "GET /start HTTP/1.1"), "{seen:?}");
        // The first URL must be a release download.
        let r =
            crate::updater::fetch_hops(test_client(), &url, &d, 6000, &stop, &mut |_| {}, &|u| {
                crate::updater::allowed_start(u)
            });
        assert!(r.unwrap_err().contains("not an OpenDTF release"));
        // Stopped: nothing kept.
        let (port, t) = server(vec![ok(&body, false)]);
        let stop = AtomicBool::new(true);
        let url = format!("https://127.0.0.1:{port}/start");
        let r = crate::updater::fetch_hops(test_client(), &url, &d, 6000, &stop, &mut |_| {}, &any);
        assert!(r.unwrap_err().contains("stopped"));
        assert!(!d.exists());
        t.join().ok();
    }

    /// Update traffic checks certificates: the bundled Mozilla roots
    /// refuse the local test server; the printer-status client takes it
    /// (and only for a status request).
    #[test]
    fn certificates_are_checked_except_for_printer_status() {
        let (port, t) = server(vec![ok(b"x", false), ok(b"IPPBODY", false)]);
        let lim = Limits {
            connect: Duration::from_secs(2),
            total: Duration::from_secs(5),
            max_body: 100,
            cancel: None,
        };
        let e = get(
            &format!("https://127.0.0.1:{port}/"),
            &[],
            &lim,
            &mut |_| Ok(()),
        )
        .unwrap_err();
        assert!(e.to_lowercase().contains("certificate"), "{e}");
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        let status = [1, 1, 0, 0x0B, 0, 0, 0, 1, 3];
        let body = printer_status_tls(addr, &status, Duration::from_secs(2)).unwrap();
        assert_eq!(body, b"IPPBODY");
        let seen = t.join().unwrap();
        assert_eq!(seen[1], "POST /ipp/print HTTP/1.1");
    }

    #[test]
    fn the_printer_client_only_sends_a_status_request() {
        let addr: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let print_job = [1, 1, 0, 0x02, 0, 0, 0, 1, 3];
        assert_eq!(
            printer_status_tls(addr, &print_job, Duration::from_millis(100)).unwrap_err(),
            "only a printer status request"
        );
    }
}
