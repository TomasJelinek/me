//! Installed native decision host, with real versioned copy commands and no filesystem work.
#[allow(dead_code)]
#[path = "job_windows.rs"]
mod ui;

use crate::support::{clipboard_copy, owned_commands};
use i_slint_core::items::AccessibleRole;
use midnight_core::*;
use midnight_ui::{BeginOwned, Presenter, refresh};
use slint::{
    Model,
    platform::{Key, PointerEventButton, WindowAdapter, WindowEvent},
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub struct Harness {
    pub ui: ui::TestUi,
    pub commands: Rc<RefCell<Vec<Command>>>,
    pub(super) state: Rc<RefCell<Presenter>>,
    begin: BeginOwned,
}
impl Harness {
    pub fn new() -> Self {
        let ui = ui::TestUi::new();
        let path = std::env::temp_dir().join("native conflict fixture 文档");
        let state = Rc::new(RefCell::new(Presenter::new(
            path,
            std::env::temp_dir().join("conflict destination"),
        )));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let captured = commands.clone();
        let send: Rc<dyn Fn(Command) -> bool> = Rc::new(move |command| {
            captured.borrow_mut().push(command);
            true
        });
        let begin = owned_commands::install(&ui.window, state.clone(), send);
        Self {
            ui,
            commands,
            state,
            begin,
        }
    }
    fn apply(&self, event: Event) {
        owned_commands::run(&self.state, &self.begin, |presenter, send| {
            presenter.apply_with_sender(event, send);
        });
        self.refresh();
    }
    pub fn refresh(&self) {
        refresh(&self.ui.window, &self.state.borrow());
        self.ui.draw();
    }
    pub fn open(&mut self, version: u64, replace: bool, merge: bool) -> (OperationId, u64) {
        self.open_with_intent(version, replace, merge, TransferIntent::Copy)
    }
    pub fn open_with_intent(
        &mut self,
        version: u64,
        replace: bool,
        merge: bool,
        intent: TransferIntent,
    ) -> (OperationId, u64) {
        let source = std::env::temp_dir()
            .join("conflict source")
            .join("original.txt");
        let destination = std::env::temp_dir()
            .join("conflict destination")
            .join("original.txt");
        self.apply(clipboard_copy::read_event(
            &self.ui.window,
            &self.commands,
            source.clone(),
        ));
        let id = OperationId(
            self.ui
                .window
                .get_operations()
                .iter()
                .filter_map(|row| row.identity.strip_prefix("copy-job:")?.parse::<u64>().ok())
                .max()
                .expect("Paste must publish a copy job"),
        );
        let progress = CopyProgress::queued(id, destination.clone(), 1, intent);
        self.apply(Event::Copy(CopyEvent::Progress(Arc::new(progress))));
        let kind = if merge {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        self.apply(Event::Copy(CopyEvent::Conflict(Arc::new(CopyConflict {
            id,
            version,
            source: MutationItem {
                path: source,
                kind,
                metadata: EntryMetadata::default(),
            },
            target: MutationItem {
                path: destination.clone(),
                kind,
                metadata: EntryMetadata::default(),
            },
            destination,
            can_replace: replace,
            can_merge: merge,
        }))));
        self.ui.resize(1040, 760);
        assert_eq!(
            self.ui.window.get_copy_token(),
            format!("copy:{}:{version}", id.0)
        );
        assert_eq!(
            self.ui.visible_count(),
            self.ui
                .window
                .get_operations()
                .iter()
                .filter(|row| row.active)
                .count()
                + 1,
            "Each active operation has its own progress window, plus this decision"
        );
        assert!(!self.ui.window.get_dialog_input_blocked());
        assert!(
            !super::ui::has_popup(&self.ui.window),
            "the decision is not an owner popup"
        );
        self.ui.item("Decide later", AccessibleRole::Button);
        self.commands.borrow_mut().clear();
        (id, version)
    }
    pub fn type_name(&self, value: &str) {
        let child = self.ui.child();
        let label = if self.ui.window.get_copy_conflict_move() {
            "Move under a different name"
        } else {
            "Copy under a different name"
        };
        let item = self.ui.item(label, AccessibleRole::TextInput);
        let rect = item.geometry();
        let origin = item.map_to_native_window(rect.origin);
        let position = slint::LogicalPosition::new(
            origin.x + rect.size.width / 2.0,
            origin.y + rect.size.height / 2.0,
        );
        assert!(item.is_visible() && position.x >= 0.0 && position.y >= 0.0);
        assert!(
            position.x < child.window().size().width as f32
                && position.y < child.window().size().height as f32
        );
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::KeyPressed {
                text: Key::Control.into(),
            },
        ] {
            child.window().dispatch_event(event);
        }
        self.ui.key("a");
        child.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Control.into(),
        });
        self.ui.key(value);
    }
    pub fn decision(&self, id: OperationId, version: u64) -> CopyChoice {
        let commands = self.commands.borrow();
        let decisions: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                Command::DecideCopy(decision) => Some(decision),
                _ => None,
            })
            .collect();
        assert_eq!(decisions.len(), 1, "one exact decision must be admitted");
        assert_eq!((decisions[0].id, decisions[0].version), (id, version));
        decisions[0].choice.clone()
    }
}
