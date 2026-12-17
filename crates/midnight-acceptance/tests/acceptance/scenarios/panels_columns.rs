//! Configure Detailed columns through the real file-panel header and reload the settings.
use crate::{
    Context, Scenario,
    app::{App, Config},
    files_support::{self as support},
    input, inspect,
    options_support::SettingsStore,
    panel,
    scenarios::panels_support::{self as ps, LEFT, RIGHT},
    tools_support as tools,
};
use i_slint_core::items::AccessibleRole;
use midnight_core::{LocaleService, PaneId};
use midnight_platform::LocalFileSystem;
use midnight_ui::FileRow;
use slint::platform::Key;
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

const COLUMNS: [&str; 4] = ["Attributes", "Creation time", "File type", "Link target"];
const LIMIT: Duration = Duration::from_secs(5);
const REPORT: &str = "report.txt";
const LINK: &str = "sample-link";

pub fn scenarios() -> Vec<Scenario> {
    vec![Scenario {
        name: "panels_columns",
        isolation: crate::Isolation::Parallel,
        area: "panels",
        summary: "Right-click either Detailed header to show or hide Attributes, Creation time, File type and Link target. Check their values, the retired shortcut, and restore mixed choices after a restart.",
        run: columns,
        timeout: Duration::from_secs(120),
    }]
}

fn config(left: &Path, right: &Path, store: &Arc<SettingsStore>) -> Config {
    let mut config = Config::new(left, right);
    config.width = 1920;
    config.height = 720;
    config.settings = Some(store.clone());
    config.desktop = true;
    config
}

fn file_fixture(folder: &Path) -> Result<(), String> {
    ps::folder(&folder.join("subfolder"))?;
    let report = folder.join(REPORT);
    ps::write(&report, "columns")?;
    // Make the modification time visibly different from the birth time.
    fs::OpenOptions::new()
        .write(true)
        .open(&report)
        .and_then(|file| {
            file.set_times(
                fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000)),
            )
        })
        .map_err(|error| support::io_error(&report, error))
}

fn link_fixture(context: &mut Context, folder: &Path) -> Result<Option<String>, String> {
    let link = folder.join(LINK);
    #[cfg(windows)]
    {
        let _ = context;
        crate::fixtures::junction(&link, &folder.join("subfolder"))?;
    }
    #[cfg(unix)]
    if let Err(error) = std::os::unix::fs::symlink(REPORT, &link) {
        if error.kind() == std::io::ErrorKind::Unsupported {
            context.note(format!(
                "SKIP link value: cannot create the fixture link: {error}"
            ));
            return Ok(None);
        }
        return Err(support::io_error(&link, error));
    }
    fs::read_link(&link)
        .map(|target| Some(target.to_string_lossy().into_owned()))
        .map_err(|error| support::io_error(&link, error))
}

fn in_pane(app: &App, pane: PaneId, x: f32) -> bool {
    let split = app.window.get_left_pane_left() + app.window.get_left_pane_width();
    (x < split) == (pane == LEFT)
}

fn open_menu(app: &mut App, pane: PaneId) -> Result<(), String> {
    let heading = inspect::find_all(app.slint(), AccessibleRole::Button, "Sort by Name")
        .into_iter()
        .map(|item| inspect::center(&item))
        .find(|center| in_pane(app, pane, center.x))
        .ok_or_else(|| format!("no Name heading in the {pane:?} panel"))?;
    ps::right_click(app.slint(), heading);
    if !ps::wait(app, LIMIT, |app| {
        COLUMNS
            .iter()
            .all(|column| inspect::find(app.slint(), AccessibleRole::Checkbox, column).is_some())
    }) {
        return Err(format!(
            "right-clicking the {pane:?} Name heading opened no column menu"
        ));
    }
    Ok(())
}

fn check_menu(app: &App, expected: [bool; 4]) -> Result<(), String> {
    for (column, expected) in COLUMNS.into_iter().zip(expected) {
        let item = inspect::find(app.slint(), AccessibleRole::Checkbox, column)
            .ok_or_else(|| format!("column menu is missing the {column:?} checkbox"))?;
        if tools::checked(&item) != expected {
            return Err(format!("{column} checkbox should be checked={expected}"));
        }
    }
    Ok(())
}

fn headings(app: &App, pane: PaneId) -> [bool; 4] {
    let mut shown = [false; 4];
    if let Some(root) = inspect::roots(app.slint()).first() {
        inspect::walk(root, &mut |item| {
            if item.is_visible()
                && item.accessible_role() == AccessibleRole::Text
                && let Some(label) = inspect::label(item)
                && let Some(index) = COLUMNS.iter().position(|column| *column == label)
                && in_pane(app, pane, inspect::center(item).x)
            {
                shown[index] = true;
            }
        });
    }
    shown
}

fn check_headings(app: &mut App, expected: [bool; 4]) -> Result<(), String> {
    if !ps::wait(app, LIMIT, |app| {
        [LEFT, RIGHT]
            .into_iter()
            .all(|pane| headings(app, pane) == expected)
    }) {
        return Err(format!(
            "column visibility in {:?} order: left {:?}, right {:?}, expected {expected:?}",
            COLUMNS,
            headings(app, LEFT),
            headings(app, RIGHT)
        ));
    }
    Ok(())
}

fn row(app: &App, pane: PaneId, name: &str) -> Option<FileRow> {
    app.rows(pane).into_iter().find(|entry| entry.name == name)
}

