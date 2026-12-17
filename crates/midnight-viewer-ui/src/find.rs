//! The Find bar's searches. The backend scans the file, selects the match and reports it
//! on the status line.
use super::*;

/// A search for the bar's query with its options, forwards or `backwards`: Previous, Next,
/// Return, F3 and Shift+F3. An empty query clears the match. Whole words applies only
/// where the mode offers it; the box keeps its choice for the modes that do.
pub(super) fn search(open: &OpenWindow, backwards: bool) -> ViewerInput {
    let window = &open.window;
    ViewerInput::Search {
        query: window.get_query().to_string(),
        backwards,
        case_sensitive: window.get_case_sensitive(),
        whole_words: window.get_whole_words() && window.get_whole_words_available(),
    }
}

fn enqueue(open: &OpenWindow, backwards: bool) {
    if open.enqueue(search(open, backwards)) {
        open.text_position.borrow_mut().cancel();
    }
}

pub(super) fn bind(open: &Rc<OpenWindow>) {
    let weak = Rc::downgrade(open);
    open.window.on_find(move || {
        if let Some(open) = weak.upgrade() {
            dispatch_key(&open, "viewer.find");
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_search(move |backwards| {
        if let Some(open) = weak.upgrade() {
            enqueue(&open, backwards);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_clear_search(move || {
        if let Some(open) = weak.upgrade() {
            open.window.set_query("".into());
            enqueue(&open, false);
        }
    });
    // Aa or Whole words changed: the query is searched again with them, from the view,
    // as in the file comparison and a command's output window. An empty query has
    // nothing to search.
    let weak = Rc::downgrade(open);
    open.window.on_search_options_changed(move || {
        if let Some(open) = weak.upgrade()
            && !open.window.get_query().is_empty()
        {
            enqueue(&open, false);
        }
    });
}
