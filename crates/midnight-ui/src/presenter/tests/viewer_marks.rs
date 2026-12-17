//! Insert in a viewer marks the viewed file in the panel it was opened from.
use super::*;

fn file(id: u64, name: &str) -> Entry {
    Entry::new(EntryId(id), PathBuf::from(name), EntryKind::File)
}

fn folder() -> Presenter {
    let mut p = Presenter::new("left".into(), "right".into());
    let id = begin(&mut p, PaneId::Left, "left");
    finish(
        &mut p,
        PaneId::Left,
        id,
        vec![entry(1, "docs"), file(2, "a.jpg"), file(3, "b.jpg")],
    );
    p.panes[0].cursor = Some(EntryId(2));
    p
}

/// Toggle `path` through the viewer's source; the backend's answer is applied as the
/// panel's own Insert's would be.
fn toggle(p: &mut Presenter, source: &ViewerSource, path: &str) -> Option<bool> {
    let sent = RefCell::new(None);
    let mark = p.viewer_source_mark(source, Path::new(path), true, &|command| {
        *sent.borrow_mut() = Some(command);
        true
    });
    fixture_toggle(p, PaneId::Left, sent.into_inner());
    mark
}

fn ask(p: &mut Presenter, source: &ViewerSource, path: &str) -> Option<bool> {
    p.viewer_source_mark(source, Path::new(path), false, &|_| {
        panic!("asking sends nothing")
    })
}

#[test]
fn insert_toggles_the_viewed_file_in_its_panel_and_leaves_the_cursor() {
    let mut p = folder();
    let source = p.viewer_source(PaneId::Left).unwrap();
    assert_eq!(source.label(), "left panel");
    assert_eq!(ask(&mut p, &source, "a.jpg"), Some(false));
    // The viewer moved on to b.jpg: that file is marked, wherever the cursor is.
    assert_eq!(toggle(&mut p, &source, "b.jpg"), Some(true));
    assert_eq!(selected_ids(&p, PaneId::Left), HashSet::from([EntryId(3)]));
    assert_eq!(p.panes[0].cursor, Some(EntryId(2)), "the cursor stays");
    assert_eq!(ask(&mut p, &source, "b.jpg"), Some(true));
    assert_eq!(toggle(&mut p, &source, "b.jpg"), Some(false));
    assert!(selected_ids(&p, PaneId::Left).is_empty());
}

#[test]
fn the_mark_shows_at_once_before_the_backend_answers() {
    let mut p = folder();
    let source = p.viewer_source(PaneId::Left).unwrap();
    let mark = p.viewer_source_mark(&source, Path::new("a.jpg"), true, &|_| true);
    assert_eq!(mark, Some(true));
    assert_eq!(
        ask(&mut p, &source, "a.jpg"),
        Some(true),
        "the panel's preview"
    );
}

#[test]
fn a_refused_request_keeps_the_mark() {
    let mut p = folder();
    let source = p.viewer_source(PaneId::Left).unwrap();
    let mark = p.viewer_source_mark(&source, Path::new("a.jpg"), true, &|_| false);
    assert_eq!(mark, Some(false));
}

#[test]
fn no_mark_for_a_folder_a_file_not_listed_or_after_the_panel_moved_on() {
    let mut p = folder();
    let source = p.viewer_source(PaneId::Left).unwrap();
    assert_eq!(
        ask(&mut p, &source, "docs"),
        None,
        "a folder is never viewed"
    );
    assert_eq!(
        ask(&mut p, &source, "elsewhere.jpg"),
        None,
        "a followed link"
    );
    let id = begin(&mut p, PaneId::Left, "other");
    finish(&mut p, PaneId::Left, id, vec![file(2, "a.jpg")]);
    assert_eq!(ask(&mut p, &source, "a.jpg"), None, "another folder");
    let sent = RefCell::new(0);
    let mark = p.viewer_source_mark(&source, Path::new("a.jpg"), true, &|_| {
        *sent.borrow_mut() += 1;
        true
    });
    assert_eq!((mark, sent.into_inner()), (None, 0));
}

#[test]
fn the_right_panel_names_itself() {
    let p = Presenter::new("left".into(), "right".into());
    let source = p.viewer_source(PaneId::Right).unwrap();
    assert_eq!(source.label(), "right panel");
}

#[test]
fn ctrl_space_sees_the_selected_files_of_the_source_as_shown() {
    let mut p = folder();
    let source = p.viewer_source(PaneId::Left).unwrap();
    assert_eq!(p.viewer_source_selection(&source), Some(HashSet::new()));
    set_selected(&mut p, PaneId::Left, &[EntryId(1), EntryId(3)]);
    // A pending toggle counts at once; a selected folder is never viewed.
    p.viewer_source_mark(&source, Path::new("a.jpg"), true, &|_| true);
    assert_eq!(
        p.viewer_source_selection(&source),
        Some(HashSet::from([
            PathBuf::from("a.jpg"),
            PathBuf::from("b.jpg")
        ]))
    );
    let id = begin(&mut p, PaneId::Left, "other");
    finish(&mut p, PaneId::Left, id, vec![file(2, "a.jpg")]);
    assert_eq!(p.viewer_source_selection(&source), None, "another folder");
}
