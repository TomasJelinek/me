# UI presenter review — 2026-11-30

## Scope

A time-boxed (about 45 minutes) review of the presenter logic of `crates/midnight-ui`
(`src/presenter.rs` and `src/presenter/*`) for behavioral defects: stale generations,
selection after refresh, sort, filter and navigation, command availability, dialogs and
late events, keyboard paths at list edges, and obsolete code. The earlier passes of the
day covered texts, counts and large-font layout
([text review](2026-11-30-main-ui-text-review.md),
[keyboard and large fonts](2026-11-30-ui-keyboard-large-font.md)). It is a partial
review: what was read is listed below, and nothing beyond it is claimed.

## Coverage

Read fully, without a further finding: in `presenter.rs` the navigation path
(`navigate_impl`, `navigation_accepted_impl`, the listing events, `refresh_if_changed`
and the background re-read retry), `open`, `move_cursor`, `focus_display_row`, `sort`
and the `Pane` accessors; `search.rs`; `selection.rs`; `selected_navigation.rs`;
`tabs.rs` and `tabs/session.rs` (new, select, close and cycle tabs, parking, restoring a
saved session); `folder_error_notice.rs`; `history.rs` (recording, Back and Forward);
`panel_navigation.rs` (history menu tokens, tab numbers).

Read in part: `operations.rs` (`can_target_cursor`, `can_target_selection`,
`start_operation`, deferred actions), `archives.rs` (`archive_select_row`),
`tree_search.rs` (`move_tree_search_cursor`), `tree_selection.rs` (`select_tree_row`),
`mask_selection.rs` (opening and submitting the dialog), `search_commands.rs`
(`activate_focused`), `entry_sizes.rs` and `filter_tests.rs`.

Not read: the remaining presenter modules (copies, drag and drop, comparison, find and
its feed, checksums, user commands, preferences, network, tree publication and the
other tree actions).

## Findings

| Severity | Area | Finding | State |
| --- | --- | --- | --- |
| Medium | Keys in a filtered panel | While a panel with a panel filter re-read its folder (a watch hint, Ctrl+R, a finished operation) or re-sorted it, the filtered view is computed again and the panel shows no cursor row (`cursor_index` is `None`). Up, Down, Page Up, Page Down, Home and End then moved from row 0 instead: Down on the fifth file put the cursor on the second. | Fixed |
| Medium | Insert and Space in an archive | In an archive folder with a panel filter, Insert or Space while the filtered view was computed again (after a re-sort or re-list) took row 0 for the focused row: the cursor went to the first file, and Space could measure a row the panel does not show. A folder refuses the key in that state (`focus_actionable`); the archive path did not check it. | Fixed |

`move_cursor` now ignores a cursor key while the filtered view it would move in is being
computed and the cursor row is not shown, as Insert and Space already were; the archive
path refuses Insert and Space unless the focused row is shown in settled rows, as a
folder does.

## Tests

- `presenter::tests::search::cursor_keys_wait_for_a_filtered_view_that_a_re_read_recomputes`:
  Down, Up, Page Up and Page Down during the re-read of a filtered folder keep the
  cursor; after the re-read and its filter commit, Down moves on from it.
- `presenter::tests::archives::insert_and_space_wait_for_a_filtered_archive_view_that_a_re_sort_recomputes`:
  Insert and Space during a re-sort of a filtered archive folder neither move the cursor
  nor send a command.

Both failed with the fixes reverted (the cursor moved to the second and the first row)
and pass with them.

Commands (Linux x86-64): `cargo test -p midnight-ui --locked --lib` (1,781 passed,
11 ignored), `cargo test -p midnight-ui --locked --test integration` (1,281 passed,
12 ignored), `cargo fmt --all -- --check` and
`cargo clippy -p midnight-ui --all-targets --locked -- -D warnings`, all clean.

## Fixed afterwards: Brief and Thumbnails

Brief and Thumbnails views computed the destination of Up, Down, Page Up, Page Down,
Left and Right in `lib.rs` from `cursor_index().unwrap_or(0)`, so while a filtered view
was computed again they moved from row 0. They now start from
`panel_view_navigation::origin`, which gives no row while that view is being computed,
so the key waits as in Detailed view. Unit test
`panel_view_navigation::tests::keys_wait_for_a_filtered_view_that_shows_no_cursor_row`;
`midnight-ui` lib 1,782 and integration 1,281 tests pass.

## Not fixed

- The tree view's Insert and Space take row 0 when the tree's search is pending; not
  reproduced in a test in this review.
- Quick search Page Up and Page Down move 20 matches (`move_search_cursor`,
  `move_tree_search_cursor`), not the rows the panel shows; from a cursor that is not on
  a match, Page Down moves one match further than twenty.
- With a panel filter, every command that checks `search_view_waiting` (operations,
  selection, Ctrl+A) is refused during a background re-read of the folder, although
  operations are otherwise deferred until a background re-read ends.
