//! The Find window where its behavior depends on size, density and theme: no clipped
//! or overlapping controls at its preferred size, narrow and compact (Blue, Dark and
//! Touch with large text); a narrow window keeps Add and Remove side by side beside
//! Search folders and puts Browse… and OK under the typed path, and scrolls the result
//! columns sideways with Left and Right; a compact window names its field "Query", hides
//! the query area while a search runs and, with text larger than 20 px, shows the idle
//! status above the results; a column drag never sorts and its width is kept for the
//! next search. The fitted footer: every action a button in its order, those that show
//! their glyphs alone (or, in a footer narrower than its glyphs, leave the row) the first
//! of their order, each whole and 8 px from the next, at 1000, 560 and 320 px and with
//! 32 px text at 320×200; Help, not an action, whole at the left edge, beside the footer
//! or under it; a glyph-only button names its action on its tooltip, runs by pointer and
//! from the keyboard (Tab, Enter) and keeps the keyboard when a wider window gives it its
//! caption.
use crate::{
    Context,
    app::{self, App, Config},
    input, inspect,
    options_support::SettingsStore,
    scenarios::find_support::{self as find, BASE, Findings, Query, open_find, search},
    tools_support::{self as tools, Tool},
};
use i_slint_core::items::AccessibleRole;
use midnight_core::{PreferenceTheme, UiDensity};
use slint::{
    LogicalPosition,
    platform::{Key, WindowAdapter},
};
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

/// The UI review's layout checks for the Find window at `width` × `height`.
fn layout_clean(
    app: &mut App,
    context: &mut Context,
    window: &Tool,
    (width, height): (u32, u32),
    name: &str,
) -> Result<(), String> {
    app::layout_tool(window, width, height);
    app.settle();
    let _ = app::render(window);
    let problems: Vec<String> = inspect::check_layout(window.window(), width as f32, height as f32)
        .into_iter()
        .map(|finding| format!("{}: {}", finding.kind, finding.detail))
        .collect();
    app.screenshot_window(
        context,
        window,
        name,
        &format!("The Find window at {width}×{height}"),
    );
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{name} at {width}×{height}: {problems:?}"))
    }
}

fn rect(window: &Tool, role: AccessibleRole, label: &str) -> Result<inspect::Rect, String> {
    tools::control(window.window(), role, label).map(|item| inspect::rect(&item))
}

fn tree(root: &Path) -> Result<(), String> {
    let now = SystemTime::now();
    for index in 0..40 {
        tools::write_at(
            &root
                .join(format!("folder-{}", index % 4))
                .join(format!("a-rather-long-result-name-{index:02}.txt")),
            b"layout\n",
            now,
        )?;
    }
    std::fs::create_dir_all(root.join("slow")).map_err(|error| error.to_string())?;
    tools::sparse(&root.join("slow/huge.txt"), 1 << 30)
}

pub fn layout(context: &mut Context) -> Result<(), String> {
    let root = context.work.join("layout");
    tree(&root)?;
    let mut findings = Findings::default();
    let mut config = Config::new(&root, &context.work);
    // The footer's Copy details reaches the in-process clipboard.
    config.clipboard = true;
    let mut app = App::start(config);
    let window = open_find(&mut app)?;
    findings.check(
        "Blue at the preferred size",
        layout_clean(&mut app, context, &window, (780, 560), "blue-780"),
    );
    findings.check("a narrow window", narrow(&mut app, context, &window));
    findings.check("shortened result paths", path_tails(&mut app, &window));
    findings.check("columns", columns(&mut app, &window));
    findings.check(
        "a compact window",
        compact(&mut app, context, &window, false),
    );
    findings.check(
        "the footer and its glyph-only buttons",
        footer_glyphs(&mut app, context, &window, &root),
    );
    find::close(&mut app, &window);
    app.shutdown()?;
    // The largest text Options offers (32 px) at the minimum size: every footer button
    // stays whole.
    let store = SettingsStore::seeded(|preferences| preferences.desktop_font_size = 32);
    let mut config = Config::new(&root, &context.work);
    config.settings = Some(store);
    let mut app = App::start(config);
    let window = open_find(&mut app)?;
    findings.check(
        "the footer with 32 px text at 320×200",
        footer_large_text(&mut app, context, &window),
    );
    find::close(&mut app, &window);
    app.shutdown()?;

    let mut config = Config::new(&root, &context.work);
    config.theme = PreferenceTheme::Dark;
    let mut app = App::start(config);
    let window = open_find(&mut app)?;
    findings.check(
        "Dark at the preferred size",
        layout_clean(&mut app, context, &window, (780, 560), "dark-780"),
    );
    findings.check(
        "Dark narrow",
        layout_clean(&mut app, context, &window, (560, 520), "dark-560"),
    );
    find::close(&mut app, &window);
    app.shutdown()?;

    // Touch with 24 px text: wider "narrow" threshold, idle status in the query area.
    let store = SettingsStore::seeded(|preferences| preferences.touch_font_size = 24);
    let mut config = Config::new(&root, &context.work);
    config.density = UiDensity::Touch;
    config.settings = Some(store);
    let mut app = App::start(config);
    let window = open_find(&mut app)?;
    findings.check(
        "Touch with large text",
        layout_clean(&mut app, context, &window, (900, 640), "touch-900"),
    );
    findings.check("Touch compact", compact(&mut app, context, &window, true));
    find::close(&mut app, &window);
    app.shutdown()?;
    context.note("Find window layout clean in Blue, Dark and Touch (24 px) at preferred, narrow and compact sizes; narrow stacking and sideways column scrolling; compact Query field, hidden query area while searching, status above the results with large text; a column drag never sorts and its width is kept");
    findings.into_result()
}