fn visible_cell(app: &App, pane: PaneId, name: &str, value: &str) -> bool {
    let Some(row) = panel::row_center(app, pane, name) else {
        return false;
    };
    inspect::find_all(app.slint(), AccessibleRole::Text, value)
        .iter()
        .any(|item| {
            let (x, y, width, height) = inspect::rect(item);
            width > 0.0 && y <= row.y && row.y < y + height && in_pane(app, pane, x)
        })
}

fn check_values(
    app: &mut App,
    context: &mut Context,
    pane: PaneId,
    folder: &Path,
    link_target: Option<&str>,
) -> Result<(), String> {
    let report = folder.join(REPORT);
    let native = LocalFileSystem::new(None);
    let created = fs::metadata(&report)
        .map_err(|error| support::io_error(&report, error))?
        .created();
    let expected_time = created
        .as_ref()
        .ok()
        .and_then(|&time| native.format_datetime(time))
        .map(|time| format!("{} {}", time.date, time.time));
    if let Err(error) = &created {
        context.note(format!("SKIP {pane:?} creation value: {error}"));
    }
    if !ps::wait(app, LIMIT, |app| {
        let Some(report) = row(app, pane, REPORT) else {
            return false;
        };
        let time_matches = match (&created, &expected_time) {
            (Ok(_), Some(expected)) => report.creation_time.as_str() == expected,
            (Ok(_), None) => report.creation_time.ends_with(" UTC"),
            (Err(_), _) => true,
        } && (created.is_err()
            || visible_cell(app, pane, REPORT, &report.creation_time));
        let link_matches = link_target.is_none_or(|expected| {
            let file_type = if cfg!(windows) {
                "Folder link"
            } else {
                "Symbolic link"
            };
            row(app, pane, LINK).is_some_and(|link| {
                link.file_type == file_type
                    && link.link_target.as_str() == expected
                    && visible_cell(app, pane, LINK, expected)
            })
        });
        !report.attributes.is_empty()
            && visible_cell(app, pane, REPORT, &report.attributes)
            && time_matches
            && report.file_type == "TXT file"
            && visible_cell(app, pane, REPORT, "TXT file")
            && report.link_target.is_empty()
            && row(app, pane, "subfolder").is_some_and(|folder| folder.file_type == "Folder")
            && link_matches
    }) {
        return Err(format!(
            "{pane:?} panel metadata did not match: report {:?}, link {:?}, local creation time {expected_time:?}, target {link_target:?}",
            row(app, pane, REPORT).map(|row| (
                row.attributes,
                row.creation_time,
                row.file_type,
                row.link_target
            )),
            row(app, pane, LINK).map(|row| (row.file_type, row.link_target))
        ));
    }
    Ok(())
}

fn columns(context: &mut Context) -> Result<(), String> {
    let root = support::scratch(context, "columns")?;
    let left = root.join("left");
    let right = root.join("right");
    for folder in [&left, &right] {
        file_fixture(folder)?;
    }
    let link_target = link_fixture(context, &left)?;
    let store = SettingsStore::new();
    let mut app = App::start(config(&left, &right, &store));
    check_headings(&mut app, [false; 4])?;
    let original_sort = (app.window.get_left_sort(), app.window.get_left_descending());
    open_menu(&mut app, LEFT)?;
    check_menu(&app, [false; 4])?;
    let mut selected = [false; 4];
    for (index, column) in COLUMNS.iter().enumerate() {
        input::click(app.slint(), AccessibleRole::Checkbox, column)?;
        selected[index] = true;
        check_headings(&mut app, selected)?;
        check_menu(&app, selected)?;
    }
    app.screenshot(context, "detailed-columns-menu", "All four columns checked");
    input::key(app.slint(), Key::Escape);
    app.settle();
    if tools::popup_open(app.slint())
        || (app.window.get_left_sort(), app.window.get_left_descending()) != original_sort
    {
        return Err("editing columns changed the sort or Escape left the header menu open".into());
    }
    check_values(&mut app, context, LEFT, &left, link_target.as_deref())?;
    check_values(&mut app, context, RIGHT, &right, None)?;

    panel::focus_list(&mut app, LEFT)?;
    input::chord(app.slint(), &[Key::Control, Key::Shift], "h");
    check_headings(&mut app, [true; 4])?;
    open_menu(&mut app, RIGHT)?;
    check_menu(&app, [true; 4])?;
    for (index, column) in COLUMNS.iter().enumerate() {
        input::click(app.slint(), AccessibleRole::Checkbox, column)?;
        selected[index] = false;
        check_headings(&mut app, selected)?;
        check_menu(&app, selected)?;
    }
    for column in ["Creation time", "Link target"] {
        input::click(app.slint(), AccessibleRole::Checkbox, column)?;
        app.settle();
    }
    let mixed = [false, true, false, true];
    check_menu(&app, mixed)?;
    input::key(app.slint(), Key::Escape);
    if !ps::wait(&mut app, LIMIT, |_| {
        let saved = store.current();
        store.saves() > 0
            && [
                saved.show_attributes_column,
                saved.show_creation_time_column,
                saved.show_file_type_column,
                saved.show_link_target_column,
            ] == mixed
    }) {
        return Err("the mixed column choices did not reach the settings store".into());
    }
    app.shutdown()?;
    drop(app);

    let mut restarted = App::start(config(&left, &right, &store));
    check_headings(&mut restarted, mixed)?;
    open_menu(&mut restarted, LEFT)?;
    check_menu(&restarted, mixed)?;
    input::key(restarted.slint(), Key::Escape);
    restarted.shutdown()?;
    context.note("Both Details headers show the saved combination after restart");
    Ok(())
}
