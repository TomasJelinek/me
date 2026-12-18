//! Selection survives focus changes in real detailed, brief and thumbnail rows.
#[path = "support/render.rs"]
mod render;
use crate::support::ui;

use i_slint_core::items::AccessibleRole;
use midnight_ui::{FileRow, Theme};
use slint::{ComponentHandle, VecModel};
use std::rc::Rc;

#[test]
fn selected_rows_keep_their_fill_when_focused_in_every_theme_and_view() {
    let mut test = ui::TestUi::new();
    let names = [
        "Ordinary.txt",
        "Caret.txt",
        "Selected.txt",
        "Selected caret.txt",
    ];
    test.window.set_left_rows(
        Rc::new(VecModel::from(
            names
                .iter()
                .enumerate()
                .map(|(state, name)| FileRow {
                    identity: state.to_string().into(),
                    name: (*name).into(),
                    selected: state >= 2,
                    cursor: state == 1 || state == 3,
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ))
        .into(),
    );
    test.window.set_left_search_query("4".into());
    for theme in midnight_core::PreferenceTheme::ALL.map(|theme| theme.index()) {
        test.window.invoke_apply_preferences(theme, 0);
        for active in [true, false] {
            test.window.set_active_pane(if active { 0 } else { 1 });
            for mode in 0..3 {
                test.window.set_left_view_mode(mode);
                test.draw();
                let fills: Vec<_> = names
                    .iter()
                    .map(|name| {
                        let row = ui::root_item(&test.window, name, AccessibleRole::ListItem);
                        let geometry = row.geometry();
                        let origin = row.map_to_native_window(geometry.origin);
                        // Sample the gutter above the selection marker. Compact Brief
                        // columns can put filename glyphs beside the right edge.
                        let p = test.pixel(origin.x + 5.0, origin.y + 3.0);
                        [p.r, p.g, p.b]
                    })
                    .collect();
                assert_eq!(
                    fills[2], fills[3],
                    "theme {theme}, active {active}, mode {mode}: focus must preserve selected fill"
                );
                assert_ne!(
                    fills[0], fills[2],
                    "selection must differ from ordinary rows"
                );
                // Selected rows keep each theme's own hue (the accepted fills that
                // themes.rs pins), which can lie close to the caret fill: the fills
                // differ, and the caret is marked by its outline, checked below.
                if !matches!(theme, 21..=22) {
                    assert_ne!(
                        fills[1], fills[2],
                        "theme {theme}, active {active}, mode {mode}: selected and caret fills differ"
                    );
                }
                let theme_colors = test.window.global::<Theme>();
                let selected = ui::root_item(&test.window, names[2], AccessibleRole::ListItem);
                let selected_at = selected.map_to_native_window(selected.geometry().origin);
                let square = test.pixel(
                    selected_at.x + 5.0,
                    selected_at.y + selected.geometry().height() / 2.0,
                );
                let gap = test.pixel(selected_at.x + 5.0, selected_at.y + 3.0);
                let selected_color = theme_colors.get_selected_edge();
                let fill = theme_colors.get_selected_background();
                assert_eq!(
                    [square.r, square.g, square.b],
                    [
                        selected_color.red(),
                        selected_color.green(),
                        selected_color.blue()
                    ],
                    "selected rows need a solid square marker in every view"
                );
                assert_eq!(
                    [gap.r, gap.g, gap.b],
                    [fill.red(), fill.green(), fill.blue()],
                    "selection marker must have a gap above it, unlike the caret stroke"
                );
                if active {
                    let caret = ui::root_item(&test.window, names[1], AccessibleRole::ListItem);
                    let caret_at = caret.map_to_native_window(caret.geometry().origin);
                    let stroke = test.pixel(caret_at.x + 1.0, caret_at.y + 3.0);
                    let caret_color = theme_colors.get_cursor_edge();
                    assert_eq!(
                        [stroke.r, stroke.g, stroke.b],
                        [caret_color.red(), caret_color.green(), caret_color.blue()],
                        "the focused row keeps its full-height stroke"
                    );
                }
                let row = ui::root_item(&test.window, names[3], AccessibleRole::ListItem);
                let geometry = row.geometry();
                let origin = row.map_to_native_window(geometry.origin);
                let edge = test.window.global::<Theme>();
                let edge = if active {
                    edge.get_cursor_edge()
                } else {
                    edge.get_selected_edge()
                };
                let bottom = test.pixel(
                    origin.x + geometry.size.width / 2.0,
                    origin.y + geometry.size.height - 0.5,
                );
                assert_eq!(
                    [bottom.r, bottom.g, bottom.b],
                    [edge.red(), edge.green(), edge.blue()],
                    "selected caret needs a visible outline in both panes"
                );
                if mode == 0 && matches!(theme, 0 | 1 | 2 | 21..=25) {
                    render::snapshot(&test, &format!("selection-theme-{theme}-active-{active}"));
                }
            }
        }
    }
    test.window.hide().unwrap();
}