/// The query page's footer actions, in order, and the order in which they show their
/// glyphs alone (and, in a footer narrower than its glyphs, leave the row).
const QUERY_ACTIONS: [&str; 6] = ["Find", "Go to file", "View", "Edit", "Open", "Copy details"];
const QUERY_DROPS: [&str; 5] = ["Copy details", "Open", "Edit", "View", "Go to file"];
/// The Find Log's.
const LOG_ACTIONS: [&str; 2] = ["Focus", "Copy"];
const LOG_DROPS: [&str; 1] = ["Copy"];
/// Find's room between Help and the footer's first button (`help-gap` in
/// `find-window.slint`).
const HELP_GAP: f32 = 6.0;

/// Find's Help, the separate button left of the footer's actions (`beside`: on their row),
/// or a problem: whole in the window (always reachable), as far from the window's left
/// edge as Close from its right (both at the content edge), and either on the footer's
/// row, at least `HELP_GAP` before its first button while the footer keeps all of its
/// `actions` (Help moves under the footer before one of them would leave the row), or
/// under the footer's row.
fn help_rules(
    window: &slint::Window,
    footer: &tools::Footer,
    beside: Option<&tools::Action>,
    actions: usize,
    (width, height): (u32, u32),
) -> Vec<String> {
    let mut problems = Vec::new();
    let help = match beside {
        Some(help) => help.rect,
        None => match tools::control(window, AccessibleRole::Button, "Help") {
            Ok(item) => inspect::visible_rect(&item).unwrap_or_else(|| inspect::rect(&item)),
            Err(error) => return vec![error],
        },
    };
    let (x, y, w, h) = help;
    if x < -0.5 || y < -0.5 || x + w > width as f32 + 0.5 || y + h > height as f32 + 0.5 {
        problems.push(format!("Help at {help:?} is not whole in the window"));
    }
    let close = footer.dismiss.rect;
    let right_margin = width as f32 - (close.0 + close.2);
    if (x - right_margin).abs() > 1.0 {
        problems.push(format!(
            "Help at {help:?} is {x:.1} px from the left edge, Close at {close:?} {right_margin:.1} px from the right"
        ));
    }
    if beside.is_some() {
        if footer.buttons.len() != actions {
            problems.push(format!(
                "Help stays beside a footer that keeps {:?} of its {actions} actions",
                footer.labels()
            ));
        }
        let first = footer.buttons.first().map_or(close, |action| action.rect);
        let gap = first.0 - (x + w);
        if gap < HELP_GAP - 0.5 {
            problems.push(format!(
                "Help and the footer's first button are {gap:.1} px apart, less than {HELP_GAP}"
            ));
        }
    } else if y < close.1 + close.3 - 0.5 {
        problems.push(format!(
            "Help at {help:?} is neither on the footer's row nor under it (Close at {close:?})"
        ));
    }
    problems
}

