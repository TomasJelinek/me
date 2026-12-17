//! Compare archive members through the installed filesystem and the Compare files shortcut.
use crate::{
    Context,
    app::{App, Config},
    encode, input, panel,
    scenarios::journeys_support,
    viewers_stage,
    viewers_support::{self as support, generated},
};
use midnight_core::PaneId;
use slint::{
    ComponentHandle,
    platform::{Key, WindowEvent},
};
use std::time::{Duration, Instant};

pub const TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub(super) const DIFFERENT: i32 = 3;
const IDENTICAL: i32 = 1;
const LEFT: PaneId = PaneId::Left;
const RIGHT: PaneId = PaneId::Right;
const SAME_NAME: &str = "readme.txt";
const UNICODE_NAME: &str = "ünïcödé 🦀.txt";
const ARCHIVE_TEXT: &str = "Inside the bundle.";
const NATIVE_TEXT: &str = "From the native directory.";
const ZIP_TEXT: &str = "From a second archive.";
const UNICODE_TEXT: &str = "Unicode member name";

pub fn compare(context: &mut Context) -> Result<(), String> {
    viewers_stage::run(context, TIMEOUT, run)
}

/// Compare through the main window, and verify the verdict and both rendered columns.
pub(super) fn compare_text(
    app: &mut App,
    context: &mut Context,
    verdict: i32,
    samples: [&str; 2],
    shot: (&str, &str),
) -> Result<(), String> {
    let before = support::plugins(app)?.compared.borrow().len();
    input::chord(app.slint(), &[Key::Control, Key::Shift], "c");
    app.settle();
    let window = support::plugins(app)?
        .compared
        .borrow()
        .get(before)
        .and_then(|opened| opened.window.upgrade())
        .ok_or_else(|| {
            format!(
                "Ctrl+Shift+C opened no comparator; notice {:?}",
                app.notice()
            )
        })?;
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let deadline = Instant::now() + Duration::from_secs(45);
    let result = loop {
        app.settle();
        support::paint_tool_windows(app);
        if window.get_choosing_files() {
            break Err(format!(
                "Compare files asked for paths for {samples:?}: {:?}",
                window.get_status()
            ));
        }
        let text = window.get_accessible_text();
        let rendered = samples.iter().enumerate().all(|(side, sample)| {
            text.lines()
                .filter_map(|line| line.split_once('\t'))
                .any(|(left, right)| [left, right][side].contains(*sample))
        });
        if window.get_identity_state() == verdict
            && !window.get_bytes_mode()
            && !window.get_image_mode()
            && rendered
        {
            let software = support::software_window(app, window.window())
                .ok_or("the comparator is not visible")?;
            app.screenshot_window(context, &software, shot.0, shot.1);
            break Ok(());
        }
        if Instant::now() >= deadline {
            break Err(format!(
                "expected text verdict {verdict} and columns {samples:?}; got {} ({:?}), rendered {:?}",
                window.get_identity_state(),
                window.get_status(),
                text.chars().take(200).collect::<String>()
            ));
        }
        app.idle(Duration::from_millis(15));
    };
    input::key(window.window(), Key::Escape);
    journeys_support::wait(
        app,
        "Escape to close the comparator",
        Duration::from_secs(10),
        |app| support::software_window(app, window.window()).is_none(),
    )?;
    app.slint()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    app.settle();
    result
}

fn enter(app: &mut App, pane: PaneId, name: &str, next: &str) -> Result<(), String> {
    let shown_path = |app: &App| match pane {
        PaneId::Left => app.window.get_left_path(),
        PaneId::Right => app.window.get_right_path(),
    };
    panel::select_row(app, pane, name)?;
    let previous = shown_path(app);
    input::key(app.slint(), Key::Return);
    journeys_support::wait(
        app,
        &format!("{pane:?} panel to enter {name}"),
        Duration::from_secs(30),
        |app| {
            shown_path(app) != previous
                && !app.loading(pane)
                && app.names(pane).iter().any(|name| name == next)
        },
    )
}

fn run(context: &mut Context) -> Result<(), String> {
    let archive = context.fixture.path("archives/source.tar.gz");
    let native = context.work.join("native");
    generated::write(&native, SAME_NAME, format!("{NATIVE_TEXT}\n"))?;
    generated::write(&native, UNICODE_NAME, format!("{UNICODE_TEXT}\n"))?;
    generated::write(
        &native,
        "other.zip",
        encode::zip(&[encode::Member::file(SAME_NAME, ZIP_TEXT)]),
    )?;

    let mut config = Config::new(archive.parent().ok_or("archive has no parent")?, &native);
    config.plugins = Some(context.work.join("plugins"));
    let mut app = App::start(config);
    enter(&mut app, LEFT, "source.tar.gz", "bundle")?;
    enter(&mut app, LEFT, "bundle", SAME_NAME)?;
    for (active, opposite, shot) in [(LEFT, RIGHT, "from-archive"), (RIGHT, LEFT, "from-native")] {
        panel::select_row(&mut app, opposite, UNICODE_NAME)?;
        panel::select_row(&mut app, active, SAME_NAME)?;
        compare_text(
            &mut app,
            context,
            DIFFERENT,
            [ARCHIVE_TEXT, NATIVE_TEXT],
            (
                shot,
                "Same-name archive and native files with different contents",
            ),
        )?;
    }
    panel::select_row(&mut app, LEFT, UNICODE_NAME)?;
    compare_text(
        &mut app,
        context,
        IDENTICAL,
        [UNICODE_TEXT; 2],
        (
            "identical",
            "Byte-identical Unicode-named archive and native files",
        ),
    )?;

    journeys_support::mark(&mut app, LEFT, &[SAME_NAME, UNICODE_NAME])?;
    compare_text(
        &mut app,
        context,
        DIFFERENT,
        [ARCHIVE_TEXT, UNICODE_TEXT],
        ("two-members", "Two marked files inside the same archive"),
    )?;
    journeys_support::mark(&mut app, LEFT, &[])?;

    enter(&mut app, RIGHT, "other.zip", SAME_NAME)?;
    panel::select_row(&mut app, RIGHT, SAME_NAME)?;
    compare_text(
        &mut app,
        context,
        DIFFERENT,
        [ARCHIVE_TEXT, ZIP_TEXT],
        (
            "two-archives",
            "Same-name members in two independently mounted archives",
        ),
    )?;

    context.note("Compare files paired by name with an unrelated opposite cursor, verified identical Unicode-named files, and rendered two members from the same or different archives.");
    app.shutdown()
}
