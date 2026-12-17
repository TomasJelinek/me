use super::*;

const ID: &str = "urn:uuid:00000000-0000-0000-0000-000000000001";

/// A probe answer as Windows' Function Discovery Resource Publication sends it, with a
/// printer's match beside the computer's.
fn answer(relates_to: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\
<soap:Envelope xmlns:soap=\"http://www.w3.org/2003/05/soap-envelope\" \
xmlns:wsa=\"http://schemas.xmlsoap.org/ws/2004/08/addressing\" \
xmlns:wsd=\"http://schemas.xmlsoap.org/ws/2005/04/discovery\" \
xmlns:wsdp=\"http://schemas.xmlsoap.org/ws/2006/02/devprof\" \
xmlns:pub=\"http://schemas.microsoft.com/windows/pub/2005/07\">\
<soap:Header><wsa:To>http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous</wsa:To>\
<wsa:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/ProbeMatches</wsa:Action>\
<wsa:MessageID>urn:uuid:aaaa</wsa:MessageID>\
<wsa:RelatesTo>{relates_to}</wsa:RelatesTo>\
<wsd:AppSequence InstanceId=\"5\" MessageNumber=\"3\"></wsd:AppSequence></soap:Header>\
<soap:Body><wsd:ProbeMatches>\
<wsd:ProbeMatch><wsa:EndpointReference><wsa:Address>urn:uuid:computer-1</wsa:Address></wsa:EndpointReference>\
<wsd:Types>wsdp:Device pub:Computer</wsd:Types>\
<wsd:XAddrs>http://192.168.1.20:5357/computer-1/ http://[fe80::1]:5357/computer-1/</wsd:XAddrs>\
<wsd:MetadataVersion>2</wsd:MetadataVersion></wsd:ProbeMatch>\
<wsd:ProbeMatch><wsa:EndpointReference><wsa:Address>urn:uuid:printer</wsa:Address></wsa:EndpointReference>\
<wsd:Types>wsdp:Device wprt:PrintDeviceType</wsd:Types>\
<wsd:XAddrs>http://192.168.1.30:3911/</wsd:XAddrs></wsd:ProbeMatch>\
</wsd:ProbeMatches></soap:Body></soap:Envelope>"
    )
}

#[test]
fn only_computers_that_answer_this_probe_are_taken() {
    let from: IpAddr = "192.168.1.20".parse().unwrap();
    assert_eq!(
        probe_matches(&answer(ID), ID, from),
        [Answer {
            endpoint: "urn:uuid:computer-1".into(),
            addresses: vec![
                "http://192.168.1.20:5357/computer-1/".into(),
                "http://[fe80::1]:5357/computer-1/".into(),
            ],
            from,
        }]
    );
    // An answer to another probe, or to none, is not read.
    assert!(probe_matches(&answer("urn:uuid:other"), ID, from).is_empty());
    assert!(probe_matches("<a>not a probe answer</a>", ID, from).is_empty());
}

#[test]
fn the_probe_and_the_metadata_request_carry_their_identities() {
    let probe = probe_message(ID);
    assert_eq!(texts(&probe, "MessageID"), [ID]);
    assert_eq!(texts(&probe, "Types"), ["wsdp:Device"]);
    let get = get_message("urn:uuid:computer-1&<x>");
    assert_eq!(texts(&get, "To"), ["urn:uuid:computer-1&amp;&lt;x&gt;"]);
    assert!(texts(&get, "Action")[0].ends_with("/transfer/Get"));
    assert!(texts(&get, "MessageID")[0].starts_with("urn:uuid:"));
    assert_ne!(
        texts(&get, "MessageID"),
        texts(&get_message("x"), "MessageID")
    );
}