/// The fitted footer at `size`: its buttons are the page's actions in their order, less
/// any that a footer narrower than its glyphs took out, the first of `drops`; along
/// `drops` the actions leave the row first, then show their glyphs alone, then their
/// captions, and the others (and Close) show their glyphs alone only when all of `drops`
/// do; every button (Close included) is whole inside the window, 8 px from the next, and
/// no layout finding names one of them. With `help` (Find's query page) Help is no action
/// of the row: it keeps its own rules (`help_rules`) and is left out of the returned footer.
fn footer_fit(
    app: &mut App,
    context: &mut Context,
    window: &Tool,
    (width, height): (u32, u32),
    (actions, drops): (&[&str], &[&str]),
    help: bool,
    name: &str,
) -> Result<tools::Footer, String> {
    app::layout_tool(window, width, height);
    app.settle();
    let w = window.window();
    let mut footer =
        tools::footer_actions(app, w, "Close").map_err(|error| format!("{name}: {error}"))?;
    let help_beside = help
        .then(|| {
            footer
                .buttons
                .iter()
                .position(|action| action.label == "Help")
        })
        .flatten()
        .map(|index| footer.buttons.remove(index));
    app.screenshot_window(
        context,
        window,
        name,
        &format!("The footer at {width}×{height}"),
    );
    let shown = footer.labels();
    let glyphs = footer.glyph_labels();
    let has = |labels: &[String], label: &str| labels.iter().any(|shown| shown == label);
    let mut problems = Vec::new();
    if help {
        problems.extend(help_rules(
            w,
            &footer,
            help_beside.as_ref(),
            actions.len(),
            (width, height),
        ));
    }
    let in_order: Vec<String> = actions
        .iter()
        .filter(|label| has(&shown, label))
        .map(|label| (*label).to_owned())
        .collect();
    if shown != in_order {
        problems.push(format!(
            "the buttons {shown:?} are not actions of {actions:?} in their order"
        ));
    }
    // 2: not a button, 1: its glyph alone, 0: its caption.
    let step = |label: &str| {
        if !has(&shown, label) {
            2u8
        } else if has(&glyphs, label) {
            1
        } else {
            0
        }
    };
    let steps: Vec<u8> = drops.iter().map(|label| step(label)).collect();
    if steps.windows(2).any(|pair| pair[0] < pair[1]) {
        problems.push(format!(
            "along {drops:?} the actions are not gone, then glyphs, then captioned: buttons {shown:?}, glyphs {glyphs:?}"
        ));
    }
    let captioned = steps.contains(&0);
    for label in actions.iter().filter(|label| !drops.contains(label)) {
        if !has(&shown, label) {
            problems.push(format!("{label:?} left the row: {shown:?}"));
        } else if captioned && has(&glyphs, label) {
            problems.push(format!(
                "{label:?} shows its glyph alone while an action of {drops:?} keeps its caption: {glyphs:?}"
            ));
        }
    }
    if footer.dismiss.glyph_only && actions.iter().any(|label| step(label) == 0) {
        problems.push(format!(
            "Close shows its glyph alone while an action keeps its caption: {glyphs:?}"
        ));
    }
    let mut row: Vec<&tools::Action> = footer.buttons.iter().collect();
    row.push(&footer.dismiss);
    row.sort_by(|a, b| a.rect.0.total_cmp(&b.rect.0));
    for action in &row {
        let (x, y, w, h) = action.rect;
        if x < -0.5 || y < -0.5 || x + w > width as f32 + 0.5 || y + h > height as f32 + 0.5 {
            problems.push(format!(
                "{:?} at {:?} is not whole in the window",
                action.label, action.rect
            ));
        }
    }
    for pair in row.windows(2) {
        let gap = pair[1].rect.0 - (pair[0].rect.0 + pair[0].rect.2);
        if (gap - 8.0).abs() > 0.75 {
            problems.push(format!(
                "{:?} and {:?} are {gap:.1} px apart, not 8",
                pair[0].label, pair[1].label
            ));
        }
    }
    let _ = app::render(window);
    let mut labels: Vec<&str> = row.iter().map(|action| action.label.as_str()).collect();
    if help {
        labels.push("Help");
    }
    for finding in inspect::check_layout(w, width as f32, height as f32) {
        // Findings quote the controls they name.
        if labels
            .iter()
            .any(|label| finding.detail.contains(&format!("{label:?}")))
        {
            problems.push(format!("{}: {}", finding.kind, finding.detail));
        }
    }
    if problems.is_empty() {
        Ok(footer)
    } else {
        Err(format!(
            "{name} ({width}×{height}): {}",
            problems.join("; ")
        ))
    }
}

