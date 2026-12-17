use crate::support::ui;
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

    // The presenter may keep the popup open if the queue is full.
    ui::key(&ui.window, Key::Return);
    assert!(sent.borrow()[1].3.is_empty());
    ui::click_popup(&ui.window, "Cancel", AccessibleRole::Button);
    assert_eq!(canceled.borrow().as_deref(), Some("0:9"));
}
