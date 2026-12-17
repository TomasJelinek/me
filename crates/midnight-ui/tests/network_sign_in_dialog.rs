#[path = "support/embedded_form.rs"]
mod form;
use crate::support::{modeless, ui};
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::ParentItemTraversalMode,
    items::{AccessibleRole, Clip, Flickable},
};
use midnight_ui::{NetworkSignIn, Theme};
use slint::{ComponentHandle, SharedString, platform::Key};
use std::{cell::RefCell, rc::Rc};

#[test]
fn network_sign_in_shows_every_field_without_scrolling_on_open() {
    let mut ui = ui::TestUi::new();
    for (density, font, width, height) in [
        (0, 14, 1340, 820),
        (0, 24, 1340, 820),
        (0, 32, 320, 820),
        (1, 15, 720, 560),
        (0, 14, 640, 320),
        (0, 12, 320, 200),
    ] {
        let theme = ui.window.global::<Theme>();
        theme.set_density(density);
        theme.set_desktop_font_size(font);
        theme.set_touch_font_size(font);
        ui.set_size(width, height);
        let dialog = ui.window.global::<NetworkSignIn>();
        dialog.set_device("Test NAS".into());
        dialog.set_token(format!("{density}:{font}:{height}").into());
        ui.layout();
        for label in ["Username", "Password", "Domain (optional)"] {
            let item = ui::popup_item(&ui.window, label, AccessibleRole::TextInput);
            let rect = item.geometry();
            let bounds = i_slint_core::lengths::LogicalRect::new(
                item.map_to_native_window(rect.origin),
                rect.size,
            );
            let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
            while let Some(node) = parent {
                if node.downcast::<Flickable>().is_some()
                    || node
                        .downcast::<Clip>()
                        .is_some_and(|clip| clip.as_pin_ref().clip())
                {
                    let clip = i_slint_core::lengths::LogicalRect::new(
                        node.map_to_native_window(node.geometry().origin),
                        node.geometry().size,
                    );
                    assert!(
                        clip.inflate(0.5, 0.5).contains_rect(&bounds),
                        "{label} is clipped at {width}x{height}, density {density}, font {font}: {bounds:?} outside {clip:?}"
                    );
                }
                parent = node.parent_item(ParentItemTraversalMode::StopAtPopups);
            }
        }
        ui.window.global::<NetworkSignIn>().set_token("".into());
        ui.layout();
    }
}

/// A narrow window with large text stacks Sign in above Cancel. The two buttons are
/// nearly one width, so they take one: their left edges line up as their right edges do.
/// Where the buttons fit side by side they share one row. Where the footer stacks
/// depends on the platform's font (Segoe UI is narrower than DejaVu Sans), so the window
/// narrows until it does.
#[test]
fn stacked_sign_in_and_cancel_share_both_edges() {
    let mut ui = ui::TestUi::new();
    let theme = ui.window.global::<Theme>();
    theme.set_density(0);
    theme.set_desktop_font_size(32);
    theme.set_touch_font_size(32);
    let dialog = ui.window.global::<NetworkSignIn>();
    dialog.set_device("Test NAS".into());
    dialog.set_token("0:32:820".into());
    let edges = |ui: &ui::TestUi, label: &str| {
        let item = ui::popup_item(&ui.window, label, AccessibleRole::Button);
        let rect = item.geometry();
        let origin = item.map_to_native_window(rect.origin);
        (
            origin.x,
            origin.x + rect.width(),
            origin.y,
            origin.y + rect.height(),
        )
    };
    let mut stacked = None;
    for width in (200..=320).rev().step_by(20) {
        ui.set_size(width, 820);
        ui.layout();
        let (sign_in, cancel) = (edges(&ui, "Sign in"), edges(&ui, "Cancel"));
        if cancel.2 >= sign_in.3 {
            stacked = Some((width, sign_in, cancel));
            break;
        }
        assert!(
            (sign_in.2 - cancel.2).abs() < 0.5
                && (sign_in.3 - cancel.3).abs() < 0.5
                && cancel.0 >= sign_in.1,
            "at {width} px Sign in and Cancel neither stack nor share a row: \
             {sign_in:?} {cancel:?}"
        );
    }
    let (width, sign_in, cancel) =
        stacked.expect("Sign in and Cancel never stack, even 200 px wide");
    assert!(
        (sign_in.0 - cancel.0).abs() < 0.5 && (sign_in.1 - cancel.1).abs() < 0.5,
        "stacked buttons at {width} px miss each other's edges: Sign in {sign_in:?}, \
         Cancel {cancel:?}"
    );
}

