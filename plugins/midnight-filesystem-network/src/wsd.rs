//! WS-Discovery of Windows computers: how Explorer's Network folder finds the computers of
//! the local network now that Windows no longer runs the SMB 1 computer browser (whose
//! absence the network provider reports as extended error 6118). A probe for devices goes
//! to the WS-Discovery multicast group; every computer that answers as `pub:Computer`
//! (Windows' Function Discovery Resource Publication, or wsdd on Linux and NAS devices) is
//! then asked over HTTP for its metadata, whose `Computer` element names it
//! (`NAME/Workgroup:GROUP` or `NAME/Domain:DOMAIN`). A computer that does not answer that
//! request is listed by the address it answered from. The probe goes out of every local
//! IPv4 interface (a socket bound to each address; on Windows the bound address selects the
//! interface), so that a VPN or virtual adapter holding the default route does not hide the
//! local network. This computer itself, which no probe of its own reaches, is listed by its
//! name, as Explorer lists it.
//!
//! Every answer is untrusted network input: replies are bounded in size and count, only
//! replies to this probe are read, and a name is used only when it is a plain host name
//! that a `\\server` path can hold.
use crate::{
    adapter::Context,
    api::{ErrorCode, Failure},
};
use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};

/// The WS-Discovery multicast group and port (IPv4).
const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 3702);
/// How long the probe's answers are collected.
const LISTEN: Duration = Duration::from_millis(2500);
/// How long one computer's metadata request may take.
const METADATA: Duration = Duration::from_millis(2000);
/// Left of the request's own deadline for the listing to be returned.
const RESERVE: Duration = Duration::from_millis(500);
/// The time one discovery takes at most: collecting answers, the metadata requests and
/// the reserve. A request whose own budget an earlier native call used up is renewed by it.
pub(crate) const BUDGET: Duration = Duration::from_millis(5000);
const _: () =
    assert!(BUDGET.as_millis() >= LISTEN.as_millis() + METADATA.as_millis() + RESERVE.as_millis());
/// The most answers (computers) one discovery reads.
const MAX_COMPUTERS: usize = 64;
/// The most computers that answers from one address may name: a computer answers for
/// itself, so one host cannot crowd the others out of `MAX_COMPUTERS`.
const MAX_PER_ADDRESS: usize = 4;
/// The largest probe answer or metadata reply that is read.
const MAX_REPLY: usize = 64 * 1024;
/// The longest computer name that is listed (DNS host names are at most 253 bytes).
const MAX_NAME: usize = 253;

/// A computer that answered the probe.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Answer {
    /// Its endpoint reference (`urn:uuid:…`), which addresses its metadata request.
    pub endpoint: String,
    /// The HTTP addresses of its metadata.
    pub addresses: Vec<String>,
    /// The address its answer came from.
    pub from: IpAddr,
}

/// The computers of the local network that answer WS-Discovery, by name, with `local`
/// (this computer's name), sorted without regard to case and each listed once.
pub(crate) fn discover(context: &Context<'_>, local: Option<&str>) -> Result<Vec<String>, Failure> {
    context.check()?;
    let deadline = context.deadline();
    let end = deadline.checked_sub(RESERVE).unwrap_or(deadline);
    let listen_until = (Instant::now() + LISTEN).min(end);
    let answers = probe(context, listen_until, &interfaces(local))?;
    context.check()?;
    let names = std::thread::scope(|scope| {
        let tasks: Vec<_> = answers
            .iter()
            .map(|answer| scope.spawn(move || computer_name(answer, end)))
            .collect();
        tasks
            .into_iter()
            .zip(&answers)
            .map(|(task, answer)| {
                task.join()
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| answer.from.to_string())
            })
            .collect::<Vec<_>>()
    });
    context.check()?;
    let mut names: Vec<String> = local
        .map(str::to_owned)
        .into_iter()
        .chain(names)
        .filter(|name| plain_name(name))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    Ok(names)
}

/// The local IPv4 addresses to probe from: those this computer's name resolves to (every
/// interface's, on Windows), or the unspecified address, whose default route decides.
fn interfaces(local: Option<&str>) -> Vec<Ipv4Addr> {
    let mut addresses: Vec<Ipv4Addr> = local
        .and_then(|name| (name, 0).to_socket_addrs().ok())
        .into_iter()
        .flatten()
        .filter_map(|address| match address.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
            _ => None,
        })
        .take(16)
        .collect();
    addresses.sort();
    addresses.dedup();
    if addresses.is_empty() {
        addresses.push(Ipv4Addr::UNSPECIFIED);
    }
    addresses
}

/// A socket bound to `interface` that has sent `message` to the group.
fn probe_socket(interface: Ipv4Addr, message: &str) -> std::io::Result<UdpSocket> {
    let socket = UdpSocket::bind((interface, 0))?;
    // Link-local, as WS-Discovery requires; the answers come back to this socket.
    socket.set_multicast_ttl_v4(1)?;
    socket.set_read_timeout(Some(Duration::from_millis(20)))?;
    // UDP may drop one datagram: the probe goes out twice, as WS-Discovery repeats it.
    for _ in 0..2 {
        socket.send_to(message.as_bytes(), GROUP)?;
    }
    Ok(socket)
}

