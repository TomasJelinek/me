use super::*;

fn document() -> (Arc<Document>, crate::output::Receiver) {
    let (output, events) = crate::output::channel();
    let viewport = api::Viewport {
        revision: 1,
        width: 1,
        height: 1,
        scale: 1.0,
    };
    let doc = Document::new(
        api::Header {
            session: 1,
            document: 1,
            sequence: 1,
        },
        api::Resource {
            id: 1,
            length: 0,
            mime: "text/html".into(),
        },
        crate::policy::DocumentPolicy::new(1, false, false).unwrap(),
        viewport,
        output,
        OptIns::default(),
    )
    .unwrap();
    (Arc::new(doc), events)
}

fn resolves(doc: &Document) -> Vec<(u64, String)> {
    let mut found = Vec::new();
    while let Some(event) = doc.output.take_control() {
        match event.kind {
            api::EventKind::ResourceResolve { request, url, .. } => found.push((request, url)),
            other => panic!("unexpected {other:?}"),
        }
    }
    found
}

#[test]
fn canceled_resolution_releases_late_resource_without_releasing_main_authority() {
    let (doc, events) = document();
    let stream = Arc::new(Mutex::new(Stream::new(&doc, None)));
    doc.requests
        .lock()
        .unwrap()
        .active
        .insert(7, Some(stream.clone()));
    let handler = CapturedResource::new(
        doc.clone(),
        stream,
        format!("{}a.css", doc.policy.main_url()),
        ResourceType::STYLESHEET,
    );
    handler.cancel();
    assert_eq!(doc.requests.lock().unwrap().in_flight(), 1);
    reply(
        &doc,
        api::ResourceReply::Resolved {
            request: 7,
            resource: api::Resource {
                id: 42,
                length: 20,
                mime: "text/css".into(),
            },
        },
    );
    assert_eq!(doc.requests.lock().unwrap().in_flight(), 0);
    let (output, mut receiver) = (doc.output.clone(), events);
    output.finish();
    assert_eq!(
        receiver.next(&output).unwrap().kind,
        api::EventKind::ResourceRelease { resource: 42 }
    );
    reply(
        &doc,
        api::ResourceReply::Resolved {
            request: 8,
            resource: doc.source.clone(),
        },
    );
    reply(
        &doc,
        api::ResourceReply::Data {
            request: 9,
            resource: 42,
            offset: 0,
            bytes: vec![1],
        },
    );
    reply(
        &doc,
        api::ResourceReply::Denied {
            request: 10,
            reason: "canceled".into(),
        },
    );
    assert!(receiver.next(&output).is_none());
}

#[test]
fn excess_captured_requests_wait_for_a_slot_instead_of_being_cancelled() {
    let (doc, _events) = document();
    // An offline gallery with 200 images: requests beyond the window used to be
    // cancelled, and 128 in flight overflowed the 64-entry control queue.
    let streams: Vec<_> = (0..200)
        .map(|_| Arc::new(Mutex::new(Stream::new(&doc, None))))
        .collect();
    for (index, stream) in streams.iter().enumerate() {
        let url = format!("img/{index}.png");
        assert!(doc.request(stream.clone(), HostRequest::Resolve { url }));
    }
    assert!(!doc.output.failed.load(Ordering::Acquire));
    let first = resolves(&doc);
    assert_eq!(first.len(), MAX_IN_FLIGHT);
    assert_eq!(first[0], (1, "img/0.png".into()));
    // Each reply frees one slot for the oldest waiting request.
    let mut admitted = Vec::new();
    for (request, _) in first {
        reply(
            &doc,
            api::ResourceReply::Denied {
                request,
                reason: "missing".into(),
            },
        );
        admitted.extend(resolves(&doc));
    }
    assert_eq!(admitted.len(), MAX_IN_FLIGHT);
    assert_eq!(admitted[0].1, format!("img/{MAX_IN_FLIGHT}.png"));
    // A cancelled waiting request is forgotten and never sent.
    let waiting = streams[2 * MAX_IN_FLIGHT].clone();
    let handler = CapturedResource::new(
        doc.clone(),
        waiting,
        format!("{}img/x.png", doc.policy.main_url()),
        ResourceType::IMAGE,
    );
    handler.cancel();
    let next = admitted[0].0;
    reply(
        &doc,
        api::ResourceReply::Denied {
            request: next,
            reason: "missing".into(),
        },
    );
    assert_eq!(
        resolves(&doc)
            .into_iter()
            .map(|(_, url)| url)
            .collect::<Vec<_>>(),
        [format!("img/{}.png", 2 * MAX_IN_FLIGHT + 1)]
    );
    assert!(!doc.output.failed.load(Ordering::Acquire));
}

