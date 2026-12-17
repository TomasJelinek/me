//! Hot Paths management: add three folders from the manager (numbers 1 to 3 by their
//! rows), drag the third by its handle to the first row (it takes number 1, the others
//! move down a number), move it with Alt+Down and Alt+Up, remove one (the paths below
//! move up a number), open the others with Ctrl+digit, and keep them across a restart.
use crate::{
    Context,
    app::{App, Config},
    input, inspect,
    options_support::{self as options, SettingsStore},
    panel,
};
use i_slint_core::items::AccessibleRole;
use midnight_core::PaneId;
use midnight_ui::HotPathsPresentation;
use slint::{ComponentHandle, LogicalPosition, Model, platform::Key};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

fn config(folder: &Path, store: &Arc<SettingsStore>) -> Config {
    let mut config = Config::new(folder, folder);
    config.settings = Some(store.clone());
    config
}

fn manager_open(app: &App) -> bool {
    !app.window
        .global::<HotPathsPresentation>()
        .get_token()
        .is_empty()
}

/// Open the manager from the toolbar's Hot Paths picker.
fn open_manager(app: &mut App) -> Result<(), String> {
    panel::focus_list(app, PaneId::Left)?;
    options::pick(app, "Hot Paths", "Manage Hot Paths…")?;
    app.until("the Hot Paths manager", manager_open);
    app.idle(Duration::from_millis(60));
    Ok(())
}

fn close_manager(app: &mut App) -> Result<(), String> {
    options::press(app, "Close")?;
    app.until("the Hot Paths manager to close", |app| !manager_open(app));
    panel::wait_input(app);
    Ok(())
}

/// The manager's rows: (path, shortcut line) from each row button's label.
fn rows(app: &App) -> Vec<(String, String)> {
    let mut rows: Vec<(f32, String, String)> =
        inspect::controls(app.slint(), AccessibleRole::Button)
            .into_iter()
            .filter(|(label, _)| label.starts_with('/') || label.contains(":\\"))
            .map(|(label, item)| {
                let mut lines = label.splitn(2, '\n');
                let path = lines.next().unwrap_or_default().to_owned();
                let slot = lines.next().unwrap_or_default().to_owned();
                (inspect::rect(&item).1, path, slot)
            })
            .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter()
        .map(|(_, path, slot)| (path, slot))
        .collect()
}

fn slot_of(app: &App, path: &Path) -> Option<String> {
    let wanted = path.to_string_lossy();
    rows(app)
        .into_iter()
        .find(|(row, _)| *row == wanted)
        .map(|(_, slot)| slot)
}

/// Saved hot paths: (path, slot), in saved order.
fn saved(store: &SettingsStore) -> Vec<(PathBuf, Option<u8>)> {
    store
        .current()
        .bookmarks
        .iter()
        .map(|bookmark| (bookmark.path.clone(), bookmark.slot))
        .collect()
}

fn go(app: &mut App, path: &Path) -> Result<(), String> {
    let parent = path.parent().ok_or("no parent")?.to_path_buf();
    if app.location(PaneId::Left).as_deref() != Some(parent.as_path()) {
        panel::focus_list(app, PaneId::Left)?;
        input::key(app.slint(), Key::Backspace);
        panel::wait_location(app, PaneId::Left, &parent);
    }
    let name = path
        .file_name()
        .ok_or("no name")?
        .to_string_lossy()
        .into_owned();
    panel::enter(app, PaneId::Left, &name)?;
    Ok(())
}

/// Ctrl+digit in the left panel; return where the panel went.
fn hot_key(app: &mut App, digit: &str, home: &Path) -> Result<Option<PathBuf>, String> {
    panel::focus_list(app, PaneId::Left)?;
    input::chord(app.slint(), &[Key::Control], digit);
    for _ in 0..40 {
        app.idle(Duration::from_millis(25));
        if app.location(PaneId::Left).as_deref() != Some(home) && !app.loading(PaneId::Left) {
            return Ok(app.location(PaneId::Left));
        }
    }
    Ok(None)
}

