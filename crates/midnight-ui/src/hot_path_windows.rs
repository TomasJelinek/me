//! Embedded Hot Paths manager; Add retains the location captured at first opening.
use crate::{
    HotPathsPresentation, MainWindow, Presenter,
    dialog_focus::{FocusReturn, restore_after_popup},
    presentation_eq::SamePresentation,
};
use midnight_core::{Bookmark, BookmarkId, Command, PaneId};
use slint::{ComponentHandle, Model, SharedString};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone)]
struct Record {
    token: u64,
    location: Bookmark,
    focus: FocusReturn,
}

struct Context {
    main: slint::Weak<MainWindow>,
    state: std::rc::Weak<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
    next: Cell<u64>,
    record: RefCell<Option<Record>>,
    closing: Cell<bool>,
}

pub(crate) fn install(
    main: &MainWindow,
    state: Rc<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
) {
    let context = Rc::new(Context {
        main: main.as_weak(),
        state: Rc::downgrade(&state),
        send,
        next: Cell::new(0),
        record: RefCell::default(),
        closing: Cell::new(false),
    });
    let ctx = context.clone();
    main.on_open_hot_paths_window(move |pane| {
        let (Some(main), Some(state)) = (ctx.main.upgrade(), ctx.state.upgrade()) else {
            return;
        };
        let pane = match pane {
            0 => PaneId::Left,
            1 => PaneId::Right,
            _ => return,
        };
        if ctx.closing.get() || ctx.record.borrow().is_some() {
            return;
        }
        let name = if pane == PaneId::Left {
            main.get_left_bookmark_name()
        } else {
            main.get_right_bookmark_name()
        };
        let location = state
            .borrow()
            .capture_bookmark_location(pane, name.to_string());
        let Some(location) = location else {
            state.borrow_mut().desktop.inform(
                "Hot Paths",
                "Wait for the network location to finish opening before saving it.".into(),
            );
            crate::refresh(&main, &state.borrow());
            return;
        };
        let Some(token) = ctx.next.get().checked_add(1) else {
            state
                .borrow_mut()
                .desktop
                .inform("Hot Paths", "Hot Paths identities are exhausted.".into());
            crate::refresh(&main, &state.borrow());
            return;
        };
        ctx.next.set(token);
        let presentation = main.global::<HotPathsPresentation>();
        let path = crate::shown_text(&location.display_text());
        presentation.set_path_tail(crate::path_tail(&path));
        presentation.set_path(path);
        *ctx.record.borrow_mut() = Some(Record {
            token,
            location,
            focus: FocusReturn::capture(main.window()),
        });
        update(&main);
        main.invoke_drag_invalidate_targets();
        presentation.set_token(token.to_string().into());
    });
    let ctx = context.clone();
    main.on_refresh_hot_paths_window(move || {
        if !ctx.closing.get()
            && ctx.record.borrow().is_some()
            && let Some(main) = ctx.main.upgrade()
        {
            update(&main);
        }
    });
    let ctx = context.clone();
    main.global::<HotPathsPresentation>()
        .on_add_bookmark(move |token| {
            act(&ctx, &token, |p, record, send| {
                p.add_bookmark_location(record.location.clone(), send);
            });
        });
    let ctx = context.clone();
    main.global::<HotPathsPresentation>()
        .on_remove_bookmark(move |token, identity| {
            act(&ctx, &token, |p, _, send| {
                if let Ok(id) = identity.parse::<u64>() {
                    p.remove_bookmark(BookmarkId(id), send);
                }
            });
        });
    let ctx = context.clone();
    main.global::<HotPathsPresentation>()
        .on_move_bookmark(move |token, identity, down| {
            move_and_place(&ctx, &token, &identity, |p, id, send| {
                p.move_bookmark(id, down, send);
            })
        });
    let ctx = context.clone();
    main.global::<HotPathsPresentation>()
        .on_move_bookmark_to(move |token, identity, place| {
            let Ok(place) = usize::try_from(place) else {
                return -1;
            };
            move_and_place(&ctx, &token, &identity, |p, id, send| {
                p.move_bookmark_to(id, place, send);
            })
        });
    let ctx = context.clone();
    main.global::<HotPathsPresentation>()
        .on_dismiss(move |token| {
            if current(&ctx, &token).is_some()
                && let Some(main) = ctx.main.upgrade()
            {
                retire(&ctx, &main);
            }
        });
    main.on_close_hot_paths_window(move || {
        context.closing.set(true);
        if let Some(main) = context.main.upgrade() {
            retire(&context, &main);
        }
    });
}

fn update(main: &MainWindow) {
    let presentation = main.global::<HotPathsPresentation>();
    let rows = main.get_bookmarks();
    // This system's paths come first; a row with a note is another system's. A path
    // moves only among its own kind, which Slint cannot count itself.
    let natives = rows.iter().take_while(|row| row.note.is_empty()).count();
    presentation.set_native_count(i32::try_from(natives).unwrap_or(i32::MAX));
    presentation.set_model(rows);
    // Runs on every refresh while the manager is open. An absent icon never
    // equals itself, so an unconditional set repaints the manager each time.
    let icons = main.get_action_icons();
    if !presentation.get_action_icons().same_presentation(&icons) {
        presentation.set_action_icons(icons);
    }
}

fn current(ctx: &Context, token: &str) -> Option<Record> {
    if ctx.closing.get() {
        return None;
    }
    let token = token.parse::<u64>().ok()?;
    ctx.record
        .borrow()
        .as_ref()
        .filter(|record| record.token == token)
        .cloned()
}

fn act(
    ctx: &Context,
    token: &str,
    action: impl FnOnce(&mut Presenter, &Record, &dyn Fn(Command) -> bool),
) {
    let (Some(record), Some(state), Some(main)) =
        (current(ctx, token), ctx.state.upgrade(), ctx.main.upgrade())
    else {
        return;
    };
    action(&mut state.borrow_mut(), &record, ctx.send.as_ref());
    crate::refresh(&main, &state.borrow());
}

/// Move the path `identity` and return the row that shows it in the rebuilt rows (the
/// first row should it be gone), for the manager to bring into view and give the
/// keyboard: the focused row was destroyed with the old rows. -1 when the rows were
/// left as they were (a path at either end of its list, a retired occurrence), so the
/// focused row is still there.
fn move_and_place(
    ctx: &Context,
    token: &str,
    identity: &str,
    action: impl FnOnce(&mut Presenter, BookmarkId, &dyn Fn(Command) -> bool),
) -> i32 {
    let (Some(main), Ok(id)) = (ctx.main.upgrade(), identity.parse::<u64>()) else {
        return -1;
    };
    let presentation = main.global::<HotPathsPresentation>();
    let before = presentation.get_model();
    act(ctx, token, |p, _, send| action(p, BookmarkId(id), send));
    let after = presentation.get_model();
    if after == before {
        return -1;
    }
    after
        .iter()
        .position(|row| row.identity == identity)
        .and_then(|row| i32::try_from(row).ok())
        .unwrap_or(0)
}

fn retire(ctx: &Rc<Context>, main: &MainWindow) {
    let record = ctx.record.borrow_mut().take();
    main.global::<HotPathsPresentation>()
        .set_token(SharedString::default());
    let Some(record) = record else {
        return;
    };
    let weak = Rc::downgrade(ctx);
    restore_after_popup(main, Some(record.focus), move || {
        weak.upgrade().is_some_and(|ctx| {
            !ctx.closing.get() && ctx.record.borrow().is_none() && ctx.next.get() == record.token
        })
    });
}

#[cfg(test)]
#[path = "hot_path_window_tests.rs"]
mod tests;
