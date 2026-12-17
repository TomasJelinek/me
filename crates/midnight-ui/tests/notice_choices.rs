//! A notice that offers actions (an archive to close when every one that may be open is
//! open) shows each as a labelled button that Tab reaches and Enter presses; Escape and
//! Cancel choose nothing. Long archive names and all fifteen archives stay inside the
//! notice: the captions are cut short and the list scrolls.
#[path = "support/embedded_form.rs"]
mod form;
use crate::support::modeless;

use i_slint_core::{
    item_tree::{ItemRc, ParentItemTraversalMode},
    items::AccessibleRole,
    window::WindowInner,
};
use midnight_ui::NoticePresentation;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, platform::Key};
use std::{cell::RefCell, rc::Rc};

const RIGHT: &str = "Close x.7z (right panel)";
const TAB: &str = "Close sample.zip (left panel, tab 2 and a viewer)";

/// An offer with two archives to close; what it reports is recorded.
fn offer() -> (form::Host, Rc<RefCell<Vec<String>>>) {
    offer_of(vec![RIGHT.into(), TAB.into()])
}

/// An offer of `choices`; what it reports is recorded.
fn offer_of(choices: Vec<SharedString>) -> (form::Host, Rc<RefCell<Vec<String>>>) {
    let host = form::Host::new();
    let answers = Rc::new(RefCell::new(Vec::new()));
    let notice = host.main.global::<NoticePresentation>();
    let chosen = answers.clone();
    let weak = host.main.as_weak();
    notice.on_choose(move |token, index| {
        chosen.borrow_mut().push(format!("{token}:{index}"));
        if let Some(main) = weak.upgrade() {
            main.global::<NoticePresentation>().set_token("".into());
        }
    });
    let dismissed = answers.clone();
    let weak = host.main.as_weak();
    notice.on_dismiss(move |token| {
        dismissed.borrow_mut().push(format!("{token}:dismissed"));
        if let Some(main) = weak.upgrade() {
            main.global::<NoticePresentation>().set_token("".into());
        }
    });
    notice.set_title("15 archives are already open".into());
    notice.set_error(false);
    notice.set_body(
        "Midnight Explorer keeps at most 15 archives open at a time. This is a limit of the \
         application, which opens each archive in a process of its own; nothing is wrong \
         with the archives or with your computer.\n\nClose one of them to open b.7z."
            .into(),
    );
    let hints: Vec<SharedString> = choices
        .iter()
        .map(|choice| format!("/archives/{choice}").into())
        .collect();
    notice.set_choices(ModelRc::new(VecModel::from(choices)));
    notice.set_choice_hints(ModelRc::new(VecModel::from(hints)));
    notice.set_cancel(true);
    notice.set_generation(1);
    notice.set_token("offer".into());
    host.draw(1000, 700, "notice-choices");
    (host, answers)
}

