//! The Wayland glue's decisions and bounded pipe transfers, without a compositor.
use super::*;

#[test]
fn surface_coordinates_scale_to_window_pixels() {
    assert_eq!(physical(10.5, 20.25, 1000), Some((10, 20)));
    assert_eq!(physical(10.5, 20.25, 2000), Some((21, 40)));
    assert_eq!(physical(100.0, 7.0, 1250), Some((125, 8)));
    assert_eq!(physical(-1.0, 3.0, 1500), Some((-2, 4)));
    assert_eq!(physical(f64::NAN, 3.0, 1000), None);
    assert_eq!(physical(1.0, 1.0, 0), None);
}

#[test]
fn only_uri_lists_that_permit_copy_are_taken() {
    let types = |list: &[&str]| list.iter().map(|kind| kind.to_string()).collect::<Vec<_>>();
    assert!(copyable(&types(&["text/plain", URI_LIST]), None));
    assert!(copyable(
        &types(&[URI_LIST]),
        Some(DndAction::Copy | DndAction::Move)
    ));
    assert!(!copyable(&types(&[URI_LIST]), Some(DndAction::Move)));
    assert!(!copyable(&types(&[URI_LIST]), Some(DndAction::Ask)));
    assert!(!copyable(
        &types(&["text/plain", "UTF8_STRING"]),
        Some(DndAction::Copy)
    ));
    assert!(!copyable(&[], None));
}

#[test]
fn an_outgoing_drag_ends_with_the_compositors_report() {
    let base = Outgoing::default();
    assert_eq!(base.outcome(false), None);
    let finished = Outgoing {
        dropped: Some(Instant::now()),
        sent: true,
        finished: true,
        ..base
    };
    assert_eq!(finished.outcome(false), Some(DragFinish::Copied));
    // Mutter can send cancelled immediately after dnd_finished in one dispatch.
    assert_eq!(
        Outgoing {
            cancelled: true,
            ..finished
        }
        .outcome(false),
        Some(DragFinish::Copied)
    );
    let sent = Outgoing { sent: true, ..base };
    assert_eq!(
        sent.outcome(false),
        None,
        "version 3 waits for dnd_finished"
    );
    assert_eq!(
        sent.outcome(true),
        Some(DragFinish::Copied),
        "older devices end on send"
    );
    let cancelled = Outgoing {
        cancelled: true,
        ..base
    };
    assert_eq!(cancelled.outcome(false), Some(DragFinish::Cancelled));
    // Released before the earliest drop time: the list was withheld.
    for early in [
        Outgoing {
            too_soon: true,
            cancelled: true,
            ..base
        },
        Outgoing {
            too_soon: true,
            finished: true,
            ..base
        },
    ] {
        assert_eq!(early.outcome(false), Some(DragFinish::ReleasedTooSoon));
    }
    assert_eq!(
        Outgoing {
            too_soon: true,
            ..base
        }
        .outcome(false),
        None
    );
}

#[test]
fn a_drop_on_the_own_window_ends_the_drag_without_the_compositors_report() {
    // Nothing from the compositor: the source never sent its list, and a legacy device
    // reports no dnd_finished.
    for legacy in [false, true] {
        let mut copied = Outgoing::default();
        copied.own_drop(Some(true));
        assert_eq!(copied.outcome(legacy), Some(DragFinish::Copied));
        let mut refused = Outgoing::default();
        refused.own_drop(Some(false));
        assert_eq!(refused.outcome(legacy), Some(DragFinish::Cancelled));
        let mut early = Outgoing {
            dropped: Some(Instant::now()),
            ..Outgoing::default()
        };
        early.own_drop(None);
        assert_eq!(early.outcome(legacy), Some(DragFinish::ReleasedTooSoon));
    }
}

#[test]
fn a_list_is_withheld_from_a_drop_before_the_earliest_drop_time() {
    let now = Instant::now();
    let earliest = now + Duration::from_millis(400);
    // The source's drop report decides; a list requested later still goes to nobody.
    assert!(withheld(
        Some(now),
        earliest,
        earliest + Duration::from_secs(1)
    ));
    assert!(!withheld(
        Some(earliest),
        earliest,
        earliest + Duration::from_secs(1)
    ));
    // Without a report yet, the time of the request decides.
    assert!(withheld(None, earliest, now));
    assert!(!withheld(None, earliest, earliest));
}

#[test]
fn transfers_are_bounded_in_size_and_time() {
    // A complete list arrives whole.
    let (reader, writer) = std::io::pipe().unwrap();
    let sender = std::thread::spawn(move || {
        write_bounded(writer.into(), b"file:///tmp/a\r\n", Duration::from_secs(2))
    });
    assert_eq!(
        read_bounded(reader.into(), Duration::from_secs(2)).unwrap(),
        b"file:///tmp/a\r\n"
    );
    assert!(sender.join().unwrap());

    // A source that never closes its end runs into the timeout.
    let (reader, writer) = std::io::pipe().unwrap();
    let started = Instant::now();
    let error = read_bounded(reader.into(), Duration::from_millis(150)).unwrap_err();
    assert!(started.elapsed() >= Duration::from_millis(150));
    assert!(error.to_string().contains(SOURCE_LIST_MISSING), "{error}");
    drop(writer);

    // More than the file list limit is refused while reading, not after.
    let (reader, writer) = std::io::pipe().unwrap();
    let sender = std::thread::spawn(move || {
        let chunk = vec![b'a'; 1024 * 1024];
        let mut writer = std::fs::File::from(OwnedFd::from(writer));
        for _ in 0..=(MAX_FILE_CLIPBOARD_BYTES / chunk.len()) {
            if writer.write_all(&chunk).is_err() {
                break;
            }
        }
    });
    let error = read_bounded(reader.into(), Duration::from_secs(5)).unwrap_err();
    assert!(error.to_string().contains(LIST_TOO_LARGE), "{error}");
    sender.join().unwrap();

    // A target that stops reading cannot hold the actor past the timeout.
    let (reader, writer) = std::io::pipe().unwrap();
    let started = Instant::now();
    assert!(!write_bounded(
        writer.into(),
        &vec![0u8; 4 * 1024 * 1024],
        Duration::from_millis(150)
    ));
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(reader);
}

#[test]
fn a_hover_request_waits_for_the_deadline_and_an_early_drop_gets_no_files() {
    let now = Instant::now();
    let earliest = now + Duration::from_millis(400);
    let list = b"file:///tmp/one%20file\r\n";
    for early_drop in [false, true] {
        let (reader, writer) = std::io::pipe().unwrap();
        let mut sending = Sending {
            bytes: Arc::from(list.as_slice()),
            earliest,
            pending: Some(writer.into()),
        };
        let mut outgoing = Outgoing::default();
        sending.service(&mut outgoing, now);
        let mut descriptors = [PollFd::new(&reader, PollFlags::IN)];
        assert_eq!(
            poll(&mut descriptors, Some(&rustix::event::Timespec::default())).unwrap(),
            0
        );
        if early_drop {
            outgoing.dropped = Some(now);
        }
        sending.service(&mut outgoing, earliest);
        let received = read_bounded(reader.into(), Duration::from_secs(1)).unwrap();
        if early_drop {
            assert!(received.is_empty());
            assert!(!outgoing.sent);
        } else {
            assert_eq!(received, list);
            assert!(outgoing.sent);
        }
    }
}