#[test]
fn the_metadata_names_the_computer_before_its_workgroup_or_domain() {
    let reply = |value: &str| {
        format!(
            "<soap:Envelope><soap:Body><wsx:Metadata><wsx:MetadataSection>\
<pub:Computer xmlns:pub=\"http://schemas.microsoft.com/windows/pub/2005/07\">{value}</pub:Computer>\
</wsx:MetadataSection></wsx:Metadata></soap:Body></soap:Envelope>"
        )
    };
    assert_eq!(
        metadata_name(&reply("NV-8NGHX14/Workgroup:WORKGROUP")).as_deref(),
        Some("NV-8NGHX14")
    );
    assert_eq!(
        metadata_name(&reply("nas.local/Domain:corp.example")).as_deref(),
        Some("nas.local")
    );
    assert_eq!(metadata_name(&reply("PC")).as_deref(), Some("PC"));
    // No name a \\server path cannot hold.
    for refused in [
        "", "a\\b", "..\\x", "a b", "a/../b", "x:y", "&amp;", ".hidden",
    ] {
        let name = metadata_name(&reply(refused));
        assert!(
            name.as_deref().is_none_or(plain_name),
            "{refused}: {name:?}"
        );
        assert_ne!(name.as_deref(), Some(refused), "{refused}");
    }
    assert!(!plain_name(&"a".repeat(254)));
    assert!(plain_name("Počítač-1"));
    assert_eq!(metadata_name("<x>no computer</x>"), None);
}

#[test]
fn only_http_address_literals_are_contacted() {
    let (socket, host, path) = http_address("http://192.168.1.20:5357/computer-1/").unwrap();
    assert_eq!(socket, "192.168.1.20:5357".parse().unwrap());
    assert_eq!(
        (host.as_str(), path.as_str()),
        ("192.168.1.20:5357", "/computer-1/")
    );
    assert_eq!(
        http_address("http://[fe80::1]:5357/x").unwrap().0,
        "[fe80::1]:5357".parse().unwrap()
    );
    assert_eq!(
        http_address("http://10.0.0.1").unwrap().0,
        "10.0.0.1:80".parse().unwrap()
    );
    for refused in [
        "https://10.0.0.1/",
        "http://pc.example:5357/",
        "ftp://10.0.0.1/",
        "http://10.0.0.1:5357/a b",
        "http://10.0.0.1:5357/a\r\nHost: x",
    ] {
        assert!(http_address(refused).is_none(), "{refused}");
    }
}

#[test]
fn http_bodies_are_read_plain_or_chunked_and_only_from_a_200() {
    assert_eq!(
        http_body(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello").as_deref(),
        Some("hello")
    );
    assert_eq!(
        http_body(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6;x=1\r\n world\r\n0\r\n\r\n"
        )
        .as_deref(),
        Some("hello world")
    );
    assert_eq!(http_body(b"HTTP/1.1 500 Error\r\n\r\nbody"), None);
    assert_eq!(
        http_body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"),
        None
    );
    assert_eq!(
        http_body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nshort"),
        None
    );
    assert_eq!(http_body(b"no header end"), None);
}

/// A metadata server on the loopback interface that sends its reply a byte at a time,
/// `pause` apart (once it has read the request), until the client goes away or `bytes`
/// are sent.
fn trickling_server(bytes: usize, pause: Duration) -> (SocketAddr, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 1024];
        let _ = stream.read(&mut request);
        let reply = b"HTTP/1.1 200 OK\r\n\r\n"
            .iter()
            .chain(std::iter::repeat(&b'x'));
        for byte in reply.take(bytes) {
            if stream.write_all(&[*byte]).is_err() {
                return;
            }
            std::thread::sleep(pause);
        }
    });
    (address, server)
}

#[test]
fn a_reply_sent_a_byte_at_a_time_ends_at_the_request_deadline() {
    // Without a deadline for the whole reply, each byte would grant the full timeout again
    // and this reply would take 100 × 20 ms; with it, the request ends after 150 ms.
    let (address, server) = trickling_server(100, Duration::from_millis(20));
    let started = Instant::now();
    let reply = post(address, "localhost", "/", "", Duration::from_millis(150));
    let elapsed = started.elapsed();
    assert_eq!(reply, None, "an incomplete reply names no computer");
    assert!(elapsed < Duration::from_millis(1000), "{elapsed:?}");
    drop(server);
    // A reply that completes within the timeout is read whole, a byte per read.
    let (address, server) = trickling_server(25, Duration::ZERO);
    let reply = post(address, "localhost", "/", "", Duration::from_secs(5));
    assert_eq!(reply.as_deref(), Some("xxxxxx"));
    server.join().unwrap();
}