/// Whether the keyboard focus is `item` or inside it.
fn focused(host: &form::Host, item: &ItemRc) -> bool {
    let inner = WindowInner::from_pub(host.main.window());
    let mut focus = inner.focus_item.borrow().upgrade();
    while let Some(current) = focus {
        if &current == item {
            return true;
        }
        focus = current.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    false
}

#[test]
fn properties_scrolls_by_a_viewport_of_whole_lines_at_the_minimum() {
    use i_slint_core::items::Flickable;

    let host = form::Host::new();
    let notice = host.main.global::<NoticePresentation>();
    let message = ["File metadata"; 12].join("\n");
    notice.set_title("Properties".into());
    notice.set_body(message.as_str().into());
    notice.set_generation(1);
    notice.set_token("properties".into());
    for (density, height) in [(0, 200), (0, 213), (1, 200), (1, 226)] {
        host.apply_preferences(2, density, "", 12, 16);
        host.layout(320, height);
        let text = host.visible_item(AccessibleRole::Text, &message);
        // A single line's preferred height rounds up to a pixel. The renderer
        // rounds the entire multiline block only once.
        let line = (text.geometry().height() / 12.0).ceil();
        let mut item = text;
        while item.downcast::<Flickable>().is_none() {
            item = item
                .parent_item(ParentItemTraversalMode::StopAtPopups)
                .expect("long properties are scrollable");
        }
        let rows = item.geometry().height() / line;
        assert!(
            (3.0..12.0).contains(&rows) && rows.fract() == 0.0,
            "{rows} visible rows"
        );
        for label in ["Copy details", "Close"] {
            form::assert_unclipped(&host.visible_item(AccessibleRole::Button, label), label);
        }
    }
}

#[test]
fn each_choice_is_a_labelled_button_and_close_cancels() {
    let (host, answers) = offer();
    for label in [RIGHT, TAB, "Cancel"] {
        let button = host.visible_item(AccessibleRole::Button, label);
        form::assert_unclipped(&button, label);
    }
    assert!(
        host.try_item(AccessibleRole::Button, "Close").is_none(),
        "the dialog's own Close button says Cancel"
    );
    host.click(TAB);
    assert_eq!(*answers.borrow(), ["offer:1"]);
    assert!(!host.is_open());
}

#[test]
fn tab_reaches_a_choice_and_enter_presses_it() {
    let (host, answers) = offer();
    let cancel = host.visible_item(AccessibleRole::Button, "Cancel");
    assert!(focused(&host, &cancel), "the dialog opens on Cancel");
    let target = host.visible_item(AccessibleRole::Button, RIGHT);
    let mut reached = false;
    for _ in 0..12 {
        host.key(Key::Tab);
        if focused(&host, &target) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches every choice");
    assert!(
        answers.borrow().is_empty(),
        "moving the focus chooses nothing"
    );
    host.key(Key::Return);
    assert_eq!(*answers.borrow(), ["offer:0"]);
}

#[test]
fn escape_chooses_nothing() {
    let (host, answers) = offer();
    host.key(Key::Escape);
    assert_eq!(*answers.borrow(), ["offer:dismissed"]);
    assert!(!host.is_open());
}

#[test]
fn cancel_chooses_nothing() {
    let (host, answers) = offer();
    host.click("Cancel");
    assert_eq!(*answers.borrow(), ["offer:dismissed"]);
    assert!(!host.is_open());
}

#[test]
fn fifteen_long_choices_stay_inside_the_notice() {
    let name = "a-very-long-archive-name-".repeat(12);
    let labels: Vec<String> = (1..=15)
        .map(|number| format!("Close {number}-{name}.zip (left panel, tab {number} and a viewer)"))
        .collect();
    let (host, answers) = offer_of(labels.iter().map(|label| label.into()).collect());
    let first = host.visible_item(AccessibleRole::Button, &labels[0]);
    form::assert_unclipped(&first, "the first choice");
    let (_, body) = form::body(&first);
    for label in &labels {
        let button = host.item(AccessibleRole::Button, label);
        assert!(
            button.geometry().width() <= body.width + 0.5,
            "{label} is wider than the notice: {:?} > {body:?}",
            button.geometry()
        );
    }
    for label in ["Cancel", "Copy details"] {
        form::assert_unclipped(&host.visible_item(AccessibleRole::Button, label), label);
    }
    let last = host.item(AccessibleRole::Button, &labels[14]);
    let (origin, size) = form::body(&first);
    let at = last.map_to_native_window(last.geometry().origin);
    assert!(
        at.y + last.geometry().height() > origin.y + size.height,
        "fifteen choices do not fit a notice of 700 pixels: the list scrolls"
    );
    // A window with room shows the whole list: the notice grows past its usual height.
    host.draw(1000, 1200, "notice-choices-tall");
    for label in [&labels[0], &labels[14]] {
        form::assert_unclipped(&host.visible_item(AccessibleRole::Button, label), label);
    }
    host.click(&labels[0]);
    assert_eq!(*answers.borrow(), ["offer:0"]);
}
