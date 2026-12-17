//! A Copy/Move destination typed as a name alone (`report-old.txt`), resolved in the
//! folder of the panel's items, and a name mask (`*.bak`, `D:\out\*.bak`).
use super::copy_dialog::{answer_destination_check, destination_check, loaded};
use super::*;
use crate::presenter::copy_dialog::DESTINATION_FOLDER_REQUIRED;
use std::ffi::OsStr;

fn open(p: &mut Presenter, moving: bool) -> String {
    if moving {
        p.request_move_dialog(PaneId::Left, &|_| true);
    } else {
        p.request_copy_dialog(PaneId::Left, &|_| true);
    }
    p.copies.draft.as_ref().unwrap().token.clone()
}

fn error(p: &Presenter) -> &str {
    &p.copies
        .draft
        .as_ref()
        .expect("the dialog stays open")
        .error
}

fn missing(path: &Path) -> Result<bool, FsError> {
    Err(FsError::from_io(
        "check",
        path,
        io::ErrorKind::NotFound.into(),
    ))
}

/// The transfer the last command starts: its folder, and the new name or mask (`true`)
/// its items take.
pub(super) fn started(commands: &[Command], moving: bool) -> (PathBuf, Option<(&OsStr, bool)>) {
    let (transfer, name) = match commands.last() {
        Some(Command::EnqueueTransferAs(request)) => (
            &request.transfer,
            Some((request.name.as_os_str(), request.mask)),
        ),
        Some(command) => (command, None),
        None => panic!("nothing started"),
    };
    match transfer {
        Command::EnqueueSelectedCopy(request) if !moving => (request.destination.clone(), name),
        Command::EnqueueSelectedMove(request) if moving => (request.destination.clone(), name),
        _ => panic!("not the dialog's transfer"),
    }
}

/// One file and a name typed alone: Copy makes a copy beside it under that name, Move
/// renames it there. The name is checked in the file's own folder, never in the other
/// panel's or the process's working folder.
#[test]
fn a_name_alone_copies_or_renames_one_file_in_its_own_folder() {
    for moving in [false, true] {
        let (mut p, root) = loaded();
        let token = open(&mut p, moving);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, "report-old 文档.txt", &record);
        let check = destination_check(&commands.borrow());
        let typed = root.join("report-old 文档.txt");
        assert_eq!(
            (check.path.as_path(), check.create),
            (typed.as_path(), false)
        );
        answer_destination_check(&mut p, &check, missing(&typed), &record);
        let parent = destination_check(&commands.borrow());
        assert_eq!(parent.path, root);
        answer_destination_check(&mut p, &parent, Ok(true), &record);
        assert_eq!(
            started(&commands.borrow(), moving),
            (
                root.clone(),
                Some((OsStr::new("report-old 文档.txt"), false))
            )
        );
        assert!(p.copies.draft.is_none());
    }
}

/// The file's own name typed alone is the file itself: the dialog says so before any
/// check and starts nothing. On Windows a Copy under the same name in another case is
/// the same file too, while a Move under it changes the case of the name (its folder is
/// checked, as the typed path is the file itself).
#[test]
fn the_files_own_name_typed_alone_is_refused() {
    for moving in [false, true] {
        for typed in ["first.txt", "FIRST.txt"] {
            let (mut p, root) = loaded();
            let token = open(&mut p, moving);
            let commands = RefCell::new(Vec::new());
            let record = |command| {
                commands.borrow_mut().push(command);
                true
            };
            p.confirm_copy_dialog(&token, typed, &record);
            let refused = typed == "first.txt" || (cfg!(windows) && !moving);
            if refused {
                assert!(commands.borrow().is_empty(), "{typed} moving {moving}");
                assert!(error(&p).contains("the item itself"), "{}", error(&p));
                continue;
            }
            let check = destination_check(&commands.borrow());
            if cfg!(windows) {
                // The case change: the file's folder takes it under the new name.
                assert_eq!(check.path, root, "{typed}");
            } else {
                // Another file on Linux: the typed path is checked first.
                assert_eq!(check.path, root.join(typed), "{typed}");
                answer_destination_check(&mut p, &check, missing(&check.path), &record);
                assert_eq!(destination_check(&commands.borrow()).path, root);
            }
            let parent = destination_check(&commands.borrow());
            answer_destination_check(&mut p, &parent, Ok(true), &record);
            assert_eq!(
                started(&commands.borrow(), moving),
                (root.clone(), Some((OsStr::new(typed), false)))
            );
        }
    }
}

