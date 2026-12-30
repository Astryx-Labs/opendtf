//! Finding network printers and asking them their model, as bytes only
//! (the sockets are in `opendtf-usb`): a one-shot multicast DNS query
//! (RFC 6762 / DNS-SD, RFC 6763) for printer services and its answers, and
//! an IPP Get-Printer-Attributes request (RFC 8011) for the model, state
//! and ink levels. Read-only: nothing here changes a printer.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;

/// The services printers announce that OpenDTF looks for.
pub const SERVICES: [&str; 3] = [
    "_pdl-datastream._tcp.local",
    "_ipp._tcp.local",
    "_printer._tcp.local",
];

/// A one-shot query for `services` (PTR, asking for unicast answers).
pub fn mdns_query(services: &[&str]) -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0];
    q.extend_from_slice(&(services.len() as u16).to_be_bytes());
    q.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    for s in services {
        for label in s.split('.') {
            q.push(label.len() as u8);
            q.extend_from_slice(label.as_bytes());
        }
        q.push(0);
        // PTR, class IN with the unicast-response bit.
        q.extend_from_slice(&[0, 12, 0x80, 1]);
    }
    q
}

/// One record of an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Ptr {
        name: String,
        target: String,
    },
    Srv {
        name: String,
        port: u16,
        target: String,
    },
    Txt {
        name: String,
        pairs: Vec<(String, String)>,
    },
    A {
        name: String,
        addr: Ipv4Addr,
    },
}

/// A DNS name at `i` (with compression), and the offset after it.
fn name_at(p: &[u8], mut i: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut end = None;
    for _ in 0..64 {
        let len = *p.get(i)? as usize;
        if len == 0 {
            return Some((labels.join("."), end.unwrap_or(i + 1)));
        }
        if len & 0xC0 == 0xC0 {
            let ptr = ((len & 0x3F) << 8) | *p.get(i + 1)? as usize;
            end.get_or_insert(i + 2);
            i = ptr;
            continue;
        }
        labels.push(String::from_utf8_lossy(p.get(i + 1..i + 1 + len)?).to_string());
        i += 1 + len;
    }
    None
}

/// The PTR, SRV, TXT and A records of an mDNS answer (others skipped).
pub fn mdns_records(p: &[u8]) -> Vec<Record> {
    let mut out = Vec::new();
    let Some(h) = p.get(..12) else {
        return out;
    };
    let n16 = |i: usize| u16::from_be_bytes([h[i], h[i + 1]]) as usize;
    let (qd, total) = (n16(4), n16(6) + n16(8) + n16(10));
    let mut i = 12;
    for _ in 0..qd {
        let Some((_, j)) = name_at(p, i) else {
            return out;
        };
        i = j + 4;
    }
    for _ in 0..total {
        let Some((name, j)) = name_at(p, i) else {
            return out;
        };
        let Some(f) = p.get(j..j + 10) else {
            return out;
        };
        let ty = u16::from_be_bytes([f[0], f[1]]);
        let len = u16::from_be_bytes([f[8], f[9]]) as usize;
        let (start, end) = (j + 10, j + 10 + len);
        let Some(rd) = p.get(start..end) else {
            return out;
        };
        match ty {
            12 => {
                if let Some((target, _)) = name_at(p, start) {
                    out.push(Record::Ptr { name, target });
                }
            }
            33 if rd.len() >= 6 => {
                if let Some((target, _)) = name_at(p, start + 6) {
                    let port = u16::from_be_bytes([rd[4], rd[5]]);
                    out.push(Record::Srv { name, port, target });
                }
            }
            16 => {
                let mut pairs = Vec::new();
                let mut k = 0;
                while k < rd.len() {
                    let l = rd[k] as usize;
                    let s = String::from_utf8_lossy(rd.get(k + 1..k + 1 + l).unwrap_or(&[]));
                    if let Some((a, b)) = s.split_once('=') {
                        pairs.push((a.to_ascii_lowercase(), b.to_string()));
                    }
                    k += 1 + l;
                }
                out.push(Record::Txt { name, pairs });
            }
            1 if rd.len() == 4 => out.push(Record::A {
                name,
                addr: Ipv4Addr::new(rd[0], rd[1], rd[2], rd[3]),
            }),
            _ => {}
        }
        i = end;
    }
    out
}

