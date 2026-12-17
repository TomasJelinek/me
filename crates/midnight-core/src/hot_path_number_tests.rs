//! Hot Paths are numbered by their place in the list.
use super::UserPreferences;
use crate::{Bookmark, BookmarkId, ForeignHotPath, PathSystem};
use std::path::PathBuf;

fn bookmark(id: u64, slot: Option<u8>) -> Bookmark {
    Bookmark {
        id: BookmarkId(id),
        name: format!("path {id}"),
        path: PathBuf::from(format!("folder-{id}")),
        archive: None,
        network: None,
        slot,
    }
}

fn inactive(id: u64, slot: Option<u8>) -> ForeignHotPath {
    ForeignHotPath {
        id: BookmarkId(id),
        slot,
        system: PathSystem::CURRENT.other(),
        location: format!("other-{id}"),
        stored: "{}".into(),
    }
}

fn listed(preferences: &UserPreferences) -> Vec<(u64, Option<u8>)> {
    preferences
        .bookmarks
        .iter()
        .map(|bookmark| (bookmark.id.0, bookmark.slot))
        .chain(
            preferences
                .foreign_hot_paths
                .iter()
                .map(|path| (path.id.0, path.slot)),
        )
        .collect()
}

#[test]
fn the_first_ten_places_have_the_numbers_and_inactive_paths_follow() {
    let mut preferences = UserPreferences {
        bookmarks: (1..=11).map(|id| bookmark(id, None)).collect(),
        foreign_hot_paths: vec![inactive(20, Some(1))],
        ..UserPreferences::default()
    };
    assert!(preferences.number_hot_paths());
    let numbers: Vec<_> = listed(&preferences)
        .into_iter()
        .map(|(_, slot)| slot)
        .collect();
    let mut expected: Vec<_> = (1..=10).map(Some).collect();
    expected.extend([None, None]);
    assert_eq!(
        numbers, expected,
        "slot 10 is the zero key; the rest have none"
    );
    assert!(
        !preferences.number_hot_paths(),
        "numbering by place is stable"
    );
}

#[test]
fn saved_numbers_become_the_order_once_and_gaps_close() {
    let mut preferences = UserPreferences {
        bookmarks: vec![
            bookmark(1, Some(3)),
            bookmark(2, None),
            bookmark(3, Some(1)),
            bookmark(4, Some(10)),
        ],
        foreign_hot_paths: vec![inactive(8, None), inactive(9, Some(2))],
        ..UserPreferences::default()
    };
    assert!(preferences.order_hot_paths_by_number());
    // This system's paths in the order of their numbers, unnumbered ones after; the
    // inactive ones of the other system follow theirs.
    assert_eq!(
        listed(&preferences),
        [
            (3, Some(1)),
            (1, Some(2)),
            (4, Some(3)),
            (2, Some(4)),
            (9, Some(5)),
            (8, Some(6)),
        ]
    );
    assert!(
        !preferences.order_hot_paths_by_number(),
        "an order that matches its numbers stays"
    );
}

#[test]
fn an_order_already_numbered_by_place_is_unchanged() {
    let mut preferences = UserPreferences {
        bookmarks: vec![bookmark(5, Some(1)), bookmark(6, Some(2))],
        ..UserPreferences::default()
    };
    assert!(!preferences.order_hot_paths_by_number());
    assert!(!preferences.number_hot_paths());
    assert_eq!(listed(&preferences), [(5, Some(1)), (6, Some(2))]);
}
