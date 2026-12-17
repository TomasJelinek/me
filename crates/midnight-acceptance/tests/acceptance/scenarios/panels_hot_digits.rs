//! Physical number keys search in the file list, open a Hot Path with Ctrl, and open a
//! Hot Path unmodified in the drives dropdown. Slot 10 uses the 0 key. The toolbar's
//! star and Hot Paths menu's Add path add folders at the end of the list.
use crate::{
    Context,
    app::{App, Config},
    files_support::{self as support},
    input,
    options_support::SettingsStore,
    panel,
    scenarios::panels_support::{self as ps, LEFT, RIGHT},
};
use i_slint_core::items::AccessibleRole;
use midnight_core::{Bookmark, BookmarkId, PaneId};
use slint::{Model, platform::Key};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const SLOTS: [u8; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9];

fn hot(base: &Path, slot: u8) -> PathBuf {
    base.join(format!("hp-{slot}"))
}

fn reached(app: &mut App, pane: PaneId, path: &Path) -> bool {
    let wanted = path.to_path_buf();
    ps::wait(app, Duration::from_secs(5), |app| {
        app.location(pane).as_ref() == Some(&wanted) && !app.loading(pane)
    })
}

fn slot_of(app: &App, path: &Path) -> Option<i32> {
    app.window
        .get_bookmarks()
        .iter()
        .find(|row| Path::new(row.path.as_str()) == path)
        .map(|row| row.slot)
}

fn go(app: &mut App, path: &Path) -> Result<(), String> {
    panel::focus_list(app, LEFT)?;
    input::chord(app.slint(), &[Key::Control], "g");
    app.settle();
    input::replace_text(app.slint(), &path.to_string_lossy());
    input::key(app.slint(), Key::Return);
    panel::wait_location(app, LEFT, path);
    Ok(())
}

