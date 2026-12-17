# Main UI text review — 30 November 2026

A review of the text that `midnight-ui` shows: wording, counts and the presenter state
behind them. It covers Linux only; no Windows run was made.

## Method

- **Code.** Main at `e574a05b` plus this work, debug build on Linux x86-64.
- **Contrast.** Every color the `Theme` global exports is already measured in all 48
  palettes by `tests/themes.rs`; the review found none left out, so no palette changed.
- **Accessibility.** Each Slint file that has more pointer areas than accessible roles was
  read; the areas found only follow the pointer or sit under a control that has its own
  role, so nothing changed.

## Changes

| What users saw before | Now | Test |
| --- | --- | --- |
| Make File List in a Network Neighborhood location: "Wait for the directory listing to finish.", which never comes true there (backlog FILELIST-01). | "Make File List is not available in Network Neighborhood. Open a shared folder first."; a folder still loading asks to wait for the "folder listing". | `presenter::file_list::tests::network_neighborhood_refuses_as_unavailable_and_a_loading_folder_asks_to_wait` |
| The panel status (path bar tooltip) said "1 items", with ungrouped counts. | "1 item"; item, selected and hidden counts use the number locale's grouping. | `panel_choices::the_panel_status_counts_one_item_in_the_singular` |
| The Selected folder bytes field said "in 1 of 1 folders", with ungrouped counts. | "in 1 of 1 folder"; folder and partial counts are grouped. | `presenter::panel_details::tests::folder_byte_summary_counts_one_folder_in_the_singular_and_groups_digits` |
| Job progress said "Discovering: 1 items" and "1 items completed". | "Discovering: 1 item", "1 item completed". | `job_presentation::meter::eta_tests::one_discovered_or_completed_item_is_counted_in_the_singular` |
| "Directory path" (Make File List variable), "No selected directories to measure.", "This directory cannot be stored as literal text…". | "Folder path", "No selected folders to measure.", "This folder's path cannot be saved as text. Choose Active folder, or another folder." | Wording only. |
| "Changes will be saved with OK." (Options), "Choose where the generated list will be sent when you press Create list." (Make File List). | "OK saves the changes.", "Choose where Create list sends the generated list." | Wording only. |

## Results

| Command | Result |
| --- | --- |
| `cargo test -p midnight-ui --locked --lib` | 1,779 passed, 11 ignored |
| `cargo test -p midnight-ui --locked --test integration` | 1,269 passed, 12 ignored |
| `cargo fmt --all -- --check` | Clean |
| `cargo clippy -p midnight-ui --all-targets --locked -- -D warnings` | Clean |
| `bash scripts/check-source-size.sh` | All 3,617 files within 100,000 bytes |

## Not changed

- "Compare directories" stays: it is the feature's documented name in the user guide, the
  glossary and its developer document.
- The find-help examples respond to the pointer and to assistive technology, but not to the
  keyboard.