/// A page that drops images the host is still resolving used to have new requests sent
/// at once in their place, so the host was asked for more than `MAX_IN_FLIGHT` at a time
/// and refused the excess ("HTML resource work budget exhausted"). A cancelled request
/// keeps its slot until the host replies.
#[test]
fn a_cancelled_request_keeps_its_in_flight_slot_until_the_host_replies() {
    let (doc, mut events) = document();
    let streams: Vec<_> = (0..=MAX_IN_FLIGHT)
        .map(|_| Arc::new(Mutex::new(Stream::new(&doc, None))))
        .collect();
    for (index, stream) in streams.iter().enumerate() {
        let url = format!("img/{index}.png");
        assert!(doc.request(stream.clone(), HostRequest::Resolve { url }));
    }
    let sent = resolves(&doc);
    assert_eq!(sent.len(), MAX_IN_FLIGHT);
    let handler = CapturedResource::new(
        doc.clone(),
        streams[0].clone(),
        format!("{}img/0.png", doc.policy.main_url()),
        ResourceType::IMAGE,
    );
    handler.cancel();
    assert!(
        resolves(&doc).is_empty(),
        "the host is still resolving the cancelled request"
    );
    // Its late capability goes back to the host, and the waiting request is sent.
    reply(
        &doc,
        api::ResourceReply::Resolved {
            request: sent[0].0,
            resource: api::Resource {
                id: 42,
                length: 20,
                mime: "image/png".into(),
            },
        },
    );
    assert_eq!(
        resolves(&doc)
            .into_iter()
            .map(|(_, url)| url)
            .collect::<Vec<_>>(),
        [format!("img/{MAX_IN_FLIGHT}.png")]
    );
    doc.output.finish();
    assert_eq!(
        events.next(&doc.output).unwrap().kind,
        api::EventKind::ResourceRelease { resource: 42 }
    );
    assert!(!doc.output.failed.load(Ordering::Acquire));
}

#[test]
fn requests_that_cannot_be_encoded_are_refused_before_reaching_the_host() {
    let (doc, _events) = document();
    let stream = Arc::new(Mutex::new(Stream::new(&doc, None)));
    let read = HostRequest::Read {
        resource: 3,
        offset: 0,
        length: 0,
    };
    assert!(!doc.request(stream.clone(), read));
    let url = "a".repeat(70_000);
    assert!(!doc.request(stream, HostRequest::Resolve { url }));
    assert!(resolves(&doc).is_empty());
    assert!(doc.requests.lock().unwrap().active.is_empty());
}

#[test]
fn navigation_shares_the_in_flight_bound_and_its_reply_admits_waiting_assets() {
    let (doc, _events) = document();
    let now = Instant::now();
    {
        let mut navigation = doc.navigation.lock().unwrap();
        assert!(navigation.begin(
            admission::Intent {
                binding: admission::Binding {
                    session: 1,
                    document: 1,
                    browser: 1,
                    frame: "main".into(),
                    url: format!("{}page.html", doc.policy.main_url()),
                },
                root: false,
            },
            now
        ));
        assert!(matches!(
            navigation.next_effect(now, 900, true),
            Some(admission::Effect::Resolve { request: 900, .. })
        ));
    }
    let streams: Vec<_> = (0..MAX_IN_FLIGHT)
        .map(|_| Arc::new(Mutex::new(Stream::new(&doc, None))))
        .collect();
    for (index, stream) in streams.iter().enumerate() {
        assert!(doc.request(
            stream.clone(),
            HostRequest::Resolve {
                url: format!("img/{index}.png"),
            }
        ));
    }
    assert_eq!(resolves(&doc).len(), MAX_IN_FLIGHT - 1);
    assert_eq!(doc.requests.lock().unwrap().waiting.len(), 1);
    reply(
        &doc,
        api::ResourceReply::Denied {
            request: 900,
            reason: "missing".into(),
        },
    );
    assert_eq!(resolves(&doc).len(), 1);
    let requests = doc.requests.lock().unwrap();
    assert_eq!(requests.active.len(), MAX_IN_FLIGHT);
    assert!(requests.waiting.is_empty());
    assert!(!doc.output.failed.load(Ordering::Acquire));
}

