//! The production sign-in surface, without a LAN dependency. A separate MainWindow
//! uses the same embedded popup as the application; only its credential callbacks
//! are recorded here. Provider authentication is covered by engine/provider tests.
use crate::{
    Context, Scenario,
    app::{App, Config},
    input, inspect,
    scenarios::ui_gate::{self as gate, Issue, Target},
};
use i_slint_core::{accessibility::AccessibleStringProperty, items::AccessibleRole};
use midnight_ui::{MainWindow, NetworkSignIn, Theme};
use slint::{ComponentHandle, platform::Key};
use std::{cell::RefCell, rc::Rc, time::Duration};

pub fn scenarios() -> Vec<Scenario> {
    vec![Scenario {
        name: "network_sign_in",
        isolation: crate::Isolation::Parallel,
        area: "panels",
        summary: "Network sign-in: all fields fully visible on opening at desktop, large-font, touch and short sizes; layout/contrast gate, masked credentials, keyboard submission, cleared password, error state and Escape/header/Cancel dismissal. No network server required.",
        run: check,
        timeout: Duration::from_secs(5 * 60),
    }]
}

/// A scrolling container must not excuse a partly hidden credential field on opening.
fn fields_visible(window: &slint::Window) -> Vec<Issue> {
    let roots = gate::checked_roots(window, false);
    let Some(root) = roots.last() else {
        return vec![Issue::new(gate::CUT_OFF, "missing sign-in popup")];
    };
    let nodes = gate::nodes(window, root);
    ["Username", "Password", "Domain (optional)"]
        .into_iter()
        .filter_map(|label| {
            let whole = nodes.iter().any(|node| {
                node.role == AccessibleRole::TextInput
                    && node.label == label
                    && node.shown.is_some_and(|shown| {
                        let rect = node.rect;
                        (shown.0 - rect.0).abs() < 0.5
                            && (shown.1 - rect.1).abs() < 0.5
                            && (shown.2 - rect.2).abs() < 0.5
                            && (shown.3 - rect.3).abs() < 0.5
                    })
            });
            (!whole).then(|| {
                Issue::new(
                    gate::CUT_OFF,
                    format!("{label} must be fully visible on opening"),
                )
            })
        })
        .collect()
}

fn check(context: &mut Context) -> Result<(), String> {
    let folder = context.fixture.path("docs");
    let mut app = App::start(Config::new(&folder, &folder));
    let window = MainWindow::new().map_err(|error| error.to_string())?;
    window.set_preferences_ready(true);
    midnight_ui::install_file_keys(&window);
    window.show().map_err(|error| error.to_string())?;
    let software = app
        .tool_windows()
        .last()
        .cloned()
        .ok_or("missing sign-in test window")?;
    let target = Target::Tool(software.clone());
    let sent = Rc::new(RefCell::new(Vec::new()));
    let record = sent.clone();
    window
        .global::<NetworkSignIn>()
        .on_submit(move |_, username, domain, password| {
            // Retain only whether the callback received the expected test credentials.
            record.borrow_mut().push((
                username == "uživatel",
                domain == "WORKGROUP",
                password == "test password",
                password.is_empty(),
            ));
        });
    let weak = window.as_weak();
    window.global::<NetworkSignIn>().on_dismiss(move |_| {
        if let Some(window) = weak.upgrade() {
            window.global::<NetworkSignIn>().set_token("".into());
        }
    });
    for (index, (scheme, density, font, width, height)) in [
        (0, 0, 14, 1340, 820),
        (2, 0, 14, 1340, 820),
        (0, 0, 24, 1340, 820),
        (0, 0, 32, 320, 820),
        (0, 1, 15, 720, 560),
        (0, 0, 14, 640, 320),
        (0, 0, 12, 320, 200),
    ]
    .into_iter()
    .enumerate()
    {
        let theme = window.global::<Theme>();
        theme.set_scheme(scheme);
        theme.set_density(density);
        theme.set_desktop_font_size(font);
        theme.set_touch_font_size(font);
        gate::size_tool(&software, (width as f32, height as f32), 1.0);
        let dialog = window.global::<NetworkSignIn>();
        dialog.set_device("Test NAS".into());
        dialog.set_error("".into());
        dialog.set_token(format!("case-{index}").into());
        let name = format!("sign-in-{index}");
        gate::capture(
            &mut app,
            context,
            &target,
            &name,
            &name,
            &format!("Network sign-in · {width}×{height} · font {font} · density {density}"),
        );
        gate::record(
            context,
            &format!("shots/{}/{name}.png", crate::app::context_name()),
            &name,
            fields_visible(window.window()),
        );
        input::type_text(window.window(), "uživatel");
        input::key(window.window(), Key::Return);
        input::type_text(window.window(), "test password");
        let password = inspect::find(window.window(), AccessibleRole::TextInput, "Password")
            .ok_or("missing password field")?;
        if password
            .accessible_string_property(AccessibleStringProperty::Value)
            .is_some_and(|value| !value.is_empty())
        {
            return Err("password exposed through accessibility".into());
        }
        input::key(window.window(), Key::Tab);
        input::type_text(window.window(), "WORKGROUP");
        input::key(window.window(), Key::Return);
        if sent.borrow().last() != Some(&(true, true, true, false)) {
            return Err(format!(
                "{name}: keyboard submission did not deliver the fields"
            ));
        }
        // Simulate a refused submission while keeping the same occurrence open.
        dialog.set_error("Sign-in failed. Check your credentials and try again.".into());
        gate::capture(
            &mut app,
            context,
            &target,
            &format!("{name}/error"),
            &format!("{name}-error"),
            "Network sign-in · rejected credentials",
        );
        input::key(window.window(), Key::Return);
        if !sent.borrow().last().is_some_and(|entry| entry.3) {
            return Err(format!("{name}: submitted password was retained"));
        }
        match index % 3 {
            0 => input::key(window.window(), Key::Escape),
            1 => input::click_button(window.window(), "Cancel dialog")?,
            _ => input::click_button(window.window(), "Cancel")?,
        }
        app.settle();
        if !dialog.get_token().is_empty() || window.get_embedded_modal_open() {
            return Err(format!("{name}: dismiss left the sign-in dialog open"));
        }
    }
    window.hide().map_err(|error| error.to_string())?;
    app.shutdown()?;
    gate::verdict(context, "network_sign_in")
}
