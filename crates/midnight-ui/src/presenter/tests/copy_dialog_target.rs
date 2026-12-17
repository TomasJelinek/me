//! The Copy/Move target as Salamander proposes and reads it: the other panel's folder
//! with the mask `*.*`, an existing folder that takes the items, a new folder, and a mask
//! with an extension.
use super::copy_dialog::{answer_destination_check, destination_check, loaded};
use super::copy_dialog_typed_name::started;
use super::*;
use crate::presenter::proposed_destination_text;
use std::ffi::OsStr;

fn open(p: &mut Presenter, moving: bool, several: bool) -> String {
    if several {
        select_row(p, PaneId::Left, 1, true);
        select_row(p, PaneId::Left, 2, true);
    }
    if moving {
        p.request_move_dialog(PaneId::Left, &|_| true);
    } else {
        p.request_copy_dialog(PaneId::Left, &|_| true);
    }
    p.copies.draft.as_ref().unwrap().token.clone()
}

fn missing(path: &Path) -> Result<bool, FsError> {
    Err(FsError::from_io(
        "check",
        path,
        io::ErrorKind::NotFound.into(),
    ))
}

/// The proposal is the other panel's folder and `*.*`; confirmed as proposed, the items
/// go into that folder under their own names, without a check, as before.
#[test]
fn the_proposed_folder_and_keep_names_mask_take_the_items_as_they_are() {
    for (moving, several) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut p, root) = loaded();
        let token = open(&mut p, moving, several);
        let target = root.join("target");
        let proposed = proposed_destination_text(&target);
        assert_eq!(
            proposed,
            format!("{}{}*.*", target.display(), std::path::MAIN_SEPARATOR)
        );
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, &proposed, &record);
        assert_eq!(started(&commands.borrow(), moving), (target, None));
        assert!(p.copies.draft.is_none());
    }
}

/// `*.*` after another folder: that folder takes the items under their own names; a
/// missing one is offered for creation, never taken as a name.
#[test]
fn the_keep_names_mask_after_a_typed_folder_keeps_every_name() {
    for several in [false, true] {
        let (mut p, root) = loaded();
        let token = open(&mut p, false, several);
        let folder = root.join("elsewhere");
        let typed = proposed_destination_text(&folder);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, &typed, &record);
        let check = destination_check(&commands.borrow());
        assert_eq!(
            (check.path.as_path(), check.create),
            (folder.as_path(), false)
        );
        answer_destination_check(&mut p, &check, missing(&folder), &record);
        p.confirm_copy_dialog(&token, &typed, &record);
        let create = destination_check(&commands.borrow());
        assert_eq!(
            (create.path.as_path(), create.create),
            (folder.as_path(), true)
        );
        answer_destination_check(&mut p, &create, Ok(true), &record);
        assert_eq!(started(&commands.borrow(), false), (folder, None));
    }
}

/// An existing folder typed without a mask takes one file or several items under their
/// own names.
#[test]
fn an_existing_folder_takes_the_items() {
    for (moving, several) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut p, root) = loaded();
        let token = open(&mut p, moving, several);
        let folder = root.join("existing");
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, &folder.to_string_lossy(), &record);
        let check = destination_check(&commands.borrow());
        assert_eq!(check.path, folder);
        answer_destination_check(&mut p, &check, Ok(true), &record);
        assert_eq!(started(&commands.borrow(), moving), (folder, None));
    }
}

/// A path that does not exist names one file's copy in its folder; with a separator at
/// its end it is a new folder that takes the items.
#[test]
fn a_new_path_names_one_file_or_is_a_new_folder() {
    for moving in [false, true] {
        let (mut p, root) = loaded();
        let token = open(&mut p, moving, false);
        let folder = root.join("target");
        let typed = folder.join("report-2.txt");
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, &typed.to_string_lossy(), &record);
        let check = destination_check(&commands.borrow());
        answer_destination_check(&mut p, &check, missing(&typed), &record);
        let parent = destination_check(&commands.borrow());
        assert_eq!(parent.path, folder);
        answer_destination_check(&mut p, &parent, Ok(true), &record);
        assert_eq!(
            started(&commands.borrow(), moving),
            (folder.clone(), Some((OsStr::new("report-2.txt"), false)))
        );

        let (mut p, root) = loaded();
        let token = open(&mut p, moving, false);
        let new_folder = root.join("target").join("new");
        let typed = format!("{}{}", new_folder.display(), std::path::MAIN_SEPARATOR);
        commands.borrow_mut().clear();
        p.confirm_copy_dialog(&token, &typed, &record);
        let check = destination_check(&commands.borrow());
        answer_destination_check(&mut p, &check, missing(&new_folder), &record);
        p.confirm_copy_dialog(&token, &typed, &record);
        let create = destination_check(&commands.borrow());
        assert_eq!(
            (create.path.as_path(), create.create),
            (new_folder.as_path(), true)
        );
        answer_destination_check(&mut p, &create, Ok(true), &record);
        assert_eq!(started(&commands.borrow(), moving), (new_folder, None));
    }
}

/// A mask with an extension after a folder: every item takes its own name with that
/// extension there.
#[test]
fn a_mask_with_an_extension_names_every_item() {
    for several in [false, true] {
        let (mut p, root) = loaded();
        let token = open(&mut p, true, several);
        let folder = root.join("out");
        let typed = folder.join("*.bak");
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        p.confirm_copy_dialog(&token, &typed.to_string_lossy(), &record);
        let check = destination_check(&commands.borrow());
        assert_eq!(check.path, folder);
        answer_destination_check(&mut p, &check, Ok(true), &record);
        assert_eq!(
            started(&commands.borrow(), true),
            (folder, Some((OsStr::new("*.bak"), true)))
        );
    }
}

/// On Windows a Move of one folder to its own name in another case renames it, as
/// Salamander does; a Copy there is the folder itself.
#[cfg(windows)]
#[test]
fn a_folders_name_in_another_case_renames_it_on_move() {
    for moving in [false, true] {
        let root = std::env::temp_dir().join("F6 case");
        let mut p = Presenter::new(root.clone(), root.join("target"));
        let navigation = begin(&mut p, PaneId::Left, root.to_str().unwrap());
        let entries = vec![Entry::new(
            EntryId(1),
            root.join("docs"),
            EntryKind::Directory,
        )];
        finish(&mut p, PaneId::Left, navigation, entries);
        p.focus_display_row(PaneId::Left, 1);
        let token = open(&mut p, moving, false);
        let commands = RefCell::new(Vec::new());
        let record = |command| {
            commands.borrow_mut().push(command);
            true
        };
        let typed = root.join("Docs");
        p.confirm_copy_dialog(&token, &typed.to_string_lossy(), &record);
        if !moving {
            assert!(commands.borrow().is_empty());
            let error = &p.copies.draft.as_ref().unwrap().error;
            assert!(error.contains("the item itself"), "{error}");
            continue;
        }
        let parent = destination_check(&commands.borrow());
        assert_eq!(parent.path, root);
        answer_destination_check(&mut p, &parent, Ok(true), &record);
        assert_eq!(
            started(&commands.borrow(), true),
            (root.clone(), Some((OsStr::new("Docs"), false)))
        );
    }
}