/// Send the probe out of each of `interfaces` and collect the answers of computers until
/// `until`.
fn probe(
    context: &Context<'_>,
    until: Instant,
    interfaces: &[Ipv4Addr],
) -> Result<Vec<Answer>, Failure> {
    let id = message_id();
    let message = probe_message(&id);
    let mut sockets = Vec::new();
    let mut failure = None;
    for interface in interfaces {
        match probe_socket(*interface, &message) {
            Ok(socket) => sockets.push(socket),
            // An interface without a route to the group (a disconnected adapter) is skipped.
            Err(error) => failure = Some(error),
        }
    }
    if sockets.is_empty() {
        return Err(io(
            failure.unwrap_or_else(|| std::io::ErrorKind::NotFound.into())
        ));
    }
    let mut answers: Vec<Answer> = Vec::new();
    let mut buffer = vec![0; MAX_REPLY];
    for socket in sockets.iter().cycle() {
        context.check()?;
        if Instant::now() >= until || answers.len() >= MAX_COMPUTERS {
            return Ok(answers);
        }
        let (count, from) = match socket.recv_from(&mut buffer) {
            Ok(received) => received,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            // A port that an earlier probe found closed reports here on Windows.
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => continue,
            Err(error) => return Err(io(error)),
        };
        let Ok(text) = std::str::from_utf8(&buffer[..count]) else {
            continue;
        };
        for answer in probe_matches(text, &id, from.ip()) {
            admit(&mut answers, answer);
        }
    }
    // `cycle` over at least one socket never ends; the deadline above returns.
    Ok(answers)
}

/// Take `answer` unless its endpoint already answered, the discovery is full, or its
/// address already named `MAX_PER_ADDRESS` computers.
pub(crate) fn admit(answers: &mut Vec<Answer>, answer: Answer) {
    if answers.len() < MAX_COMPUTERS
        && !answers
            .iter()
            .any(|known| known.endpoint == answer.endpoint)
        && answers
            .iter()
            .filter(|known| known.from == answer.from)
            .count()
            < MAX_PER_ADDRESS
    {
        answers.push(answer);
    }
}

/// The probe: for any device, as Explorer probes; computers answer as `pub:Computer`.
pub(crate) fn probe_message(id: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<soap:Envelope xmlns:soap=\"http://www.w3.org/2003/05/soap-envelope\" \
xmlns:wsa=\"http://schemas.xmlsoap.org/ws/2004/08/addressing\" \
xmlns:wsd=\"http://schemas.xmlsoap.org/ws/2005/04/discovery\" \
xmlns:wsdp=\"http://schemas.xmlsoap.org/ws/2006/02/devprof\">\
<soap:Header>\
<wsa:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</wsa:To>\
<wsa:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</wsa:Action>\
<wsa:MessageID>{id}</wsa:MessageID>\
</soap:Header>\
<soap:Body><wsd:Probe><wsd:Types>wsdp:Device</wsd:Types></wsd:Probe></soap:Body>\
</soap:Envelope>"
    )
}

/// The computers that a probe answer (`text`, from `from`) names, when it answers the
/// probe `id`.
pub(crate) fn probe_matches(text: &str, id: &str, from: IpAddr) -> Vec<Answer> {
    if !texts(text, "RelatesTo")
        .iter()
        .any(|value| value.trim() == id)
    {
        return Vec::new();
    }
    texts(text, "ProbeMatch")
        .into_iter()
        .filter(|block| {
            texts(block, "Types").iter().any(|types| {
                types
                    .split_whitespace()
                    .any(|name| name.rsplit(':').next() == Some("Computer"))
            })
        })
        .filter_map(|block| {
            let endpoint = texts(block, "Address").first()?.trim().to_owned();
            let addresses = texts(block, "XAddrs")
                .first()
                .map(|value| value.split_whitespace().map(str::to_owned).collect())
                .unwrap_or_default();
            (!endpoint.is_empty()).then_some(Answer {
                endpoint,
                addresses,
                from,
            })
        })
        .collect()
}

/// The computer's own name from its metadata, or `None` when no address answers in time.
/// Only the answering computer is asked: an address its answer names elsewhere (another
/// host, this computer's loopback) is never contacted.
pub(crate) fn computer_name(answer: &Answer, end: Instant) -> Option<String> {
    answer.addresses.iter().find_map(|address| {
        let (socket, host, path) = http_address(address)?;
        if socket.ip() != answer.from {
            return None;
        }
        let now = Instant::now();
        if now >= end {
            return None;
        }
        let timeout = (end - now).min(METADATA);
        let reply = post(
            socket,
            &host,
            &path,
            &get_message(&answer.endpoint),
            timeout,
        )?;
        metadata_name(&reply)
    })
}