#[test]
fn network_fields_keep_the_header_and_follow_focus_through_resize() {
    let mut ui = ui::TestUi::new();
    let theme = ui.window.global::<Theme>();
    theme.set_desktop_font_size(14);
    let dialog = ui.window.global::<NetworkSignIn>();
    dialog.set_device("Test NAS".into());
    dialog.set_token("9".into());
    ui.layout();
    let username = ui::popup_item(&ui.window, "Username", AccessibleRole::TextInput);
    let close = ui::popup_item(&ui.window, "Cancel dialog", AccessibleRole::Button);
    let regular = close.geometry().height();
    let height = form::body(&username).1.height.ceil() as usize;
    // The frame takes a little space off each side.
    ui.set_size(390, height);
    ui.layout();
    assert_eq!(close.geometry().height(), regular);
    let (origin, size) = form::body(&username);
    let rect = username.geometry();
    let left = username.map_to_native_window(rect.origin).x - origin.x;
    assert!((size.width - rect.width() - 2.0 * left).abs() <= 1.0);

    ui.window.invoke_apply_fonts("".into(), 32, 32);
    ui.window.invoke_apply_preferences(0, 1);
    ui.set_size(320, 200);
    ui.layout();
    form::assert_unclipped(&username, "Username");
    for (key, label) in [
        (Key::Return, "Password"),
        (Key::Tab, "Domain (optional)"),
        (Key::Backtab, "Password"),
        (Key::Backtab, "Username"),
    ] {
        ui::key(&ui.window, key);
        ui.layout();
        let item = ui::popup_item(&ui.window, label, AccessibleRole::TextInput);
        form::assert_unclipped(&item, label);
    }
}

#[test]
fn network_credentials_are_masked_and_cleared_after_submission() {
    // Compact, the fields are named by placeholders.
    sign_in_and_cancel(320, 200);
}

#[test]
fn labelled_network_fields_keep_their_tab_order() {
    // Larger, labels above the fields name them.
    sign_in_and_cancel(640, 480);
}

fn sign_in_and_cancel(width: usize, height: usize) {
    let mut ui = ui::TestUi::new();
    ui.set_size(width, height);
    let dialog = ui.window.global::<NetworkSignIn>();
    let sent = Rc::new(RefCell::new(Vec::new()));
    let record = sent.clone();
    dialog.on_submit(move |token, username, domain, password| {
        record
            .borrow_mut()
            .push((token, username, domain, password));
    });
    let canceled = Rc::new(RefCell::new(None));
    let record = canceled.clone();
    dialog.on_dismiss(move |token| {
        record.replace(Some(token));
    });
    dialog.set_device("Test NAS".into());
    dialog.set_token("0:9".into());
    ui.layout();
    assert!(ui.window.get_embedded_modal_open());

    let type_text = |text: &str| {
        for ch in text.chars() {
            ui::key(&ui.window, SharedString::from(ch.to_string()));
        }
    };
    type_text("uživatel");
    ui::key(&ui.window, Key::Return);
    type_text("test password");
    let password = ui::popup_item(&ui.window, "Password", AccessibleRole::TextInput);
    assert!(
        password
            .accessible_string_property(AccessibleStringProperty::Value)
            .is_none_or(|value| value.is_empty()),
        "accessibility must not reveal the password"
    );
    ui::chord(&ui.window, &[Key::Control], "a");
    ui::chord(&ui.window, &[Key::Control], "x");
    ui::key(&ui.window, Key::Tab);
    type_text("WORKGROUP");
    ui::key(&ui.window, Key::Return);
    {
        let sent = sent.borrow();
        let (token, username, domain, password) = &sent[0];
        assert_eq!(token.as_str(), "0:9");
        assert_eq!(username.as_str(), "uživatel");
        assert_eq!(domain.as_str(), "WORKGROUP");
        assert_eq!(password.as_str(), "test password");
    }

    // On rejection both the focused password and the start of the error
    // must be in view, even when the fields and message cannot all fit.
    ui.window
        .global::<NetworkSignIn>()
        .set_error("Sign-in failed. Check your credentials and try again.".into());
    ui.layout();
    form::assert_unclipped(&password, "Password");
    let error = ui::popup_item(&ui.window, "Error", AccessibleRole::Text);
    form::assert_unclipped(&error, "Error");

    // The presenter may keep the popup open if the queue is full.
    ui::key(&ui.window, Key::Return);
    assert!(sent.borrow()[1].3.is_empty());
    ui::click_popup(&ui.window, "Cancel", AccessibleRole::Button);
    assert_eq!(canceled.borrow().as_deref(), Some("0:9"));
}
