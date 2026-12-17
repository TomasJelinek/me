//! Installed Hot Paths preserve their captured location without creating a window.
use super::*;
use i_slint_core::window::WindowInner;
use slint::Model;
use slint::platform::{
    Platform, WindowAdapter,
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
};

struct Boundary(Rc<Cell<usize>>);
impl Platform for Boundary {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        self.0.set(self.0.get() + 1);
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

#[test]
fn a_path_tail_is_the_last_component_with_the_separator_before_it() {
    for (path, tail) in [
        ("/home/user/report", "/report"),
        ("C:\\Users\\文档", "\\文档"),
        ("/home/user/", "/user/"),
        ("/report", "/report"),
        ("sftp://host", "/host"),
        ("/", ""),
        ("C:\\", ""),
        ("report", ""),
        ("", ""),
    ] {
        assert_eq!(crate::path_tail(path), tail, "{path}");
    }
}

#[test]
fn installed_hot_paths_keep_opening_location_and_ignore_retired_callbacks() {
    std::thread::spawn(|| {
        let adapters = Rc::new(Cell::new(0));
        slint::platform::set_platform(Box::new(Boundary(adapters.clone()))).unwrap();
        let main = MainWindow::new().unwrap();
        main.show().unwrap();
        let root = std::env::temp_dir().join("embedded-hotpaths-lifetime");
        let state = Rc::new(RefCell::new(Presenter::new(
            root.join("first"),
            root.join("second"),
        )));
        let mut preferences = midnight_core::UserPreferences::default();
        preferences.tabs[0].paths = vec![root.join("first")];
        preferences.tabs[1].paths = vec![root.join("second")];
        state
            .borrow_mut()
            .apply(midnight_core::Event::PreferencesLoaded(Ok(Box::new(
                midnight_core::AcceptedPreferences {
                    preferences,
                    comparators: midnight_core::FileComparatorSnapshot::default(),
                },
            ))));
        install(&main, state.clone(), Rc::new(|_| true));
        crate::refresh(&main, &state.borrow());
        main.invoke_open_hot_paths_window(0);
        let presentation = main.global::<HotPathsPresentation>();
        let old = presentation.get_token();
        assert!(!old.is_empty());
        let separator = std::path::MAIN_SEPARATOR;
        assert_eq!(presentation.get_path_tail(), format!("{separator}first"));
        slint::platform::update_timers_and_animations();
        assert_eq!(
            WindowInner::from_pub(main.window()).active_popups().len(),
            1
        );
        assert_eq!(adapters.get(), 1);
        main.invoke_open_hot_paths_window(1);
        assert_eq!(presentation.get_token(), old, "reopening cannot recapture");
        presentation.invoke_add_bookmark(old.clone());
        assert_eq!(state.borrow().bookmarks()[0].path, root.join("first"));
        presentation.invoke_dismiss(old.clone());
        main.invoke_open_hot_paths_window(1);
        let current = presentation.get_token();
        assert_ne!(old, current);
        presentation.invoke_add_bookmark(current.clone());
        let saved = || {
            state
                .borrow()
                .bookmarks()
                .iter()
                .map(|bookmark| bookmark.path.clone())
                .collect::<Vec<_>>()
        };
        let order = vec![root.join("first"), root.join("second")];
        assert_eq!(saved(), order);
        // The retired occurrence edits nothing: two paths, so a move would show.
        presentation.invoke_add_bookmark(old.clone());
        presentation.invoke_remove_bookmark(old.clone(), "1".into());
        assert_eq!(
            presentation.invoke_move_bookmark(old.clone(), "1".into(), true),
            -1
        );
        assert_eq!(
            presentation.invoke_move_bookmark_to(old.clone(), "2".into(), 0),
            -1
        );
        presentation.invoke_dismiss(old);
        assert_eq!(saved(), order);
        assert_eq!(presentation.get_token(), current);
        // The current one moves: the path's new row, or -1 where it stays.
        assert_eq!(
            presentation.invoke_move_bookmark(current.clone(), "1".into(), false),
            -1,
            "the first path stays first"
        );
        assert_eq!(
            presentation.invoke_move_bookmark(current.clone(), "1".into(), true),
            1
        );
        assert_eq!(saved(), [root.join("second"), root.join("first")]);
        assert_eq!(
            presentation.invoke_move_bookmark_to(current.clone(), "1".into(), 0),
            0
        );
        assert_eq!(saved(), order);
        presentation.invoke_dismiss(current.clone());
        assert_eq!(
            state.borrow().bookmarks().len(),
            2,
            "Close keeps saved changes"
        );
        // Each row keeps its last folder in view when its label is shortened.
        let tails = main
            .get_bookmarks()
            .iter()
            .map(|row| row.path_tail.to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            tails,
            [format!("{separator}first"), format!("{separator}second")]
        );
        main.invoke_close_hot_paths_window();
        main.invoke_open_hot_paths_window(0);
        presentation.invoke_add_bookmark(current);
        assert!(presentation.get_token().is_empty());
        assert_eq!(adapters.get(), 1);
        main.hide().unwrap();
    })
    .join()
    .unwrap();
}