/// Windows reports 6118 only after its provider used up the request's budget; the
/// discovery that replaces the listing renews it, and renewal never shortens a deadline.
#[test]
fn a_used_up_request_is_renewed_for_discovery_and_never_shortened() {
    let context = Context::new(&|| false, Instant::now() - Duration::from_secs(1));
    assert_eq!(context.check().unwrap_err().code, ErrorCode::TimedOut);
    context.renew(BUDGET);
    context.check().unwrap();
    assert!(context.deadline() > Instant::now() + BUDGET - Duration::from_secs(1));
    let later = Instant::now() + Duration::from_secs(60);
    let context = Context::new(&|| false, later);
    context.renew(BUDGET);
    assert_eq!(context.deadline(), later);
}

fn answer_from(endpoint: &str, from: &str, addresses: &[&str]) -> Answer {
    Answer {
        endpoint: endpoint.into(),
        addresses: addresses.iter().map(|address| (*address).into()).collect(),
        from: from.parse().unwrap(),
    }
}

/// Answers are not authenticated: one host may name at most `MAX_PER_ADDRESS` computers,
/// so it cannot fill the discovery, and an endpoint is taken once.
#[test]
fn one_address_names_a_few_computers_at_most() {
    let mut answers = Vec::new();
    for index in 0..MAX_COMPUTERS {
        admit(
            &mut answers,
            answer_from(&format!("urn:uuid:{index}"), "192.168.1.66", &[]),
        );
    }
    assert_eq!(answers.len(), MAX_PER_ADDRESS);
    admit(&mut answers, answer_from("urn:uuid:0", "192.168.1.20", &[]));
    assert_eq!(answers.len(), MAX_PER_ADDRESS, "an endpoint is taken once");
    admit(
        &mut answers,
        answer_from("urn:uuid:pc", "192.168.1.20", &[]),
    );
    assert_eq!(answers.last().unwrap().endpoint, "urn:uuid:pc");
}

/// A one-shot metadata server on the loopback interface naming `name`; its address.
fn metadata_server(name: &str) -> String {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let body = format!(
        "<soap:Envelope><soap:Body><wsx:Metadata><wsx:MetadataSection>\
<pub:Computer xmlns:pub=\"http://schemas.microsoft.com/windows/pub/2005/07\">{name}/Workgroup:WORKGROUP</pub:Computer>\
</wsx:MetadataSection></wsx:Metadata></soap:Body></soap:Envelope>"
    );
    let address = format!("http://{}/computer/", listener.local_addr().unwrap());
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    address
}

/// The metadata request goes only to the address the answer came from; an address the
/// answer names elsewhere, such as this computer's loopback, is never contacted.
#[test]
fn only_the_answering_address_is_asked_for_its_name() {
    let end = Instant::now() + Duration::from_secs(5);
    let address = metadata_server("PC1");
    // The server answers any request with the name, so None means it was not asked.
    let elsewhere = answer_from("urn:uuid:pc", "192.168.1.20", &[&address]);
    assert_eq!(computer_name(&elsewhere, end), None);
    let own = answer_from("urn:uuid:pc", "127.0.0.1", &[&address]);
    assert_eq!(computer_name(&own, end).as_deref(), Some("PC1"));
}

#[test]
fn elements_are_found_by_local_name_whatever_their_prefix() {
    let xml = "<a:X k=\"v\">one</a:X><X>two</X><b:X/><Y>no</Y><a:XY>no</a:XY>";
    assert_eq!(texts(xml, "X"), ["one", "two", ""]);
    assert!(texts("<X>unclosed", "X").is_empty());
}

/// The computers of this machine's network, as Explorer's Network folder lists them; prints
/// them. Opt-in: it sends a WS-Discovery probe on the local network.
#[test]
#[ignore = "sends a WS-Discovery probe on the local network"]
fn live_discovery_lists_the_computers_of_this_network() {
    let cancelled = || false;
    let context = Context::new(&cancelled, Instant::now() + Duration::from_secs(10));
    let started = Instant::now();
    let local = std::env::var("COMPUTERNAME").ok();
    println!("probing from {:?}", interfaces(local.as_deref()));
    let names = discover(&context, local.as_deref()).unwrap();
    println!(
        "{} computers in {:?}: {names:?}",
        names.len(),
        started.elapsed()
    );
    if let Some(local) = &local {
        assert!(
            names.iter().any(|name| name.eq_ignore_ascii_case(local)),
            "{names:?}"
        );
    }
}