pub fn hot_paths(context: &mut Context) -> Result<(), String> {
    let root = context.work.join("hot");
    let [alpha, beta, gamma] = ["alpha", "beta", "gamma"].map(|name| root.join(name));
    for folder in [&alpha, &beta, &gamma] {
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let store = SettingsStore::new();
    let mut app = App::start(config(&root, &store));

    // Add each folder from the manager's Add current: numbers 1, 2 and 3.
    for folder in [&alpha, &beta, &gamma] {
        go(&mut app, folder)?;
        open_manager(&mut app)?;
        options::press(&mut app, "Add current")?;
        let path = folder.clone();
        app.until("the new Hot Path row", move |app| {
            slot_of(app, &path).is_some()
        });
        close_manager(&mut app)?;
    }
    let expected_first = vec![
        (alpha.clone(), Some(1)),
        (beta.clone(), Some(2)),
        (gamma.clone(), Some(3)),
    ];
    // Hot Path edits save at once, without Options.
    let watched = store.clone();
    app.until("three saved Hot Paths", move |_| {
        watched.current().bookmarks.len() == 3
    });
    if saved(&store) != expected_first {
        return Err(format!("the saved Hot Paths are {:?}", saved(&store)));
    }

    // Drag gamma by its handle onto the first row: it takes number 1 and the others move
    // down a number. The numbers belong to the rows.
    open_manager(&mut app)?;
    let gamma_text = gamma.to_string_lossy().into_owned();
    let alpha_text = alpha.to_string_lossy().into_owned();
    let row_rect = |app: &App, text: &str| {
        inspect::controls(app.slint(), AccessibleRole::Button)
            .into_iter()
            .find(|(label, _)| label.split('\n').next() == Some(text))
            .map(|(_, item)| inspect::rect(&item))
    };
    let (x, y, _, height) = row_rect(&app, &gamma_text).ok_or("the gamma row is not shown")?;
    let (_, first, _, _) = row_rect(&app, &alpha_text).ok_or("the alpha row is not shown")?;
    // The handle is the first column of the row.
    let from = LogicalPosition::new(x + 14.0, y + height / 2.0);
    let to = LogicalPosition::new(x + 14.0, first + height / 2.0);
    input::drag(app.slint(), from, to, 8);
    let order = |store: &SettingsStore| saved(store);
    let wanted = vec![
        (gamma.clone(), Some(1)),
        (alpha.clone(), Some(2)),
        (beta.clone(), Some(3)),
    ];
    let (watched, expected) = (store.clone(), wanted.clone());
    app.until("gamma to be dragged to number 1", move |_| {
        order(&watched) == expected
    });
    let shown = slot_of(&app, &gamma).unwrap_or_default();
    if !shown.starts_with("Hot Path 1") {
        return Err(format!("the manager shows gamma's number as {shown:?}"));
    }
    options::review_shot(
        &mut app,
        context,
        "hot-paths-dragged",
        "Hot Paths after dragging gamma to the first row: numbers 1 to 3 stay on their rows",
    );

    // The dragged path is selected and keeps the keyboard: Alt+Down and Alt+Up move it.
    input::chord(app.slint(), &[Key::Alt], Key::DownArrow);
    let (watched, expected) = (
        store.clone(),
        vec![
            (alpha.clone(), Some(1)),
            (gamma.clone(), Some(2)),
            (beta.clone(), Some(3)),
        ],
    );
    app.until("Alt+Down to move gamma to number 2", move |_| {
        order(&watched) == expected
    });
    input::chord(app.slint(), &[Key::Alt], Key::UpArrow);
    let (watched, expected) = (store.clone(), wanted);
    app.until("Alt+Up to move gamma back to number 1", move |_| {
        order(&watched) == expected
    });
    // The Hot Paths menu lists them in the same order.
    let menu: Vec<_> = app
        .window
        .get_bookmarks()
        .iter()
        .map(|row| row.path.to_string())
        .collect();
    if menu.first().map(String::as_str) != Some(gamma_text.as_str()) {
        return Err(format!(
            "the Hot Paths list starts with {menu:?}, not gamma"
        ));
    }

    // Remove beta with its row's remove button.
    let beta_text = beta.to_string_lossy().into_owned();
    let remove = format!("Remove Hot Path: {beta_text}\nThe folder is kept.");
    input::click_button(app.slint(), &remove)?;
    let beta_gone = beta.clone();
    app.until("beta's row to go", move |app| {
        slot_of(app, &beta_gone).is_none()
    });
    close_manager(&mut app)?;
    let watched = store.clone();
    app.until("two saved Hot Paths", move |_| {
        watched.current().bookmarks.len() == 2
    });
    if !beta.is_dir() {
        return Err("removing the Hot Path removed its folder".into());
    }
    let after = saved(&store);
    if after != [(gamma.clone(), Some(1)), (alpha.clone(), Some(2))] {
        return Err(format!(
            "after moving and removing the saved Hot Paths are {after:?}"
        ));
    }

    // Ctrl+digit opens them; the number no row has does nothing.
    let home = root.clone();
    go_home(&mut app, &home)?;
    if hot_key(&mut app, "1", &home)?.as_deref() != Some(gamma.as_path()) {
        return Err("Ctrl+1 did not open gamma".into());
    }
    go_home(&mut app, &home)?;
    if hot_key(&mut app, "2", &home)?.as_deref() != Some(alpha.as_path()) {
        return Err("Ctrl+2 did not open alpha".into());
    }
    go_home(&mut app, &home)?;
    if let Some(went) = hot_key(&mut app, "3", &home)? {
        return Err(format!("Ctrl+3 (no row) opened {}", went.display()));
    }

    // Restart: the numbers remain.
    app.shutdown()?;
    drop(app);
    let mut app = App::start(config(&root, &store));
    go_home(&mut app, &home)?;
    if hot_key(&mut app, "1", &home)?.as_deref() != Some(gamma.as_path()) {
        return Err("after a restart Ctrl+1 did not open gamma".into());
    }
    context.note("Hot Paths: Add current saved alpha, beta, gamma as 1–3; dragging gamma to the first row gave it number 1 and moved alpha and beta down to 2 and 3; Alt+Down and Alt+Up moved it; removing beta kept the folder; Ctrl+1/Ctrl+2 opened gamma/alpha, Ctrl+3 nothing, also after a restart");
    app.shutdown()
}

fn go_home(app: &mut App, home: &Path) -> Result<(), String> {
    if app.location(PaneId::Left).as_deref() == Some(home) {
        return Ok(());
    }
    panel::focus_list(app, PaneId::Left)?;
    input::key(app.slint(), Key::Backspace);
    panel::wait_location(app, PaneId::Left, home);
    Ok(())
}
