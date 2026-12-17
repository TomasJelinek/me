use super::*;
use std::time::{Duration, Instant};

/// Lines of one byte each, every one mapping exactly onto its source.
fn lines(count: usize) -> Lines {
    Lines {
        text: "x".repeat(count),
        segments: (0..count)
            .map(|at| Segment {
                at,
                length: 1,
                range: at..at + 1,
                exact: true,
            })
            .collect(),
        containers: 0,
        lists: 0,
    }
}

#[test]
fn a_range_is_split_at_its_lines() {
    let lines = lines(10);
    assert_eq!(
        lines.pieces(3..7).collect::<Vec<_>>(),
        [3..4, 4..5, 5..6, 6..7]
    );
    assert_eq!(lines.pieces(0..10).count(), 10);
    assert!(lines.pieces(9..10).eq(std::iter::once(9..10)));
    assert_eq!(lines.pieces(4..4).count(), 0);
}

#[test]
fn a_range_visits_only_the_lines_it_covers() {
    // A walk over every line for each word, as before, took tens of seconds for
    // one word a line here; finding the first line takes milliseconds. A bound
    // far from both cannot fail on a loaded machine.
    let count = 200_000;
    let lines = lines(count);
    let started = Instant::now();
    for at in 0..count {
        assert!(lines.pieces(at..at + 1).eq(std::iter::once(at..at + 1)));
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}