#[test]
fn captured_paths_stay_below_the_document_root_and_inside_the_url_budget() {
    let policy = crate::policy::DocumentPolicy::new(3, false, false).unwrap();
    let main = policy.main_url();
    assert_eq!(
        policy
            .captured_path(&format!("{main}assets/site.css?v=1"))
            .as_deref(),
        Some("assets/site.css?v=1")
    );
    let longest = "a".repeat(crate::policy::MAX_RESOURCE_URL_BYTES);
    assert_eq!(
        policy.captured_path(&format!("{main}{longest}")),
        Some(longest.clone())
    );
    // A 70,000-character relative URL used to terminate the whole provider.
    assert_eq!(policy.captured_path(&format!("{main}{longest}a")), None);
    assert_eq!(policy.captured_path(&main), None);
    // "../css/site.css" from the document resolves above its root: never substituted.
    assert_eq!(
        policy.captured_path(&format!("{}/css/site.css", policy.origin())),
        None
    );
}

/// Saved and generated pages render with their own stylesheets and fonts: an untyped
/// stylesheet is served as CSS, and a sandboxed (offline scripts) document's fonts and
/// module scripts may load cross-origin, while nothing else becomes readable.
#[test]
fn captured_responses_serve_untyped_stylesheets_and_sandboxed_fonts() {
    let offline = crate::policy::DocumentPolicy::new(1, false, false).unwrap();
    let sandboxed = crate::policy::DocumentPolicy::new(1, false, true).unwrap();
    let header = |headers: &[(&str, String)], name: &str| {
        headers
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
    };
    let (mime, headers) = response_headers_for(
        &offline,
        "application/octet-stream",
        ResourceType::STYLESHEET,
    );
    assert_eq!(mime, "text/css");
    assert_eq!(
        header(&headers, "X-DNS-Prefetch-Control").as_deref(),
        Some("off")
    );
    assert_eq!(header(&headers, "Access-Control-Allow-Origin"), None);
    for kind in [ResourceType::SCRIPT, ResourceType::XHR, ResourceType::IMAGE] {
        let (mime, _) = response_headers_for(&offline, "application/octet-stream", kind);
        assert_eq!(mime, "application/octet-stream", "{kind:?}");
    }
    for (kind, cors) in [
        (ResourceType::FONT_RESOURCE, true),
        (ResourceType::SCRIPT, true),
        (ResourceType::XHR, false),
        (ResourceType::IMAGE, false),
        (ResourceType::STYLESHEET, false),
        (ResourceType::MAIN_FRAME, false),
    ] {
        let (_, headers) = response_headers_for(&sandboxed, "font/woff2", kind);
        assert_eq!(
            header(&headers, "Access-Control-Allow-Origin").is_some(),
            cors,
            "{kind:?}"
        );
        assert!(
            header(&headers, "Content-Security-Policy")
                .unwrap()
                .starts_with("sandbox allow-scripts")
        );
        let (_, headers) = response_headers_for(&offline, "font/woff2", kind);
        assert_eq!(header(&headers, "Access-Control-Allow-Origin"), None);
    }
}

#[test]
fn a_resolved_reply_to_a_read_returns_its_lease_and_keeps_the_stream_lease_once() {
    let (doc, events) = document();
    let stream = Arc::new(Mutex::new(Stream::new(&doc, None)));
    stream.lock().unwrap().resource = Some(api::Resource {
        id: 42,
        length: 20,
        mime: "text/css".into(),
    });
    doc.requests
        .lock()
        .unwrap()
        .active
        .insert(8, Some(stream.clone()));
    // The host answers the stream's Read with a new capability instead of data.
    reply(
        &doc,
        api::ResourceReply::Resolved {
            request: 8,
            resource: api::Resource {
                id: 43,
                length: 20,
                mime: "text/css".into(),
            },
        },
    );
    assert!(stream.lock().unwrap().failed);
    drop(stream);
    let (output, mut receiver) = (doc.output.clone(), events);
    output.finish();
    let mut released = Vec::new();
    while let Some(event) = receiver.next(&output) {
        if let api::EventKind::ResourceRelease { resource } = event.kind {
            released.push(resource);
        }
    }
    released.sort_unstable();
    assert_eq!(released, [42, 43]);
}