/// A printer found on the network.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// The name it announces (the service instance).
    pub name: String,
    /// Its model, from the TXT record (`ty`, else `product`), else the name.
    pub model: String,
    pub addr: Ipv4Addr,
    /// The services it answered for (e.g. `_pdl-datastream._tcp`).
    pub services: Vec<String>,
    /// The raw printing port, if it announces one (`_pdl-datastream`).
    pub raw_port: Option<u16>,
}

/// The printers in a set of records (from one or more answers), one per
/// address, sorted by name.
pub fn printers(records: &[Record]) -> Vec<Found> {
    let mut srv: BTreeMap<&str, (u16, &str)> = BTreeMap::new();
    let mut txt: BTreeMap<&str, &[(String, String)]> = BTreeMap::new();
    let mut a: BTreeMap<String, Ipv4Addr> = BTreeMap::new();
    for r in records {
        match r {
            Record::Srv { name, port, target } => {
                srv.insert(name, (*port, target));
            }
            Record::Txt { name, pairs } => {
                txt.insert(name, pairs);
            }
            Record::A { name, addr } => {
                a.insert(name.to_ascii_lowercase(), *addr);
            }
            Record::Ptr { .. } => {}
        }
    }
    let mut by_addr: BTreeMap<Ipv4Addr, Found> = BTreeMap::new();
    for r in records {
        let Record::Ptr {
            name: service,
            target,
        } = r
        else {
            continue;
        };
        let Some((port, host)) = srv.get(target.as_str()) else {
            continue;
        };
        let Some(addr) = a.get(&host.to_ascii_lowercase()) else {
            continue;
        };
        let instance = target
            .strip_suffix(&format!(".{service}"))
            .unwrap_or(target)
            .to_string();
        let get = |k: &str| {
            txt.get(target.as_str())
                .and_then(|p| p.iter().find(|(a, _)| a == k))
                .map(|(_, v)| v.trim_matches(|c| c == '(' || c == ')').trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let model = get("ty").or_else(|| get("product"));
        let svc = service
            .strip_suffix(".local")
            .unwrap_or(service)
            .to_string();
        let f = by_addr.entry(*addr).or_insert_with(|| Found {
            name: instance.clone(),
            model: instance.clone(),
            addr: *addr,
            services: Vec::new(),
            raw_port: None,
        });
        if let Some(m) = model {
            f.model = m;
        }
        if svc.starts_with("_pdl-datastream") {
            f.raw_port = Some(*port);
        }
        if !f.services.contains(&svc) {
            f.services.push(svc);
        }
    }
    let mut v: Vec<Found> = by_addr.into_values().collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

// ── IPP ────────────────────────────────────────────────────────────────

/// What [`ipp_status_request`] asks for.
pub const STATUS_ATTRS: [&str; 8] = [
    "printer-make-and-model",
    "printer-state",
    "printer-state-reasons",
    "marker-names",
    "marker-colors",
    "marker-levels",
    "marker-low-levels",
    "marker-types",
];

/// An IPP/1.1 Get-Printer-Attributes request for `attrs`, in an HTTP POST
/// to `host` (port 631, `/ipp/print`).
pub fn ipp_request(host: &str, attrs: &[&str]) -> Vec<u8> {
    let b = ipp_request_body(&format!("ipp://{host}:631/ipp/print"), attrs);
    let mut out = format!(
        "POST /ipp/print HTTP/1.1\r\nHost: {host}:631\r\nContent-Type: application/ipp\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        b.len()
    )
    .into_bytes();
    out.extend_from_slice(&b);
    out
}

/// The IPP message alone (no HTTP), for printer `uri`: what an HTTPS
/// client (IPP over TLS, `ipps://`) posts.
pub fn ipp_request_body(uri: &str, attrs: &[&str]) -> Vec<u8> {
    let mut b = vec![1, 1, 0, 0x0B, 0, 0, 0, 1, 0x01];
    let mut attr = |tag: u8, name: &str, value: &str| {
        b.push(tag);
        b.extend_from_slice(&(name.len() as u16).to_be_bytes());
        b.extend_from_slice(name.as_bytes());
        b.extend_from_slice(&(value.len() as u16).to_be_bytes());
        b.extend_from_slice(value.as_bytes());
    };
    attr(0x47, "attributes-charset", "utf-8");
    attr(0x48, "attributes-natural-language", "en");
    attr(0x45, "printer-uri", uri);
    for (k, a) in attrs.iter().enumerate() {
        // More values of one attribute have an empty name.
        attr(0x44, if k == 0 { "requested-attributes" } else { "" }, a);
    }
    b.push(0x03);
    b
}

/// The HTTP status line's code of a reply (`426` for "Upgrade Required":
/// the printer only talks IPP over TLS).
pub fn http_status(resp: &[u8]) -> Option<u16> {
    let line = resp.split(|&c| c == b'\r').next()?;
    let line = std::str::from_utf8(line).ok()?;
    let mut w = line.split_whitespace();
    if !w.next()?.starts_with("HTTP/1.") {
        return None;
    }
    w.next()?.parse().ok()
}

/// A request for `printer-make-and-model` only.
pub fn ipp_model_request(host: &str) -> Vec<u8> {
    ipp_request(host, &["printer-make-and-model"])
}

/// A request for the model, state and ink ([`STATUS_ATTRS`]).
pub fn ipp_status_request(host: &str) -> Vec<u8> {
    ipp_request(host, &STATUS_ATTRS)
}

/// One attribute value: integers and enums as numbers, the rest as text.
#[derive(Debug, Clone, PartialEq)]
pub enum IppValue {
    Int(i32),
    Text(String),
}

impl IppValue {
    pub fn int(&self) -> Option<i32> {
        match self {
            IppValue::Int(v) => Some(*v),
            IppValue::Text(_) => None,
        }
    }
    pub fn text(&self) -> &str {
        match self {
            IppValue::Text(t) => t,
            IppValue::Int(_) => "",
        }
    }
}

/// The attributes in an HTTP response to an IPP request, each with all
/// its values (in order), or `None` when it isn't a successful IPP reply.
pub fn ipp_attributes(resp: &[u8]) -> Option<Vec<(String, Vec<IppValue>)>> {
    ipp_parse(&ipp_http_body(resp)?)
}

/// The IPP message in an HTTP reply (200 only; chunked or not).
pub fn ipp_http_body(resp: &[u8]) -> Option<Vec<u8>> {
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&resp[..split]).to_ascii_lowercase();
    if !head.starts_with("http/1.") || !head.lines().next()?.contains(" 200") {
        return None;
    }
    let mut body = resp[split + 4..].to_vec();
    if head.contains("transfer-encoding: chunked") {
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(nl) = body[i..].windows(2).position(|w| w == b"\r\n") {
            let size = usize::from_str_radix(
                String::from_utf8_lossy(&body[i..i + nl])
                    .split(';')
                    .next()?
                    .trim(),
                16,
            )
            .ok()?;
            if size == 0 {
                break;
            }
            let start = i + nl + 2;
            out.extend_from_slice(body.get(start..start + size)?);
            i = start + size + 2;
        }
        body = out;
    }
    Some(body)
}

/// The attributes of an IPP message (no HTTP), each with all its values.
pub fn ipp_parse(b: &[u8]) -> Option<Vec<(String, Vec<IppValue>)>> {
    // Status codes 0x0000-0x00FF are successful.
    if b.len() < 8 || u16::from_be_bytes([b[2], b[3]]) > 0x00FF {
        return None;
    }
    let mut out: Vec<(String, Vec<IppValue>)> = Vec::new();
    let mut i = 8;
    while i < b.len() {
        let tag = b[i];
        i += 1;
        if tag == 0x03 {
            break;
        }
        if tag < 0x10 {
            continue;
        }
        let nl = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        let name = b.get(i + 2..i + 2 + nl)?;
        i += 2 + nl;
        let vl = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        let value = b.get(i + 2..i + 2 + vl)?;
        i += 2 + vl;
        let v = match tag {
            // integer, enum
            0x21 | 0x23 if vl == 4 => {
                IppValue::Int(i32::from_be_bytes([value[0], value[1], value[2], value[3]]))
            }
            _ => IppValue::Text(String::from_utf8_lossy(value).trim().to_string()),
        };
        if nl == 0 {
            if let Some(last) = out.last_mut() {
                last.1.push(v);
            }
        } else {
            out.push((String::from_utf8_lossy(name).into_owned(), vec![v]));
        }
    }
    Some(out)
}

/// The `printer-make-and-model` in an HTTP response to an IPP request.
pub fn ipp_model(resp: &[u8]) -> Option<String> {
    ipp_attributes(resp)?
        .into_iter()
        .find(|(n, _)| n == "printer-make-and-model")
        .and_then(|(_, v)| v.first().map(|v| v.text().to_string()))
        .filter(|m| !m.is_empty())
}

/// One ink (or other supply) a printer reports.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub name: String,
    /// `#RRGGBB` (or `none`), as reported.
    pub color: String,
    /// 0-100 %, or negative when unknown (-2, -3).
    pub level: i32,
    pub low_level: Option<i32>,
    /// `ink-cartridge`, `ink`, `waste-ink`, …
    pub kind: String,
}

impl Marker {
    /// The ink's letter (C, M, Y or K) from its color, or its name.
    pub fn ink(&self) -> Option<char> {
        let c = self.color.trim_start_matches('#').to_ascii_lowercase();
        let by_color = match c.get(..6) {
            Some("00ffff") => Some('C'),
            Some("ff00ff") => Some('M'),
            Some("ffff00") => Some('Y'),
            Some("000000") => Some('K'),
            _ => None,
        };
        if by_color.is_some() {
            return by_color;
        }
        let n = self.name.to_ascii_lowercase();
        if n.contains("cyan") {
            Some('C')
        } else if n.contains("magenta") {
            Some('M')
        } else if n.contains("yellow") {
            Some('Y')
        } else if n.contains("black") {
            Some('K')
        } else {
            None
        }
    }
    /// An ink the printer prints with (not a maintenance box or waste ink).
    pub fn is_ink(&self) -> bool {
        let k = self.kind.to_ascii_lowercase();
        !k.contains("waste") && (k.contains("ink") || k.is_empty())
    }
}

/// A printer's status over IPP.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IppStatus {
    pub model: Option<String>,
    /// `printer-state`: 3 idle, 4 processing, 5 stopped.
    pub state: Option<i32>,
    /// `printer-state-reasons`, as reported (`none` left out).
    pub reasons: Vec<String>,
    pub markers: Vec<Marker>,
}