/// The metadata request (WS-Transfer Get) of the endpoint `to`.
pub(crate) fn get_message(to: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
<soap:Envelope xmlns:soap=\"http://www.w3.org/2003/05/soap-envelope\" \
xmlns:wsa=\"http://schemas.xmlsoap.org/ws/2004/08/addressing\">\
<soap:Header>\
<wsa:To>{}</wsa:To>\
<wsa:Action>http://schemas.xmlsoap.org/ws/2004/09/transfer/Get</wsa:Action>\
<wsa:MessageID>{}</wsa:MessageID>\
<wsa:ReplyTo><wsa:Address>http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous</wsa:Address></wsa:ReplyTo>\
</soap:Header><soap:Body/></soap:Envelope>",
        escape(to),
        message_id()
    )
}

/// The computer name of a metadata reply: the part of its `Computer` element before `/`.
pub(crate) fn metadata_name(reply: &str) -> Option<String> {
    let value = texts(reply, "Computer").into_iter().next()?.trim();
    let name = value.split('/').next()?.trim();
    plain_name(name).then(|| name.to_owned())
}

/// A name that a `\\server` path can hold: letters, digits, `-`, `_` and `.`, at most 253.
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `http://host:port/path` as a socket address, its host and its path; only an address
/// literal is accepted, so that no name is resolved on an answer's word.
pub(crate) fn http_address(address: &str) -> Option<(SocketAddr, String, String)> {
    let rest = address.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let socket: SocketAddr = authority
        .parse()
        .or_else(|_| format!("{authority}:80").parse())
        .ok()?;
    if path.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    Some((socket, authority.to_owned(), path.to_owned()))
}

/// POST `body` to `path` on `socket`; the reply's body, all of it within `timeout`. Each
/// read waits only for what is left of the timeout, so a computer that sends its reply a
/// byte at a time cannot hold the discovery (and its permit) past the deadline.
fn post(
    socket: SocketAddr,
    host: &str,
    path: &str,
    body: &str,
    timeout: Duration,
) -> Option<String> {
    let end = Instant::now() + timeout;
    // What is left of the timeout, or None once it has passed (a zero timeout is invalid).
    let left = || {
        end.checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
    };
    let mut stream = TcpStream::connect_timeout(&socket, timeout).ok()?;
    stream.set_write_timeout(Some(left()?)).ok()?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/soap+xml; charset=utf-8\r\n\
Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut reply = Vec::new();
    let mut buffer = [0; 8 * 1024];
    loop {
        stream.set_read_timeout(Some(left()?)).ok()?;
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) if reply.len() + count <= MAX_REPLY => {
                reply.extend_from_slice(&buffer[..count]);
            }
            Ok(_) => return None,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    http_body(&reply)
}

/// The body of a complete `200` HTTP reply, its chunks joined.
pub(crate) fn http_body(reply: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(reply).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?;
    if status.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    let chunked = lines.any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value.trim().eq_ignore_ascii_case("chunked")
        })
    });
    if !chunked {
        return Some(body.to_owned());
    }
    let mut joined = String::new();
    let mut rest = body;
    loop {
        let (size, after) = rest.split_once("\r\n")?;
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            return Some(joined);
        }
        joined.push_str(after.get(..size)?);
        rest = after.get(size..)?.strip_prefix("\r\n")?;
    }
}

/// The text of every element whose local name is `local`, whatever its prefix and
/// attributes, in document order. Elements of one name do not nest in these messages.
pub(crate) fn texts<'a>(xml: &'a str, local: &str) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let tag = &rest[start + 1..];
        let name_end = tag
            .find(|c: char| c == '>' || c == '/' || c.is_whitespace())
            .unwrap_or(tag.len());
        let name = &tag[..name_end];
        if name.is_empty() || name.rsplit(':').next() != Some(local) {
            rest = tag;
            continue;
        }
        let Some(open_end) = tag.find('>') else {
            break;
        };
        if tag[..open_end].ends_with('/') {
            found.push("");
            rest = &tag[open_end + 1..];
            continue;
        }
        let body = &tag[open_end + 1..];
        let close = format!("</{name}>");
        let Some(close_at) = body.find(&close) else {
            break;
        };
        found.push(&body[..close_at]);
        rest = &body[close_at + close.len()..];
    }
    found
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A new `urn:uuid:` message identity from the process's random hash keys.
fn message_id() -> String {
    let state = RandomState::new();
    let mut words = [0u64; 2];
    for (index, word) in words.iter_mut().enumerate() {
        let mut hasher = state.build_hasher();
        hasher.write_usize(index);
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos()),
        );
        *word = hasher.finish();
    }
    let bytes = (u128::from(words[0]) << 64 | u128::from(words[1])).to_be_bytes();
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "urn:uuid:{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn io(error: std::io::Error) -> Failure {
    Failure::new(
        ErrorCode::Io,
        format!("Network discovery could not send or receive: {error}"),
    )
}

#[cfg(test)]
#[path = "wsd_tests.rs"]
mod tests;