/// Several items and a name typed alone that is no folder: every item would take that
/// name, so the dialog asks first, as Salamander does; OK again gives them the name in
/// their own folder. The name and a separator (`bundle\`) is a new folder beside them,
/// offered for creation.
#[test]
fn several_items_and_a_name_alone_are_asked_about_or_go_to_a_new_folder() {
    for moving in [false, true] {
        let (mut p, root) = loaded();
        select_row(&mut p, PaneId::Left, 1, true);
        select_row(&mut p, PaneId::Left, 2, true);
        let token = open(&mut p, moving);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, "bundle", &record);
        let check = destination_check(&commands.borrow());
        let folder = root.join("bundle");
        assert_eq!(check.path, folder);
        answer_destination_check(&mut p, &check, missing(&folder), &record);
        assert!(
            error(&p).contains("probably makes no sense"),
            "{}",
            error(&p)
        );
        p.confirm_copy_dialog(&token, "bundle", &record);
        let parent = destination_check(&commands.borrow());
        assert_eq!(
            (parent.path.as_path(), parent.create),
            (root.as_path(), false)
        );
        answer_destination_check(&mut p, &parent, Ok(true), &record);
        assert_eq!(
            started(&commands.borrow(), moving),
            (root.clone(), Some((OsStr::new("bundle"), true)))
        );

        let (mut p, _root) = loaded();
        select_row(&mut p, PaneId::Left, 1, true);
        select_row(&mut p, PaneId::Left, 2, true);
        let token = open(&mut p, moving);
        commands.borrow_mut().clear();
        let typed = format!("bundle{}", std::path::MAIN_SEPARATOR);
        p.confirm_copy_dialog(&token, &typed, &record);
        let check = destination_check(&commands.borrow());
        assert_eq!(check.path, folder);
        answer_destination_check(&mut p, &check, missing(&folder), &record);
        assert!(error(&p).contains("does not exist"), "{}", error(&p));
        p.confirm_copy_dialog(&token, &typed, &record);
        let create = destination_check(&commands.borrow());
        assert_eq!(
            (create.path.as_path(), create.create),
            (folder.as_path(), true)
        );
        answer_destination_check(&mut p, &create, Ok(true), &record);
        assert_eq!(started(&commands.borrow(), moving), (folder, None));
    }
}

/// A mask typed alone names every selected item beside it: the panel's own folder needs
/// no check, and the job takes the mask.
#[test]
fn a_mask_alone_names_every_item_in_their_own_folder() {
    for moving in [false, true] {
        let (mut p, root) = loaded();
        select_row(&mut p, PaneId::Left, 1, true);
        select_row(&mut p, PaneId::Left, 2, true);
        let token = open(&mut p, moving);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, "*.bak", &record);
        assert_eq!(
            started(&commands.borrow(), moving),
            (root.clone(), Some((OsStr::new("*.bak"), true)))
        );
        assert!(p.copies.draft.is_none());
    }
}

/// A mask that names the one file as itself (`*` in its own folder) is refused before
/// anything starts; `*.*` typed alone is the items' own folder.
#[test]
fn a_mask_that_names_the_one_file_as_itself_is_refused() {
    for (mask, refusal) in [
        ("*", "the item itself"),
        ("?????.txt", "the item itself"),
        ("*.*", "source folder"),
    ] {
        let (mut p, _root) = loaded();
        let token = open(&mut p, false);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, mask, &record);
        assert!(commands.borrow().is_empty(), "{mask}");
        assert!(error(&p).contains(refusal), "{mask}: {}", error(&p));
    }
}

/// A mask after a folder: the folder is checked, and offered for creation when it is
/// missing; the items then take their masked names there.
#[test]
fn a_mask_after_a_folder_checks_that_folder() {
    for moving in [false, true] {
        let (mut p, root) = loaded();
        let token = open(&mut p, moving);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        let folder = root.join("out");
        let typed = folder.join("*_old.*");
        p.confirm_copy_dialog(&token, &typed.to_string_lossy(), &record);
        let check = destination_check(&commands.borrow());
        assert_eq!(
            (check.path.as_path(), check.create),
            (folder.as_path(), false)
        );
        answer_destination_check(&mut p, &check, missing(&folder), &record);
        assert!(error(&p).contains("does not exist"), "{}", error(&p));
        p.confirm_copy_dialog(&token, &typed.to_string_lossy(), &record);
        let create = destination_check(&commands.borrow());
        assert_eq!(
            (create.path.as_path(), create.create),
            (folder.as_path(), true)
        );
        answer_destination_check(&mut p, &create, Ok(true), &record);
        assert_eq!(
            started(&commands.borrow(), moving),
            (folder, Some((OsStr::new("*_old.*"), true)))
        );
    }
}

/// Relative paths other than a name alone are refused as before, without a check.
#[test]
fn relative_paths_and_drives_are_still_refused() {
    for typed in [
        "sub/report.txt",
        "sub\\report.txt",
        "..",
        ".",
        "C:",
        "c:report.txt",
    ] {
        let (mut p, _root) = loaded();
        let token = open(&mut p, false);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, typed, &record);
        assert!(commands.borrow().is_empty(), "{typed}");
        assert_eq!(error(&p), DESTINATION_FOLDER_REQUIRED, "{typed}");
    }
}

/// Items that do not share one folder of their own (a pasted Cut) cannot take a name
/// alone: the dialog asks for the full path.
#[test]
fn a_name_alone_needs_the_items_own_folder() {
    let (mut p, root) = loaded();
    p.open_clipboard_move(
        FileClipboard {
            paths: vec![root.join("first.txt")],
            intent: FileClipboardIntent::Move,
        },
        root.join("target"),
    );
    let token = p.copies.draft.as_ref().unwrap().token.clone();
    let commands = RefCell::new(Vec::new());
    let record = |command| {
        commands.borrow_mut().push(command);
        true
    };
    for typed in ["report-old.txt", "*.bak"] {
        p.confirm_copy_dialog(&token, typed, &record);
        assert!(commands.borrow().is_empty(), "{typed}");
        assert!(error(&p).contains("full path"), "{typed}: {}", error(&p));
    }
}

/// Windows refuses a name alone it cannot hold before anything is checked.
#[cfg(windows)]
#[test]
fn windows_refuses_a_name_alone_it_cannot_hold() {
    for typed in ["CON", "report.", "a|b"] {
        let (mut p, _root) = loaded();
        let token = open(&mut p, false);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, typed, &record);
        assert!(commands.borrow().is_empty(), "{typed}");
        assert!(
            error(&p).contains("cannot be a file name"),
            "{typed}: {}",
            error(&p)
        );
    }
}
