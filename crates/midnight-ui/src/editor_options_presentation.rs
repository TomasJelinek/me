//! Editor form bindings. Native paths are displayed here, never opened here.
use crate::{EditorOptionsDraft, EditorOptionsView, MainWindow, Presenter};
use midnight_core::Command;
use slint::ComponentHandle;
use std::hash::{Hash, Hasher};
use std::{cell::RefCell, rc::Rc};

pub(crate) fn refresh(window: &MainWindow, p: &Presenter) {
    let view = window.global::<EditorOptionsView>();
    let mut configuration = std::collections::hash_map::DefaultHasher::new();
    p.preferences
        .values
        .editor
        .executable
        .hash(&mut configuration);
    p.preferences
        .values
        .editor
        .arguments
        .hash(&mut configuration);
    for rule in &p.preferences.values.editor.rules {
        rule.enabled.hash(&mut configuration);
        (rule.mode as u8).hash(&mut configuration);
        rule.expression.hash(&mut configuration);
        rule.case_sensitive.hash(&mut configuration);
        rule.executable.hash(&mut configuration);
        rule.arguments.hash(&mut configuration);
        rule.working_directory.hash(&mut configuration);
    }
    let revision = format!(
        "{}:{}:{}:{}",
        p.editor.revision,
        p.preferences.revision.0,
        p.editor_draft_loaded(),
        configuration.finish()
    );
    view.set_rule_limit(p.editor_rule_limit() as i32);
    view.set_dirty(p.editor.dirty);
    view.set_busy(p.settings_picker.busy());
    view.set_error(crate::shown_text(&p.editor.error));
    view.set_default_label(crate::shown_text(&p.editor.default_label));
    if view.get_revision() == revision {
        return;
    }
    let draft = p.editor_draft();
    let form = draft.selected_form();
    view.set_argument_context(
        format!("{}/{}", p.editor.argument_context, configuration.finish()).into(),
    );
    let mut arguments = std::collections::hash_map::DefaultHasher::new();
    form.arguments.hash(&mut arguments);
    view.set_argument_revision(arguments.finish().to_string().into());
    view.set_selected(draft.selected.unwrap_or(draft.rules.len()) as i32);
    view.set_rule_count(draft.rules.len() as i32);
    let mut labels = draft
        .rules
        .iter()
        .map(|rule| {
            let program = program_label(rule.use_default, &rule.executable);
            midnight_core::visible_name(&format!(
                "{}{} → {}",
                if rule.enabled { "" } else { "[Off] " },
                rule.expression,
                program
            ))
            .into_owned()
        })
        .collect::<Vec<_>>();
    labels.push(
        midnight_core::visible_name(&format!(
            "Fallback → {}",
            program_label(draft.use_default, &draft.executable)
        ))
        .into_owned(),
    );
    view.set_labels(crate::argument_rows::sync(view.get_labels(), &labels));
    view.set_draft(EditorOptionsDraft {
        executable: form.executable.into(),
        arguments: String::new().into(), // Old compatibility field is never rendered.
        use_default: form.use_default,
        enabled: form.enabled,
        mode: i32::from(form.mode == midnight_core::FilterMode::Regex),
        expression: form.expression.into(),
        case_sensitive: form.case_sensitive,
        working_directory: form.working_directory.into(),
    });
    view.set_argument_rows(crate::argument_rows::sync(
        view.get_argument_rows(),
        &form.arguments,
    ));
    view.set_revision(revision.into());
}

pub(crate) fn install(
    window: &MainWindow,
    state: Rc<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
) {
    // Every draft edit invalidates an open picker: wake its check, so the cancellation
    // reaches the queue at the cancellation cadence instead of the slow check.
    let weak = window.as_weak();
    let p = state.clone();
    let sender = send.clone();
    let refresh_draft = move || {
        if let Some(window) = weak.upgrade() {
            refresh(&window, &p.borrow());
            crate::settings_picker_presentation::wake(&window, &p, sender.clone());
        }
    };
    let view = window.global::<EditorOptionsView>();
    let p = state.clone();
    let updated = refresh_draft.clone();
    view.on_edit(move |form| {
        p.borrow_mut().edit_editor_form(form);
        updated();
    });
    let p = state.clone();
    let updated = refresh_draft.clone();
    view.on_select(move |row| {
        p.borrow_mut().select_editor_rule(row);
        updated();
    });
    let p = state.clone();
    let updated = refresh_draft.clone();
    view.on_action(move |action| {
        p.borrow_mut().editor_rule_action(action);
        updated();
    });
    let p = state.clone();
    let updated = refresh_draft.clone();
    view.on_reorder(move |from, to| {
        p.borrow_mut().reorder_editor_rule(from, to);
        updated();
    });
    let p = state.clone();
    let updated = refresh_draft.clone();
    view.on_argument(move |operation, row, value| {
        p.borrow_mut()
            .edit_editor_argument(operation, row, value.as_str());
        updated();
    });
    let p = state.clone();
    let updated = refresh_draft.clone();
    view.on_reorder_argument(move |from, to| {
        p.borrow_mut().update_editor_arguments(|arguments| {
            crate::argument_rows::reorder(arguments, from, to)
        });
        updated();
    });
    let p = state.clone();
    view.on_duplicate_argument(move |row| {
        p.borrow_mut()
            .update_editor_arguments(|arguments| crate::argument_rows::duplicate(arguments, row));
        refresh_draft();
    });
    let weak = window.as_weak();
    let p = state.clone();
    let sender = send.clone();
    window.global::<EditorOptionsView>().on_browse(move || {
        if let Some(w) = weak.upgrade() {
            let owner = crate::picker_window::owner(&w);
            p.borrow_mut().request_settings_picker(
                super::presenter::settings_picker::Target::Editor,
                owner,
                sender.as_ref(),
            );
            crate::refresh(&w, &p.borrow());
            crate::settings_picker_presentation::wake(&w, &p, sender.clone());
        }
    });
    let weak = window.as_weak();
    let p = state.clone();
    let sender = send.clone();
    window
        .global::<EditorOptionsView>()
        .on_browse_directory(move || {
            if let Some(w) = weak.upgrade() {
                let owner = crate::picker_window::owner(&w);
                p.borrow_mut().request_settings_picker(
                    super::presenter::settings_picker::Target::EditorWorkingDirectory,
                    owner,
                    sender.as_ref(),
                );
                crate::refresh(&w, &p.borrow());
                crate::settings_picker_presentation::wake(&w, &p, sender.clone());
            }
        });
    // Options OK saves the draft (`accept_options`); no separate save callback.
    let weak = window.as_weak();
    window.global::<EditorOptionsView>().on_discard(move || {
        state.borrow_mut().discard_editor_draft();
        if let Some(w) = weak.upgrade() {
            crate::refresh(&w, &state.borrow());
            crate::settings_picker_presentation::wake(&w, &state, send.clone());
        }
    });
}

fn program_label(use_default: bool, executable: &str) -> &str {
    if use_default {
        "System editor"
    } else if executable.is_empty() {
        "Custom editor (choose executable)"
    } else {
        executable
    }
}