pub fn hot_digits(context: &mut Context) -> Result<(), String> {
    let base = support::scratch(context, "hot")?;
    for slot in SLOTS {
        ps::folder(&hot(&base, slot))?;
    }
    ps::write(&hot(&base, 3).join("12.txt"), "numbers")?;
    for name in ["extra", "star-folder", "menu-folder", "right-start"] {
        ps::folder(&base.join(name))?;
    }
    let bookmarks: Vec<Bookmark> = SLOTS
        .iter()
        .map(|slot| Bookmark {
            id: BookmarkId(u64::from(*slot)),
            name: format!("hp-{slot}"),
            path: hot(&base, *slot),
            archive: None,
            network: None,
            slot: Some(*slot),
        })
        .collect();
    let store = SettingsStore::seeded(move |preferences| preferences.bookmarks = bookmarks);
    let mut config = Config::new(&base, base.join("right-start"));
    config.settings = Some(store);
    let mut app = App::start(config);
    let mut failures = Vec::new();

    panel::focus_list(&mut app, LEFT)?;
    let taken = ps::physical(&mut app, "Digit3", true, false, false);
    if !taken || !reached(&mut app, LEFT, &hot(&base, 3)) {
        failures.push(format!(
            "Ctrl+3: taken {taken}, left panel at {:?}",
            app.location(LEFT)
        ));
    }
    for (key, control, alt, shift) in [
        ("Digit2", false, false, true),
        ("Digit4", true, true, false),
        ("Digit5", false, true, true),
    ] {
        ps::physical(&mut app, key, control, alt, shift);
    }
    input::chord(app.slint(), &[Key::Alt], "1");
    app.settle();
    if app.location(LEFT).as_deref() != Some(hot(&base, 3).as_path())
        || app.location(RIGHT).as_deref() != Some(base.join("right-start").as_path())
        || app.window.get_left_search_active()
    {
        failures.push(format!(
            "Shift and Alt digits moved a panel or opened search: left {:?}, right {:?}, search {:?}",
            app.location(LEFT),
            app.location(RIGHT),
            app.window.get_left_search_query()
        ));
    }
    // Ctrl+0 is consumed even before the tenth slot is assigned.
    let taken = ps::physical(&mut app, "Digit0", true, false, false);
    if !taken
        || app.location(LEFT).as_deref() != Some(hot(&base, 3).as_path())
        || app.window.get_left_search_active()
    {
        failures.push(format!(
            "Ctrl+0 without a tenth row: taken {taken}, left panel at {:?}, search {:?}",
            app.location(LEFT),
            app.window.get_left_search_query()
        ));
    }
    for (digit, query) in [("1", "1"), ("2", "12")] {
        let taken = ps::physical(&mut app, &format!("Digit{digit}"), false, false, false);
        if !taken {
            // The native hook then passes the typed character to Slint.
            input::key(app.slint(), digit);
            app.settle();
        }
        if taken || app.window.get_left_search_query() != query {
            failures.push(format!(
                "{digit}: taken as a shortcut {taken}, query {:?}, expected {query:?}",
                app.window.get_left_search_query()
            ));
        }
    }
    let taken = ps::physical(&mut app, "Digit1", true, false, false);
    if !taken || !reached(&mut app, LEFT, &hot(&base, 1)) {
        failures.push(format!(
            "Ctrl+1 during search: taken {taken}, left panel at {:?}",
            app.location(LEFT)
        ));
    }
    // Ctrl+Shift+0 saves the current folder on the tenth row: number 10, the 0 key.
    let extra = base.join("extra");
    go(&mut app, &extra)?;
    ps::physical(&mut app, "Digit0", true, false, true);
    if !ps::wait(&mut app, Duration::from_secs(5), |app| {
        slot_of(app, &extra) == Some(10)
    }) {
        failures.push(format!(
            "Ctrl+Shift+0 in extra/: its Hot Path number is {:?}",
            slot_of(&app, &extra)
        ));
    }
    go(&mut app, &base)?;
    ps::physical(&mut app, "Digit0", true, false, false);
    if !reached(&mut app, LEFT, &extra) {
        failures.push(format!(
            "Ctrl+0 after Ctrl+Shift+0 went to {:?}",
            app.location(LEFT)
        ));
    }
    // The star adds the current folder last: after ten numbered paths it has no number.
    let star = base.join("star-folder");
    go(&mut app, &star)?;
    match ps::click_starting(&mut app, "Add current path to Hot Paths") {
        Err(error) => failures.push(format!("the Hot Paths star: {error}")),
        Ok(_) => {
            if !ps::wait(&mut app, Duration::from_secs(5), |app| {
                slot_of(app, &star).is_some_and(|slot| slot <= 0)
            }) {
                failures.push(format!(
                    "the star saved star-folder/ as {:?}, expected the eleventh row without a number",
                    slot_of(&app, &star)
                ));
            }
        }
    }
    // The menu's Add path: also last, beyond ten, without a number.
    let menu = base.join("menu-folder");
    go(&mut app, &menu)?;
    let added = (|| -> Result<(), String> {
        input::click(app.slint(), AccessibleRole::Combobox, "Hot Paths")?;
        app.settle();
        input::click_button(app.slint(), "Add path")?;
        app.settle();
        Ok(())
    })();
    if let Err(error) = added {
        failures.push(format!("Hot Paths ▾ Add path: {error}"));
        support::dismiss_all(&mut app);
    } else if !ps::wait(&mut app, Duration::from_secs(5), |app| {
        slot_of(app, &menu).is_some_and(|slot| slot <= 0)
    }) {
        failures.push(format!(
            "Add path after ten numbered paths saved menu-folder/ as {:?}, expected no number",
            slot_of(&app, &menu)
        ));
    }
    // The Hot Paths menu and the drive menu open saved folders.
    go(&mut app, &base)?;
    let nine = hot(&base, 9).to_string_lossy().into_owned();
    match open_hot_path_choice(&mut app, &nine) {
        Err(error) => failures.push(format!("Hot Paths ▾ {nine}: {error}")),
        Ok(label) => {
            if !reached(&mut app, LEFT, &hot(&base, 9)) {
                failures.push(format!(
                    "Hot Paths ▾ {label:?} went to {:?}",
                    app.location(LEFT)
                ));
            }
        }
    }
    input::chord(app.slint(), &[Key::Alt], Key::F1);
    app.settle();
    let taken = ps::physical(&mut app, "Digit8", true, false, false);
    if taken || app.window.get_volume_popup_pane() != 0 {
        failures.push(format!(
            "Ctrl+8 in the drives dropdown: taken {taken}, popup pane {}",
            app.window.get_volume_popup_pane()
        ));
    }
    let taken = ps::physical(&mut app, "Digit8", false, false, false);
    if !taken || !reached(&mut app, LEFT, &hot(&base, 8)) {
        failures.push(format!(
            "8 in the drives dropdown: taken {taken}, left panel at {:?}",
            app.location(LEFT)
        ));
    }
    app.shutdown()?;
    support::report(&failures)
}

fn open_hot_path_choice(app: &mut App, path: &str) -> Result<String, String> {
    panel::focus_list(app, LEFT)?;
    input::click(app.slint(), AccessibleRole::Combobox, "Hot Paths")?;
    app.settle();
    let labels: Vec<String> = ps::popup_buttons(app)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    let label = labels
        .iter()
        .find(|label| label.ends_with(path))
        .cloned()
        .ok_or_else(|| format!("the menu lists no {path}: {labels:?}"))?;
    ps::click_popup_button(app, &label)?;
    Ok(label)
}