/// The tooltip of the footer button `label` names its action on its first line.
fn tooltip_names(app: &mut App, window: &Tool, label: &str) -> Result<(), String> {
    let w = window.window();
    let item = inspect::find(w, AccessibleRole::Button, label)
        .ok_or_else(|| format!("no {label:?} button"))?;
    let texts = tools::hover_tooltip(app, w, &item);
    input::move_to(w, LogicalPosition::new(4.0, 4.0));
    app.settle();
    if texts.iter().any(|text| text.lines().next() == Some(label)) {
        Ok(())
    } else {
        Err(format!(
            "the glyph-only {label:?}'s tooltip does not name it first: {texts:?}"
        ))
    }
}

/// The footer fits its actions: every one a button with its caption at 1000 px, Copy
/// details as its glyph alone at 560 px, Go to file as its glyph at 320×200, whole and
/// 8 px apart, with Help left of them. A glyph-only button names its action on its
/// tooltip's first line and runs on a click (Copy details) and from the keyboard (Tab to
/// Go to file, Enter); a wider window gives it its caption back and it keeps the keyboard.
/// The Find Log keeps Focus and Copy.
fn footer_glyphs(
    app: &mut App,
    context: &mut Context,
    window: &Tool,
    root: &Path,
) -> Result<(), String> {
    let w = window.window();
    app::layout_tool(window, find::SIZE.0, find::SIZE.1);
    app.settle();
    // The compact check left a content search in the form: back to every name.
    find::fill(app, window, BASE)?;
    let text = find::run(app, window)?;
    if !text.starts_with("Completed") {
        return Err(format!("*.* ended {text:?}"));
    }
    // The first file result: Go to file from the keyboard must bring the panel to it.
    let rows = find::all_rows(app, window)?;
    let chosen = rows
        .iter()
        .find(|row| row.name.ends_with(".txt") && row.size != "<DIR>")
        .cloned()
        .ok_or_else(|| format!("no file among the results {:?}", find::ordered(&rows, root)))?;
    let name = chosen.name.as_str();
    find::select_result(app, window, name, Some(Path::new(&chosen.folder)))?;
    let mut problems = Vec::new();
    let query = (&QUERY_ACTIONS[..], &QUERY_DROPS[..]);
    match footer_fit(app, context, window, (1000, 620), query, true, "footer-1000") {
        Ok(footer) if footer.labels() != QUERY_ACTIONS || !footer.glyph_labels().is_empty() => {
            problems.push(format!(
                "at 1000 px the footer shows {:?}, {:?} as glyphs; every action should show its caption",
                footer.labels(),
                footer.glyph_labels()
            ))
        }
        Ok(_) => {}
        Err(error) => problems.push(error),
    }
    match footer_fit(app, context, window, (560, 420), query, true, "footer-560") {
        // A click on the glyph-only Copy details runs it: it copies the search's status.
        Ok(footer) => match footer
            .buttons
            .iter()
            .find(|action| action.label == "Copy details")
        {
            Some(copy) if copy.glyph_only => {
                if let Err(error) = tooltip_names(app, window, "Copy details") {
                    problems.push(error);
                }
                // Copy details copies the search's progress: the status line without its
                // selection part (" · 1 selected · 7 B").
                let status = find::status(window);
                let line = status
                    .find(" selected")
                    .and_then(|end| status[..end].rfind(" · "))
                    .map_or(status.clone(), |start| status[..start].to_owned());
                let before = tools::clipboard_writes(app);
                let (x, y, width, height) = copy.rect;
                input::click_at(w, LogicalPosition::new(x + width / 2.0, y + height / 2.0));
                app.settle();
                match tools::wait_copied(app, before, "the glyph-only Copy details") {
                    Ok(text) if text.starts_with(&line) => {}
                    Ok(text) => problems.push(format!(
                        "the glyph-only Copy details copied {text:?}, not the status {line:?} first"
                    )),
                    Err(error) => problems.push(error),
                }
            }
            _ => problems.push(format!(
                "at 560×420 Copy details does not show its glyph alone: buttons {:?}, glyphs {:?}",
                footer.labels(),
                footer.glyph_labels()
            )),
        },
        Err(error) => problems.push(error),
    }
    let go_to_file = match footer_fit(
        app,
        context,
        window,
        (320, 200),
        query,
        true,
        "footer-320x200",
    ) {
        Ok(footer) => {
            let go = footer
                .buttons
                .iter()
                .find(|action| action.label == "Go to file" && action.glyph_only)
                .cloned();
            if go.is_none() {
                problems.push(format!(
                    "at 320×200 Go to file is not a glyph-only button: buttons {:?}, glyphs {:?}",
                    footer.labels(),
                    footer.glyph_labels()
                ));
            }
            go
        }
        Err(error) => {
            problems.push(error);
            None
        }
    };
    // The keyboard: Tab to the glyph-only Go to file, whose tooltip names it; Enter runs
    // it on the result under the cursor.
    if let Some(go) = &go_to_file {
        if let Err(error) = tooltip_names(app, window, "Go to file") {
            problems.push(error);
        }
        let mut reached = false;
        for _ in 0..40 {
            if tools::focus_in(w, go.rect) {
                reached = true;
                break;
            }
            input::key(w, Key::Tab);
            app.settle();
        }
        if !reached {
            problems.push("Tab never reached Go to file at 320×200".into());
        } else {
            input::key(w, Key::Return);
            app.settle();
            let wanted = std::path::PathBuf::from(&chosen.folder);
            let target = name.to_owned();
            let moved = (|| {
                let deadline = std::time::Instant::now() + Duration::from_secs(15);
                loop {
                    app.settle();
                    let names = app.names(midnight_core::PaneId::Left);
                    let at = usize::try_from(app.cursor(midnight_core::PaneId::Left))
                        .ok()
                        .and_then(|row| names.get(row).cloned());
                    if app.location(midnight_core::PaneId::Left).as_deref()
                        == Some(wanted.as_path())
                        && at.as_deref() == Some(target.as_str())
                    {
                        return true;
                    }
                    if std::time::Instant::now() >= deadline {
                        return false;
                    }
                    app.idle(Duration::from_millis(20));
                }
            })();
            if !moved {
                problems.push(format!(
                    "Enter on the glyph-only Go to file did not run it: the panel shows {:?}",
                    app.location(midnight_core::PaneId::Left)
                ));
            }
        }
    }
    // Wider, Go to file shows its caption again: the same button keeps the keyboard.
    app::layout_tool(window, find::SIZE.0, find::SIZE.1);
    app.settle();
    if go_to_file.is_some() {
        match tools::footer_actions(app, w, "Close") {
            Ok(footer) => match footer
                .buttons
                .iter()
                .find(|action| action.label == "Go to file")
            {
                Some(go) if !go.glyph_only && tools::focus_in(w, go.rect) => {}
                go => problems.push(format!(
                    "widened, Go to file is {go:?} and the keyboard at {:?}",
                    tools::focused_rect(w)
                )),
            },
            Err(error) => problems.push(error),
        }
    }
    if tools::focused_rect(w).is_none() {
        problems.push("widened, the Find window has no keyboard focus".into());
    }
    // The Find Log keeps Focus and Copy, Copy as its glyph first.
    let line = find::status(window);
    match find::open_log(app, window, &line) {
        Ok(log) => {
            let actions = (&LOG_ACTIONS[..], &LOG_DROPS[..]);
            match footer_fit(
                app,
                context,
                &log,
                (320, 200),
                actions,
                false,
                "log-320x200",
            ) {
                Ok(footer) if footer.labels() != LOG_ACTIONS => problems.push(format!(
                    "the Find Log at 320×200 shows {:?}",
                    footer.labels()
                )),
                Ok(_) => {}
                Err(error) => problems.push(error),
            }
            find::close_log(app, &log);
        }
        Err(error) => problems.push(format!("the status line: {error}")),
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// 32 px text at 320×200: the query page keeps Find and Go to file as buttons, Find as
/// its glyph alone, and the Find Log Focus and Copy, each whole and 8 px apart (on Linux a
/// button used to be cut there). The glyphs do not grow with the text.
fn footer_large_text(app: &mut App, context: &mut Context, window: &Tool) -> Result<(), String> {
    let text = find::run(app, window)?;
    if !text.starts_with("Completed") {
        return Err(format!("*.* ended {text:?}"));
    }
    let mut problems = Vec::new();
    match footer_fit(
        app,
        context,
        window,
        (320, 200),
        (&QUERY_ACTIONS[..], &QUERY_DROPS[..]),
        true,
        "large-text-320x200",
    ) {
        Ok(footer)
            if !footer.labels().iter().any(|label| label == "Go to file")
                || footer.glyph_labels().first().map(String::as_str) != Some("Find") =>
        {
            problems.push(format!(
                "with 32 px text at 320×200 the footer shows {:?}, {:?} as glyphs",
                footer.labels(),
                footer.glyph_labels()
            ))
        }
        Ok(_) => {}
        Err(error) => problems.push(error),
    }
    app::layout_tool(window, find::SIZE.0, find::SIZE.1);
    app.settle();
    let line = find::status(window);
    let log = find::open_log(app, window, &line)?;
    match footer_fit(
        app,
        context,
        &log,
        (320, 200),
        (&LOG_ACTIONS[..], &LOG_DROPS[..]),
        false,
        "large-text-log-320x200",
    ) {
        Ok(footer) if footer.labels() != LOG_ACTIONS => problems.push(format!(
            "with 32 px text the Find Log at 320×200 shows {:?}",
            footer.labels()
        )),
        Ok(_) => {}
        Err(error) => problems.push(error),
    }
    find::close_log(app, &log);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// Below 620 px: Add and Remove, equally wide, side by side right of Search folders on
/// its row (they move under it, and stack, only where even narrower windows lack the
/// room), Browse… and OK under the typed path; the result columns scroll sideways with
/// Right and Left.
fn narrow(app: &mut App, context: &mut Context, window: &Tool) -> Result<(), String> {
    layout_clean(app, context, window, (560, 560), "blue-560")?;
    let w = window.window();
    let folders = rect(window, AccessibleRole::Combobox, "Search folders")?;
    let add = rect(window, AccessibleRole::Button, "Add")?;
    let remove = rect(window, AccessibleRole::Button, "Remove")?;
    let centre = |rect: inspect::Rect| rect.1 + rect.3 / 2.0;
    if add.0 < folders.0 + folders.2 + 1.5
        || remove.0 < add.0 + add.2 + 1.5
        || (remove.2 - add.2).abs() > 0.5
        || (centre(add) - centre(folders)).abs() > 1.0
        || (centre(remove) - centre(folders)).abs() > 1.0
    {
        return Err(format!(
            "narrow: Search folders at {folders:?}, Add at {add:?}, Remove at {remove:?}"
        ));
    }
    input::click_button(w, "Add")?;
    app.settle();
    let field = rect(window, AccessibleRole::TextInput, "Folder to add")?;
    for button in ["Browse…", "OK"] {
        let shown = rect(window, AccessibleRole::Button, button)?;
        if shown.1 < field.1 + field.3 - 0.5 {
            return Err(format!(
                "narrow: {button} at {shown:?} is not under the path at {field:?}"
            ));
        }
    }
    layout_clean(app, context, window, (560, 560), "blue-560-add")?;
    input::key(w, Key::Escape);
    app.settle();
    // Sideways scrolling of the result columns. The form keeps its defaults (*.*,
    // Subfolders), so nothing in the narrow, scrolled query area needs setting.
    let text = find::run(app, window)?;
    find::all_rows(app, window)?;
    if !text.starts_with("Completed") {
        return Err(format!("*.* ended {text:?}"));
    }
    find::select_result(app, window, "a-rather-long-result-name-00.txt", None)?;
    // The headers' places before Right, after it and after Left. One step may scroll a
    // whole column out of view (how far depends on the font), so the first header that
    // stays in view is measured.
    const HEADERS: [&str; 3] = ["Sort by Name", "Sort by Extension", "Sort by Path"];
    let places = |window: &Tool| {
        HEADERS.map(|label| {
            rect(window, AccessibleRole::Button, label)
                .ok()
                .map(|place| place.0)
        })
    };
    let before = places(window);
    input::key(w, Key::RightArrow);
    app.settle();
    let scrolled = places(window);
    input::key(w, Key::LeftArrow);
    app.settle();
    let back = places(window);
    let measured = (0..HEADERS.len()).find_map(|index| {
        Some((
            HEADERS[index],
            before[index]?,
            scrolled[index]?,
            back[index]?,
        ))
    });
    match measured {
        Some((_, before, scrolled, back))
            if scrolled < before - 10.0 && (back - before).abs() <= 0.5 => {}
        _ => {
            return Err(format!(
                "Right and Left in the results: header places {HEADERS:?} at x {before:?} → \
                 {scrolled:?} → {back:?}"
            ));
        }
    }
    Ok(())
}

/// A narrow window shortens the Path cells; like the fed list's Folder cells (and every
/// other shortened path, see `PathText`), they keep the last folder, so results with a
/// common parent folder stay distinct.
fn path_tails(app: &mut App, window: &Tool) -> Result<(), String> {
    app::layout_tool(window, 560, 560);
    app.settle();
    let text = find::run(app, window)?;
    find::all_rows(app, window)?;
    if !text.starts_with("Completed") {
        return Err(format!("*.* ended {text:?}"));
    }
    let (shortened, missing) = missing_tails(window);
    if shortened == 0 {
        return Err("no Path cell is shortened at 560 px wide".into());
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "finding FIND-RESULTS-PATH-TAIL: {} of {shortened} shortened Path cells cut the end of the path and hide its last folder, so results in different folders look alike (the fed list keeps it): {:?}",
        missing.len(),
        missing.first()
    ))
}

/// The number of shown result rows whose Path cell is shortened (its "..." marker
/// shows), and those without the path's last component (`/folder`): (row, the texts the
/// row shows).
fn missing_tails(window: &Tool) -> (usize, Vec<(String, Vec<String>)>) {
    let _ = app::render(window);
    let mut shortened_rows = 0;
    let mut missing = Vec::new();
    if let Some(list) = inspect::find(window.window(), AccessibleRole::List, "Find results") {
        inspect::walk(&list, &mut |item| {
            if item.accessible_role() == AccessibleRole::ListItem
                && inspect::visible_rect(item).is_some()
                && let Some(label) = inspect::label(item)
            {
                let row = find::parse_row(&label, 0, false);
                let tail = Path::new(&row.folder)
                    .file_name()
                    .map(|name| format!("{}{}", std::path::MAIN_SEPARATOR, name.to_string_lossy()))
                    .unwrap_or_default();
                let texts = tools::item_texts(item);
                // A shortened path shows the omission marker; its label keeps the whole
                // text, cut by its width.
                if texts.iter().any(|text| text == "...") {
                    shortened_rows += 1;
                    if !texts.contains(&tail) {
                        missing.push((row.name, texts));
                    }
                }
            }
        });
    }
    (shortened_rows, missing)
}

/// A separator drag resizes without sorting; the width is kept for the next search.
fn columns(app: &mut App, window: &Tool) -> Result<(), String> {
    app::layout_tool(window, 1300, 900);
    app.settle();
    let w = window.window();
    let (_, rows) = search(app, window, BASE)?;
    let order: Vec<String> = rows.iter().map(|row| row.name.clone()).collect();
    let before = rect(window, AccessibleRole::Button, "Sort by Name")?;
    let grip = LogicalPosition::new(before.0 + before.2 + 5.0, before.1 + before.3 / 2.0);
    input::drag(w, grip, LogicalPosition::new(grip.x + 40.0, grip.y), 6);
    app.settle();
    let after = rect(window, AccessibleRole::Button, "Sort by Name")?;
    if (after.2 - before.2 - 40.0).abs() > 1.5 {
        return Err(format!(
            "the Name separator drag changed its width {:.0} → {:.0}",
            before.2, after.2
        ));
    }
    app.idle(Duration::from_millis(200));
    let now: Vec<String> = find::all_rows(app, window)?
        .iter()
        .map(|row| row.name.clone())
        .collect();
    if now != order
        || !inspect::visible_texts(w)
            .iter()
            .any(|text| text == "Name ↑")
    {
        return Err("a separator drag sorted the results".into());
    }
    let (_, _) = search(
        app,
        window,
        Query {
            masks: "*.txt",
            ..BASE
        },
    )?;
    let kept = rect(window, AccessibleRole::Button, "Sort by Name")?;
    if (kept.2 - after.2).abs() > 0.5 {
        return Err(format!(
            "the next search reset the Name width {:.0} → {:.0}",
            after.2, kept.2
        ));
    }
    Ok(())
}

/// Every text of the window, shown or scrolled away.
fn all_texts(window: &Tool) -> Vec<String> {
    let mut texts = Vec::new();
    for root in inspect::roots(window.window()) {
        inspect::walk(&root, &mut |item| {
            if let Some(text) = tools::text_of(item)
                && !text.trim().is_empty()
            {
                texts.push(text);
            }
        });
    }
    texts
}

/// Every status line of the window, shown or scrolled away: their rectangles.
fn status_rects(window: &Tool) -> Vec<inspect::Rect> {
    let mut found = Vec::new();
    for root in inspect::roots(window.window()) {
        inspect::walk(&root, &mut |item| {
            if item.accessible_role() == AccessibleRole::Button
                && inspect::label(item).is_some_and(|label| find::is_status(&label))
            {
                found.push(inspect::rect(item));
            }
        });
    }
    found
}

/// Whether a status line is under the results list, and whether one is in the query
/// area above it. A line in the query area counts as above even where that area's
/// scroller holds it out of view, below its viewport and so below the list in window
/// coordinates: the area that clips it ends above the list. Whether a status line is
/// in view is checked separately.
fn status_places(window: &Tool) -> Result<(bool, bool), String> {
    let list = rect(window, AccessibleRole::List, "Find results")?;
    let (mut under, mut above) = (false, false);
    for root in inspect::roots(window.window()) {
        inspect::walk(&root, &mut |item| {
            if item.accessible_role() == AccessibleRole::Button
                && inspect::label(item).is_some_and(|label| find::is_status(&label))
            {
                let shown = inspect::rect(item);
                let in_area_above =
                    inspect::clip_rect(item).is_some_and(|clip| clip.1 + clip.3 <= list.1 + 1.0);
                if in_area_above || shown.1 + shown.3 <= list.1 + 1.0 {
                    above = true;
                } else if shown.1 >= list.1 + list.3 - 1.0 {
                    under = true;
                }
            }
        });
    }
    Ok((under, above))
}

/// Below 360 px high: the field is "Query"; while a search runs the query area is
/// hidden and the results keep the status under them; idle, text over 20 px moves the
/// status into the query area. The form is filled at full size (a short window scrolls
/// its query area), then the window is made short.
fn compact(
    app: &mut App,
    context: &mut Context,
    window: &Tool,
    large_text: bool,
) -> Result<(), String> {
    let size = (700, 340);
    let name = if large_text {
        "touch-700x340"
    } else {
        "blue-700x340"
    };
    let w = window.window();
    app::layout_tool(window, find::SIZE.0, find::SIZE.1);
    find::fill(app, window, BASE)?;
    // A layout finding is reported with the compact checks below, not instead of them.
    let mut problems = Vec::new();
    if let Err(problem) = layout_clean(app, context, window, size, name) {
        problems.push(problem);
    }
    // The label may be scrolled out of the short query area: look at every text.
    let labels = all_texts(window);
    if !labels.iter().any(|text| text == "Query") || labels.iter().any(|text| text == "File name") {
        problems.push(format!(
            "a compact window does not call the field Query: {labels:?}"
        ));
        return Err(problems.join("\n"));
    }
    // An idle status: in the query area with large text, under the results otherwise.
    let text = find::run(app, window)?;
    app.settle();
    let (under, above) = status_places(window)?;
    if (under, above) != (!large_text, large_text) {
        problems.push(format!(
            "compact, large text {large_text}: after {text:?} a status under the results {under}, above them {above}"
        ));
        return Err(problems.join("\n"));
    }
    // Shown there, not only placed there: the user sees how the search ended.
    let _ = app::render(window);
    app.screenshot_window(
        context,
        window,
        &format!("{name}-idle"),
        "A compact window after a search",
    );
    if !inspect::labels(w, AccessibleRole::Button)
        .iter()
        .any(|label| find::is_status(label))
    {
        let query = rect(window, AccessibleRole::TextInput, "File name masks").ok();
        problems.push(format!(
            "finding FIND-COMPACT-STATUS-HIDDEN: after {text:?} no status line is in view in the {}×{} window (large text {large_text}); status lines at {:?}, the query field at {query:?}",
            size.0,
            size.1,
            status_rects(window)
        ));
    }
    // A running search hides the query area; the status stays under the results.
    app::layout_tool(window, find::SIZE.0, find::SIZE.1);
    app.settle();
    let slow = context.work.join("layout/slow");
    find::add_root(app, window, &slow, false)?;
    find::fill(
        app,
        window,
        Query {
            content: Some("needle"),
            ..BASE
        },
    )?;
    app::layout_tool(window, size.0, size.1);
    app.settle();
    tools::click_last(w, "Find")?;
    let watched = window.clone();
    app.until("the compact search to run", move |_| {
        find::status(&watched).starts_with("Searching")
    });
    app.settle();
    let _ = app::render(window);
    let hidden = inspect::find(w, AccessibleRole::TextInput, "File name masks")
        .and_then(|item| inspect::visible_rect(&item))
        .is_none_or(|(_, _, _, height)| height < 2.0);
    let (under, above) = status_places(window)?;
    app.screenshot_window(
        context,
        window,
        &format!("{name}-running"),
        "A compact window while searching",
    );
    tools::click_last(w, "Stop")?;
    let watched = window.clone();
    app.until("the compact search to stop", move |_| {
        find::status(&watched).starts_with("Cancelled")
    });
    app::layout_tool(window, find::SIZE.0, find::SIZE.1);
    app.settle();
    find::remove_root(app, window, &slow)?;
    if !hidden || !under || above {
        problems.push(format!(
            "while a compact search runs: query area hidden {hidden}, status under the results {under}, above them {above}"
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}
