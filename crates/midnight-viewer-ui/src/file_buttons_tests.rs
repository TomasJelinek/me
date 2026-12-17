//! The footer's previous and next file buttons (`file_buttons.rs`) do what Backspace and
//! Space do, only while the worker's order holds another file.
use super::*;
use crate::image_presentation_tests::{self, present as present_outputs};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

fn viewing(open: &OpenWindow, service: &Service, path: &str, others: bool) {
    present_outputs(
        open,
        service,
        &|_| {},
        vec![ViewerOutput::Viewing {
            path: path.into(),
            others,
        }],
    );
}

/// The window's inputs to the worker, from now on; every one is taken.
fn capture(open: &OpenWindow) -> Rc<RefCell<Vec<ViewerInput>>> {
    open.timer.stop();
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let sent = inputs.clone();
    *open.input.borrow_mut() = Rc::new(move |input| {
        sent.borrow_mut().push(input);
        true
    });
    inputs
}

fn file_steps(inputs: &RefCell<Vec<ViewerInput>>) -> Vec<&'static str> {
    inputs
        .borrow()
        .iter()
        .filter_map(|input| match input {
            ViewerInput::NextFile => Some("next"),
            ViewerInput::PreviousFile => Some("previous"),
            _ => None,
        })
        .collect()
}

#[test]
fn the_buttons_open_the_next_and_previous_file_only_while_the_order_holds_another() {
    let (_runtime, _manager, open, service) = image_presentation_tests::open();
    let inputs = capture(&open);
    assert!(!open.window.get_other_files(), "nothing is shown yet");
    open.window.invoke_open_other_file(false);
    assert!(file_steps(&inputs).is_empty());

    viewing(&open, &service, "a.jpg", true);
    assert!(open.window.get_other_files());
    open.window.invoke_open_other_file(false);
    open.window.invoke_open_other_file(true);
    assert_eq!(file_steps(&inputs), ["next", "previous"]);

    // A followed link's target alone in its order, or a lone file: both disabled.
    viewing(&open, &service, "linked.md", false);
    assert!(!open.window.get_other_files());
    assert!(!press(&open, false));
    assert!(!press(&open, true));
    assert_eq!(file_steps(&inputs).len(), 2);
    close(&open);
}

/// Without a panel or Find window behind the viewer (a generated list, a clipboard image),
/// the tips leave out Ctrl+Space and Ctrl+Backspace; with one they name them.
#[test]
fn the_tips_name_the_selected_file_keys_only_with_a_source() {
    let (_runtime, _manager, open, _service) = image_presentation_tests::open();
    assert!(!open.window.get_selected_keys());
    let source = SourceMark {
        label: "left panel".into(),
        mark: Rc::new(|_: &std::path::Path, _| Some(false)),
        selected: Rc::new(|| Some(Arc::new(HashSet::<PathBuf>::new()))),
    };
    install(&open, Some(source));
    assert!(open.window.get_selected_keys());
    install(&open, None);
    assert!(!open.window.get_selected_keys());
    close(&open);
}