impl IppStatus {
    /// Is any reason this one (with or without its -error / -warning /
    /// -report suffix)?
    pub fn has(&self, reason: &str) -> bool {
        self.reasons.iter().any(|r| {
            let base = r
                .trim_end_matches("-error")
                .trim_end_matches("-warning")
                .trim_end_matches("-report");
            base == reason
        })
    }
}

/// The status in an HTTP response to [`ipp_status_request`].
pub fn ipp_status(resp: &[u8]) -> Option<IppStatus> {
    ipp_status_of(ipp_attributes(resp)?)
}

/// The status in an IPP message alone (an HTTPS client's reply body).
pub fn ipp_status_body(body: &[u8]) -> Option<IppStatus> {
    ipp_status_of(ipp_parse(body)?)
}

fn ipp_status_of(attrs: Vec<(String, Vec<IppValue>)>) -> Option<IppStatus> {
    let get = |n: &str| {
        attrs
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let texts = |n: &str| {
        get(n)
            .iter()
            .map(|v| v.text().to_string())
            .collect::<Vec<_>>()
    };
    let ints = |n: &str| get(n).iter().filter_map(IppValue::int).collect::<Vec<_>>();
    let names = texts("marker-names");
    let colors = texts("marker-colors");
    let levels = ints("marker-levels");
    let lows = ints("marker-low-levels");
    let kinds = texts("marker-types");
    let markers = (0..names.len().max(levels.len()))
        .map(|i| Marker {
            name: names.get(i).cloned().unwrap_or_default(),
            color: colors.get(i).cloned().unwrap_or_default(),
            level: levels.get(i).copied().unwrap_or(-2),
            low_level: lows.get(i).copied(),
            kind: kinds.get(i).cloned().unwrap_or_default(),
        })
        .collect();
    Some(IppStatus {
        model: get("printer-make-and-model")
            .first()
            .map(|v| v.text().to_string())
            .filter(|m| !m.is_empty()),
        state: get("printer-state").first().and_then(IppValue::int),
        reasons: texts("printer-state-reasons")
            .into_iter()
            .filter(|r| r != "none" && !r.is_empty())
            .collect(),
        markers,
    })
}

/// Does a model the printer reports match a profile's network name
/// (case and spacing aside; "EPSON ET-2800 Series" matches "ET-2800 Series")?
pub fn same_model(reported: &str, profile_name: &str) -> bool {
    let norm = |s: &str| {
        s.to_ascii_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (r, p) = (norm(reported), norm(profile_name));
    !r.is_empty() && (r == p || p.ends_with(&r) || r.ends_with(&p) || r.contains(&p))
}

/// Test fixtures for other crates (a printer's mDNS answer and IPP reply).
#[doc(hidden)]
pub mod tests_support {
    #[cfg(test)]
    use super::*;

    fn name(out: &mut Vec<u8>, n: &str) {
        for l in n.split('.') {
            out.push(l.len() as u8);
            out.extend_from_slice(l.as_bytes());
        }
        out.push(0);
    }

    fn rr(out: &mut Vec<u8>, n: &str, ty: u16, rdata: &[u8]) {
        name(out, n);
        out.extend_from_slice(&ty.to_be_bytes());
        out.extend_from_slice(&[0x80, 1, 0, 0, 0x11, 0x94]);
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(rdata);
    }

    /// An mDNS answer as a printer sends it: PTR, then SRV, TXT and A.
    pub fn answer(instance: &str, model: &str, ip: [u8; 4], port: u16) -> Vec<u8> {
        let svc = "_pdl-datastream._tcp.local";
        let inst = format!("{instance}.{svc}");
        let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
        let mut ptr = Vec::new();
        name(&mut ptr, &inst);
        rr(&mut p, svc, 12, &ptr);
        let mut srv = vec![0, 0, 0, 0];
        srv.extend_from_slice(&port.to_be_bytes());
        name(&mut srv, "EPSON1234.local");
        rr(&mut p, &inst, 33, &srv);
        let mut txt = Vec::new();
        for s in [
            format!("ty={model}"),
            "note=".into(),
            format!("product=({model})"),
        ] {
            txt.push(s.len() as u8);
            txt.extend_from_slice(s.as_bytes());
        }
        rr(&mut p, &inst, 16, &txt);
        rr(&mut p, "EPSON1234.local", 1, &ip);
        p
    }

    #[cfg(test)]
    #[test]
    fn an_mdns_answer_gives_the_printer() {
        let p = answer(
            "EPSON ET-2800 Series",
            "EPSON ET-2800 Series",
            [192, 168, 1, 72],
            9100,
        );
        let recs = mdns_records(&p);
        assert_eq!(recs.len(), 4, "{recs:?}");
        let f = printers(&recs);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].model, "EPSON ET-2800 Series");
        assert_eq!(f[0].addr, Ipv4Addr::new(192, 168, 1, 72));
        assert_eq!(f[0].raw_port, Some(9100));
        // Garbage and a cut-off packet give nothing, without panicking.
        assert!(mdns_records(b"xx").is_empty());
        assert!(printers(&mdns_records(&p[..40])).is_empty());
        let q = mdns_query(&SERVICES);
        assert_eq!(u16::from_be_bytes([q[4], q[5]]), 3);
    }

    pub fn ipp_response(model: &str, chunked: bool) -> Vec<u8> {
        let mut b = vec![1, 1, 0, 0, 0, 0, 0, 1, 0x01];
        for (t, n, v) in [
            (0x47u8, "attributes-charset", "utf-8"),
            (0x48, "attributes-natural-language", "en"),
        ] {
            b.push(t);
            b.extend_from_slice(&(n.len() as u16).to_be_bytes());
            b.extend_from_slice(n.as_bytes());
            b.extend_from_slice(&(v.len() as u16).to_be_bytes());
            b.extend_from_slice(v.as_bytes());
        }
        b.push(0x04);
        let n = "printer-make-and-model";
        b.push(0x41);
        b.extend_from_slice(&(n.len() as u16).to_be_bytes());
        b.extend_from_slice(n.as_bytes());
        b.extend_from_slice(&(model.len() as u16).to_be_bytes());
        b.extend_from_slice(model.as_bytes());
        b.push(0x03);
        let mut out = if chunked {
            let mut o = b"HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            o.extend_from_slice(format!("{:x}\r\n", b.len()).as_bytes());
            o.extend_from_slice(&b);
            o.extend_from_slice(b"\r\n0\r\n\r\n");
            return o;
        } else {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n",
                b.len()
            )
            .into_bytes()
        };
        out.extend_from_slice(&b);
        out
    }

    /// A printer's reply with its state and inks (a stand-in, built here).
    pub fn ipp_status_response(
        model: &str,
        state: i32,
        reasons: &[&str],
        inks: &[(&str, &str, i32)],
    ) -> Vec<u8> {
        let mut b = vec![1, 1, 0, 0, 0, 0, 0, 1, 0x01];
        let put = |b: &mut Vec<u8>, t: u8, n: &str, v: &[u8]| {
            b.push(t);
            b.extend_from_slice(&(n.len() as u16).to_be_bytes());
            b.extend_from_slice(n.as_bytes());
            b.extend_from_slice(&(v.len() as u16).to_be_bytes());
            b.extend_from_slice(v);
        };
        put(&mut b, 0x47, "attributes-charset", b"utf-8");
        put(&mut b, 0x48, "attributes-natural-language", b"en");
        b.push(0x04);
        put(&mut b, 0x41, "printer-make-and-model", model.as_bytes());
        put(&mut b, 0x23, "printer-state", &state.to_be_bytes());
        let reasons = if reasons.is_empty() {
            &["none"][..]
        } else {
            reasons
        };
        for (k, r) in reasons.iter().enumerate() {
            put(
                &mut b,
                0x44,
                if k == 0 { "printer-state-reasons" } else { "" },
                r.as_bytes(),
            );
        }
        for (k, (n, _, _)) in inks.iter().enumerate() {
            put(
                &mut b,
                0x42,
                if k == 0 { "marker-names" } else { "" },
                n.as_bytes(),
            );
        }
        for (k, (_, c, _)) in inks.iter().enumerate() {
            put(
                &mut b,
                0x42,
                if k == 0 { "marker-colors" } else { "" },
                c.as_bytes(),
            );
        }
        for (k, (_, _, l)) in inks.iter().enumerate() {
            put(
                &mut b,
                0x21,
                if k == 0 { "marker-levels" } else { "" },
                &l.to_be_bytes(),
            );
        }
        for k in 0..inks.len() {
            put(
                &mut b,
                0x44,
                if k == 0 { "marker-types" } else { "" },
                b"ink-cartridge",
            );
        }
        b.push(0x03);
        let mut out = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n",
            b.len()
        )
        .into_bytes();
        out.extend_from_slice(&b);
        out
    }

    /// The ET-2803's four inks at these levels (C M Y K).
    pub fn et2800_inks(c: i32, m: i32, y: i32, k: i32) -> Vec<(&'static str, &'static str, i32)> {
        vec![
            ("Black ink", "#000000", k),
            ("Cyan ink", "#00FFFF", c),
            ("Magenta ink", "#FF00FF", m),
            ("Yellow ink", "#FFFF00", y),
        ]
    }

    /// The ET-2803's own reply (2026-12-30, our read-only request over
    /// ipps): it answers plain HTTP with 426 Upgrade Required, so the
    /// status comes over TLS; the body reads as Epson sends it.
    #[cfg(test)]
    #[test]
    fn the_et2803s_real_reply_reads() {
        let body = include_bytes!("fixtures/et2800-ipp-status.ipp");
        let st = ipp_status_body(body).unwrap();
        assert_eq!(st.model.as_deref(), Some("EPSON ET-2800 Series"));
        assert_eq!(st.state, Some(3));
        assert!(st.reasons.is_empty(), "none");
        let inks: Vec<_> = st
            .markers
            .iter()
            .map(|m| (m.ink(), m.level, m.low_level, m.is_ink()))
            .collect();
        assert_eq!(
            inks,
            vec![
                (Some('K'), 72, Some(15), true),
                (Some('C'), 86, Some(15), true),
                (Some('M'), 86, Some(15), true),
                (Some('Y'), 86, Some(15), true),
            ]
        );
        let upgrade = b"HTTP/1.1 426 Upgrade Required\r\nUpgrade: TLS/1.0, HTTP/1.1\r\nConnection: Upgrade\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(http_status(upgrade), Some(426));
        assert!(ipp_status(upgrade).is_none());
        // The body we post over TLS names the ipps URI.
        let b = ipp_request_body("ipps://192.168.1.72:631/ipp/print", &STATUS_ATTRS);
        assert!(b.windows(5).any(|w| w == b"ipps:"));
        assert_eq!(&b[..4], &[1, 1, 0, 0x0B]);
    }

    #[cfg(test)]
    #[test]
    fn the_ipp_status_reads_state_reasons_and_inks() {
        let req = ipp_status_request("192.168.1.72");
        let body = &req[req.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..];
        assert!(body.windows(13).any(|w| w == b"marker-levels"));
        let r = ipp_status_response(
            "EPSON ET-2800 Series",
            5,
            &["media-empty-error", "marker-supply-low-warning"],
            &et2800_inks(40, 0, 75, 90),
        );
        let st = ipp_status(&r).unwrap();
        assert_eq!(st.model.as_deref(), Some("EPSON ET-2800 Series"));
        assert_eq!(st.state, Some(5));
        assert!(st.has("media-empty") && st.has("marker-supply-low") && !st.has("media-jam"));
        let inks: Vec<_> = st
            .markers
            .iter()
            .map(|m| (m.ink(), m.level, m.is_ink()))
            .collect();
        assert_eq!(
            inks,
            vec![
                (Some('K'), 90, true),
                (Some('C'), 40, true),
                (Some('M'), 0, true),
                (Some('Y'), 75, true)
            ]
        );
        // "none" isn't a reason; the model-only reply still reads.
        let idle = ipp_status(&ipp_status_response("X", 3, &[], &[])).unwrap();
        assert!(idle.reasons.is_empty() && idle.markers.is_empty());
        assert_eq!(
            ipp_model(&ipp_response("EPSON ET-2800 Series", true)).as_deref(),
            Some("EPSON ET-2800 Series")
        );
        let waste = Marker {
            name: "Maintenance box".into(),
            color: "none".into(),
            level: 50,
            low_level: None,
            kind: "waste-ink".into(),
        };
        assert!(!waste.is_ink() && waste.ink().is_none());
    }

    #[cfg(test)]
    #[test]
    fn the_ipp_model_reads_and_matches() {
        let req = ipp_model_request("192.168.1.72");
        assert!(req.starts_with(b"POST /ipp/print HTTP/1.1\r\n"));
        for chunked in [false, true] {
            let r = ipp_response("EPSON ET-2800 Series", chunked);
            assert_eq!(ipp_model(&r).as_deref(), Some("EPSON ET-2800 Series"));
        }
        assert_eq!(ipp_model(b"HTTP/1.1 404 Not Found\r\n\r\n"), None);
        assert!(same_model("EPSON ET-2800 Series", "EPSON ET-2800 Series"));
        assert!(same_model("ET-2800 Series", "EPSON ET-2800 Series"));
        assert!(!same_model("EPSON ET-8550 Series", "EPSON ET-2800 Series"));
        assert!(!same_model("", "EPSON ET-2800 Series"));
    }
}
