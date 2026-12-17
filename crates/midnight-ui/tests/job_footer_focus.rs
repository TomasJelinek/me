//! A job window's footer button that leaves the footer while it has the keyboard hands it
//! to the dismiss button: a new size can take Jobs and Copy details away, the job's state
//! Pause or Resolve. Slint 1.18.1 would keep the removed button as the window's focus and
//! deliver no key to it, Escape included, until a click.
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemRc, ParentItemTraversalMode},
    window::WindowInner,
};
use midnight_ui::{JobProgressWindow, OperationRow};
use slint::{
    ComponentHandle, SharedString,
    platform::{
        Key, Platform, PlatformError, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::{cell::Cell, rc::Rc};

struct OneWindow(Rc<MinimalSoftwareWindow>);

impl Platform for OneWindow {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

struct Fixture {
    window: JobProgressWindow,
    native: Rc<MinimalSoftwareWindow>,
    dismissed: Rc<Cell<u32>>,
}

impl Fixture {
    /// A window showing `job` at 640×400, its text `font` px.
    fn new(job: OperationRow, font: i32) -> Self {
        let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(OneWindow(native.clone()))).unwrap();
        let window = JobProgressWindow::new().unwrap();
        let dismissed = Rc::new(Cell::new(0));
        let count = dismissed.clone();
        window.on_request_dismiss(move || count.set(count.get() + 1));
        window.set_job(job);
        window.invoke_apply_preferences(0, 0, "".into(), font, font);
        window.show().unwrap();
        let fixture = Self {
            window,
            native,
            dismissed,
        };
        fixture.resize(640, 400);
        fixture
    }

    /// A new size, and the layout and deferred `changed` handlers that follow it.
    fn resize(&self, width: u32, height: u32) {
        self.native
            .set_size(slint::PhysicalSize::new(width, height));
        self.native.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(width as f32, height as f32),
        });
        self.settle();
    }

    fn settle(&self) {
        for _ in 0..3 {
            WindowInner::from_pub(self.native.window()).ensure_tree_instantiated();
            slint::platform::update_timers_and_animations();
        }
    }

    fn key(&self, key: Key) {
        let text = SharedString::from(key);
        let window = self.native.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        self.settle();
    }

    fn focus(&self) -> Option<ItemRc> {
        WindowInner::from_pub(self.native.window())
            .focus_item
            .borrow()
            .upgrade()
    }

    /// The focused control's label: the focused item's or its nearest labelled ancestor's.
    fn focused_label(&self) -> Option<String> {
        let mut item = self.focus()?;
        loop {
            if let Some(label) = item
                .accessible_string_property(AccessibleStringProperty::Label)
                .filter(|label| !label.is_empty())
            {
                return Some(label.to_string());
            }
            item = item.parent_item(ParentItemTraversalMode::StopAtPopups)?;
        }
    }

    fn tab_to(&self, label: &str) {
        let mut tabs = 0;
        while self.focused_label().as_deref() != Some(label) {
            assert!(
                tabs < 40,
                "Tab never reached {label}: {:?}",
                self.focused_label()
            );
            self.key(Key::Tab);
            tabs += 1;
        }
    }

    /// The dismiss button `label` has the keyboard, and Escape asks to dismiss the window.
    fn assert_dismiss_has_the_keyboard(&self, label: &str) {
        assert!(
            self.focus().is_some_and(|item| item.is_visible()),
            "the window kept no focus: {:?}",
            self.focused_label()
        );
        assert_eq!(self.focused_label().as_deref(), Some(label));
        let before = self.dismissed.get();
        self.key(Key::Escape);
        assert_eq!(self.dismissed.get(), before + 1, "Escape dismisses");
    }
}

/// A running Copy job's row, as the presenter fills the parts the footer reads.
fn copy_job(edit: impl FnOnce(&mut OperationRow)) -> OperationRow {
    let mut row = OperationRow {
        identity: "copy-job:1".into(),
        title: "Copy 3 items".into(),
        state: "Copying".into(),
        summary: "1 of 3 files copied".into(),
        active: true,
        cancellable: true,
        pausable: true,
        determinate: true,
        progress: 0.4,
        ..Default::default()
    };
    edit(&mut row);
    row
}

/// The same job once it has ended.
fn ended(row: &mut OperationRow) {
    row.active = false;
    row.pausable = false;
    row.cancellable = false;
    row.state = "Completed".into();
}

#[test]
fn narrowing_away_the_focused_jobs_button_gives_the_keyboard_to_dismiss() {
    // With 15 px text, Jobs leaves a running job's footer at the minimum width (320 px),
    // beside Pause and Cancel operation.
    let f = Fixture::new(copy_job(|_| {}), 15);
    f.tab_to("Jobs");
    f.resize(320, 400);
    f.assert_dismiss_has_the_keyboard("Cancel operation");
}

#[test]
fn narrowing_away_an_ended_jobs_focused_jobs_button_gives_the_keyboard_to_dismiss() {
    // With 18 px text, Jobs leaves an ended job's footer at 320 px; Copy details stays.
    let f = Fixture::new(copy_job(ended), 18);
    f.tab_to("Jobs");
    f.resize(320, 400);
    f.assert_dismiss_has_the_keyboard("Close");
}

#[test]
fn a_job_that_ends_under_the_focused_pause_gives_the_keyboard_to_dismiss() {
    let f = Fixture::new(copy_job(|_| {}), 12);
    f.tab_to("Pause");
    f.window.set_job(copy_job(ended));
    f.settle();
    f.assert_dismiss_has_the_keyboard("Close");
}

#[test]
fn a_focused_button_that_stays_keeps_the_keyboard() {
    let f = Fixture::new(copy_job(|_| {}), 15);
    f.tab_to("Pause");
    f.resize(320, 360);
    assert_eq!(f.focused_label().as_deref(), Some("Pause"));
}
