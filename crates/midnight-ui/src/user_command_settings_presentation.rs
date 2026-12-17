//! Options form/model only. Settings encoding, metadata and process work stay in services.
use crate::presenter::user_command_settings::form::Form;
use crate::{
    MainWindow, Presenter, UserCommandSettingsForm, UserCommandSettingsRow, UserCommandSettingsView,
};
use midnight_core::{Command, ShellFlavor, UserCommandInvocation, UserCommandLaunch};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub(crate) fn refresh(window: &MainWindow, p: &Presenter) {
    let view = window.global::<UserCommandSettingsView>();
    let state = &p.user_command_settings;
    view.set_busy(p.settings_picker.busy());
    view.set_error(crate::shown_text(&state.error));
    refresh_preview(&view, p, window.get_options_open());
    let commands = &p.preferences.values.user_commands;
    // Removing a retained command on General frees a slot in the open Options draft.
    let can_add = p.has_room_for_user_command();
    let revision = format!(
        "{}:{}:{}:{}:{:p}",
        state.revision,
        p.preferences.revision.0,
        p.user_command_settings_available(),
        can_add,
        Arc::as_ptr(commands)
    );
    if view.get_revision() == revision {
        return;
    }
    let form = p.user_command_settings_form();
    if let Some(form) = &form {
        let caption = crate::user_command_presentation::toolbar_caption(
            &form.name,
            Some(&form.toolbar_label),
        );
        view.set_toolbar_caption(caption.into());
        if let Ok(arguments) = serde_json::from_str::<Vec<String>>(&form.arguments) {
            view.set_argument_rows(crate::argument_rows::sync(
                view.get_argument_rows(),
                &arguments,
            ));
        }
    }
    let references = form
        .as_ref()
        .and_then(|form| form.captured_value_references().ok())
        .unwrap_or_default();
    view.set_variable_references(crate::argument_rows::sync(
        view.get_variable_references(),
        &references,
    ));
    view.set_ready(p.user_command_settings_available());
    view.set_configuration_revision(p.user_command_drag_revision().to_string().into());
    let drag_token = p.user_command_drag_token();
    view.set_drag_active(!drag_token.is_empty());
    view.set_drag_token(drag_token.into());
    view.set_has_draft(state.selected.is_some());
    view.set_dirty(state.dirty);
    view.set_can_apply(state.can_apply && p.user_command_settings_current());
    view.set_can_preview(state.can_preview && p.user_command_settings_current());
    view.set_token(state.token().into());
    view.set_error(crate::shown_text(&state.error));
    view.set_validation(crate::shown_text(&state.validation));
    view.set_status(crate::shown_text(&state.status));
    let position = state
        .selected
        .as_ref()
        .and_then(|id| commands.iter().position(|command| command.id == *id));
    let pending = form.as_ref().filter(|form| {
        state.new
            && position.is_none()
            && state
                .selected
                .as_ref()
                .is_some_and(|id| id.as_str() == form.id)
    });
    let selected = position.or_else(|| pending.map(|_| commands.len()));
    view.set_selected_index(selected.map_or(-1, |row| row as i32));
    view.set_can_up(position.is_some_and(|row| row > 0));
    view.set_can_down(position.is_some_and(|row| row + 1 < commands.len()));
    view.set_can_delete(position.is_some() && !state.new);
    view.set_can_add(can_add);
    view.set_can_duplicate(position.is_some() && !state.new && can_add);
    let draft_revision = state.draft_revision.to_string();
    // Ordinary validation never replaces text/cursor state in a live input.
    if view.get_draft_revision() != draft_revision {
        if let Some(form) = &form {
            view.set_draft(to_view(form.clone()));
        }
        view.set_draft_revision(draft_revision.into());
    }
    let rows_revision = format!(
        "{:p}:{}:{}:{}",
        Arc::as_ptr(commands),
        state.selected.as_ref().map_or("", |id| id.as_str()),
        state.new,
        if state.new { state.edit_revision } else { 0 }
    );
    if view.get_rows_revision() != rows_revision {
        let mut rows = commands
            .iter()
            .map(|command| {
                let kind = match &command.invocation {
                    UserCommandInvocation::Separator => "Separator".into(),
                    UserCommandInvocation::Program { executable, .. } => format!(
                        "Program · {}",
                        executable
                            .file_name()
                            .unwrap_or(executable.as_os_str())
                            .to_string_lossy()
                    ),
                    UserCommandInvocation::Terminal { shell, .. } => match shell {
                        ShellFlavor::PowerShell => "PowerShell".into(),
                        ShellFlavor::Posix => "POSIX terminal".into(),
                        ShellFlavor::Cmd => "Command Prompt".into(),
                    },
                };
                UserCommandSettingsRow {
                    id: command.id.as_str().into(),
                    name: command.name.as_str().into(),
                    summary: crate::shown_text(&if matches!(
                        command.invocation,
                        UserCommandInvocation::Separator
                    ) {
                        kind
                    } else {
                        format!(
                            "{kind} · {}",
                            if command.launch == UserCommandLaunch::Single {
                                "Single"
                            } else {
                                "Per item"
                            }
                        )
                    }),
                    separator: matches!(command.invocation, UserCommandInvocation::Separator),
                    enabled: command.enabled,
                    selected: state.selected.as_ref() == Some(&command.id),
                }
            })
            .collect::<Vec<_>>();
        if let Some(form) = pending {
            // The incomplete command exists only in this settings presentation.
            // Saving a valid draft creates its one configuration row.
            rows.push(UserCommandSettingsRow {
                id: form.id.as_str().into(),
                name: if form.name.is_empty() {
                    "New command".into()
                } else {
                    form.name.as_str().into()
                },
                summary: "Unsaved draft".into(),
                separator: form.kind == 2,
                enabled: form.enabled,
                selected: true,
            });
        }
        view.set_rows(ModelRc::new(VecModel::from(rows)));
        view.set_rows_revision(rows_revision.into());
    }
    view.set_revision(revision.into());
}

fn refresh_preview(view: &UserCommandSettingsView<'_>, p: &Presenter, visible: bool) {
    let job = visible
        .then(|| p.current_settings_command_preview())
        .flatten();
    let revision = job.map_or_else(String::new, |job| {
        format!(
            "{}:{}:{}:{}",
            job.id.0,
            job.state,
            job.preview.is_some(),
            job.error.is_some()
        )
    });
    if view.get_preview_revision() == revision {
        return;
    }
    let mut text = String::new();
    if let Some(job) = job {
        if let Some(preview) = &job.preview {
            crate::user_command_presentation::append_preview(&mut text, preview);
        } else if job.error.is_none() {
            text = format!("{}…", job.state);
        }
    }
    view.set_preview_text(crate::shown_text(text.trim_start()));
    view.set_preview_failed(job.is_some_and(|job| job.error.is_some()));
    view.set_preview_revision(revision.into());
}

pub(crate) fn install(
    window: &MainWindow,
    state: Rc<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
) {
    let weak = window.as_weak();
    let selected = state.clone();
    window
        .global::<UserCommandSettingsView>()
        .on_drag_begin(move |id| {
            let token = selected.borrow_mut().begin_user_command_drag(id.as_str());
            if let Some(window) = weak.upgrade() {
                refresh(&window, &selected.borrow());
            }
            token.into()
        });
    let weak = window.as_weak();
    let selected = state.clone();
    let sender = send.clone();
    window
        .global::<UserCommandSettingsView>()
        .on_drag_end(move |token, boundary, commit| {
            let accepted = selected.borrow_mut().finish_user_command_drag(
                token.as_str(),
                boundary,
                commit,
                sender.as_ref(),
            );
            if let Some(window) = weak.upgrade() {
                if commit {
                    crate::refresh(&window, &selected.borrow());
                } else {
                    refresh(&window, &selected.borrow());
                }
            }
            accepted
        });
    let weak = window.as_weak();
    let selected = state.clone();
    let cancellation = state.borrow().user_command_drag_cancel_handle();
    window
        .global::<UserCommandSettingsView>()
        .on_drag_cancel(move || {
            // Cancellation must also invalidate a drop during an existing Presenter
            // borrow. This small cell is shared with the controller, never its data.
            cancellation.set(0);
            let Some(window) = weak.upgrade() else {
                return;
            };
            window
                .global::<UserCommandSettingsView>()
                .set_drag_active(false);
            let cleared = if let Ok(mut p) = selected.try_borrow_mut() {
                p.cancel_user_command_drag();
                true
            } else {
                false
            };
            if cleared {
                refresh(&window, &selected.borrow());
            }
        });
    macro_rules! bind {
        ($callback:ident, $full:expr, |$p:ident, $send:ident $(, $arg:ident)*| $body:block) => {{
            let weak = window.as_weak(); let state = state.clone(); let sender = send.clone();
            window.global::<UserCommandSettingsView>().$callback(move |$($arg),*| {
                let Some(window) = weak.upgrade() else { return; };
                { let mut state = state.borrow_mut(); let $p = &mut *state; let $send = sender.as_ref(); $body }
                if $full { crate::refresh(&window, &state.borrow()); } else { refresh(&window, &state.borrow()); }
                // An edited draft invalidates an open picker; deliver its cancellation promptly.
                crate::settings_picker_presentation::wake(&window, &state, sender.clone());
            });
        }};
    }
    bind!(on_select, false, |p, _send, id| {
        p.select_user_command_setting(id.as_str());
    });
    bind!(on_new_command, false, |p, _send| {
        p.new_user_command_setting();
    });
    bind!(on_cancel, false, |p, _send| {
        p.cancel_user_command_setting();
    });
    bind!(on_draft_edited, false, |p, _send, token, form| {
        p.remember_user_command_form(token.as_str(), from_view(form));
    });
    bind!(on_validate, false, |p, _send, token, form| {
        p.validate_user_command_setting(token.as_str(), &from_view(form));
    });
    bind!(on_apply, true, |p, send, token, form| {
        p.apply_user_command_setting(token.as_str(), &from_view(form), send);
    });
    bind!(on_delete, true, |p, send, token| {
        p.delete_user_command_setting(token.as_str(), send);
    });
    bind!(on_duplicate, true, |p, send, token| {
        p.duplicate_user_command_setting(token.as_str(), send);
    });
    bind!(on_move, true, |p, send, token, step| {
        p.move_user_command_setting(token.as_str(), step, send);
    });
    let weak = window.as_weak();
    let context_state = state.clone();
    let context_send = send.clone();
    window
        .global::<UserCommandSettingsView>()
        .on_picker_context(move |page| {
            if let Ok(presenter) = context_state.try_borrow_mut() {
                apply_picker_context(&weak, &context_state, presenter, &context_send, page);
                return;
            }
            // The presenter is borrowed: apply the page in force once the borrow ended,
            // with the same publication and check as a direct change.
            let state = context_state.clone();
            let send = context_send.clone();
            let weak = weak.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                if let Some(window) = weak.upgrade() {
                    let page = if window.get_options_open() {
                        window.get_options_topic_index()
                    } else {
                        -1
                    };
                    apply_picker_context(&weak, &state, state.borrow_mut(), &send, page);
                }
            });
        });
    let weak = window.as_weak();
    let selected = state.clone();
    let sender = send.clone();
    let update_arguments = move |change: &dyn Fn(&mut Vec<String>) -> bool| {
        let Some(window) = weak.upgrade() else {
            return;
        };
        selected.borrow_mut().change_user_command_arguments(change);
        let form = selected.borrow().user_command_settings_form();
        if let Some(form) = form {
            window
                .global::<UserCommandSettingsView>()
                .set_draft(to_view(form));
        }
        refresh(&window, &selected.borrow());
        crate::settings_picker_presentation::wake(&window, &selected, sender.clone());
    };
    let view = window.global::<UserCommandSettingsView>();
    let update = update_arguments.clone();
    view.on_argument(move |operation, row, text| {
        update(&|values| crate::argument_rows::change(values, operation, row, text.as_str()));
    });
    let update = update_arguments.clone();
    view.on_reorder_argument(move |from, to| {
        update(&|values| crate::argument_rows::reorder(values, from, to));
    });
    view.on_duplicate_argument(move |row| {
        update_arguments(&|values| crate::argument_rows::duplicate(values, row));
    });
    let weak = window.as_weak();
    let selected = state.clone();
    let sender = send.clone();
    window
        .global::<UserCommandSettingsView>()
        .on_browse(move |field| {
            use crate::presenter::settings_picker::Target;
            let Some(window) = weak.upgrade() else {
                return;
            };
            let target = match field {
                0 => Target::CommandProgram,
                1 => Target::WorkingDirectory,
                2 => Target::CommandIcon,
                3 => Target::CommandIconResource,
                _ => return,
            };
            let owner = crate::picker_window::owner(&window);
            selected
                .borrow_mut()
                .request_settings_picker(target, owner, sender.as_ref());
            crate::refresh(&window, &selected.borrow());
            crate::settings_picker_presentation::wake(&window, &selected, sender.clone());
        });
    let weak = window.as_weak();
    let selected = state.clone();
    let sender = send.clone();
    window
        .global::<UserCommandSettingsView>()
        .on_insert_variable(move |token, form, field, variable| {
            let Some(window) = weak.upgrade() else {
                return false;
            };
            let mut form = from_view(form);
            let accepted = selected.borrow_mut().insert_user_command_setting_variable(
                token.as_str(),
                &mut form,
                field,
                variable,
            );
            if accepted {
                selected
                    .borrow_mut()
                    .remember_user_command_form(token.as_str(), form.clone());
                window
                    .global::<UserCommandSettingsView>()
                    .set_draft(to_view(form));
            }
            refresh(&window, &selected.borrow());
            crate::settings_picker_presentation::wake(&window, &selected, sender.clone());
            accepted
        });
    let weak = window.as_weak();
    window
        .global::<UserCommandSettingsView>()
        .on_preview(move |token, form| {
            let Some(window) = weak.upgrade() else {
                return false;
            };
            let accepted = state.borrow_mut().preview_user_command_setting(
                token.as_str(),
                &from_view(form),
                send.as_ref(),
            );
            if accepted {
                let weak = window.as_weak();
                let state = Rc::downgrade(&state);
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let (Some(window), Some(state)) = (weak.upgrade(), state.upgrade()) {
                        crate::refresh(&window, &state.borrow());
                    }
                });
            } else {
                crate::refresh(&window, &state.borrow());
            }
            accepted
        });
}

/// Applies the Options page `page` to an open settings picker through `presenter`, the
/// borrow of `state`. When the cancellation delivered here closed the picker, its idle
/// state is published now, as the other callbacks that invalidate a picker do, instead
/// of at the next slow check; one the queue refused retries at the cancellation cadence.
fn apply_picker_context(
    window: &slint::Weak<MainWindow>,
    state: &Rc<RefCell<Presenter>>,
    mut presenter: std::cell::RefMut<'_, Presenter>,
    send: &Rc<dyn Fn(Command) -> bool>,
    page: i32,
) {
    let was_busy = presenter.settings_picker.busy();
    presenter.settings_picker_context(page, send.as_ref());
    let closed = was_busy && !presenter.settings_picker.busy();
    drop(presenter);
    let Some(window) = window.upgrade() else {
        return;
    };
    if closed {
        crate::refresh(&window, &state.borrow());
    }
    crate::settings_picker_presentation::wake(&window, state, send.clone());
}

fn to_view(form: Form) -> UserCommandSettingsForm {
    UserCommandSettingsForm {
        id: form.id.into(),
        name: form.name.into(),
        enabled: form.enabled,
        toolbar_label: form.toolbar_label.into(),
        icon: form.icon.into(),
        icon_edited: form.icon_edited,
        working_directory: form.working_directory.into(),
        kind: form.kind,
        launch: form.launch,
        executable: form.executable.into(),
        executable_edited: form.executable_edited,
        arguments: form.arguments.into(),
        script: form.script.into(),
        shell: form.shell,
        active_path: form.active_path,
        other_path: form.other_path,
        file_path: form.file_path,
        file_name: form.file_name,
        file_stem: form.file_stem,
        file_extension: form.file_extension,
        output: form.output,
        close_on_success: form.close_on_success,
    }
}
fn from_view(form: UserCommandSettingsForm) -> Form {
    Form {
        id: form.id.to_string(),
        name: form.name.to_string(),
        enabled: form.enabled,
        toolbar_label: form.toolbar_label.to_string(),
        icon: form.icon.to_string(),
        icon_edited: form.icon_edited,
        working_directory: form.working_directory.to_string(),
        kind: form.kind,
        launch: form.launch,
        executable: form.executable.to_string(),
        executable_edited: form.executable_edited,
        arguments: form.arguments.to_string(),
        script: form.script.to_string(),
        shell: form.shell,
        active_path: form.active_path,
        other_path: form.other_path,
        file_path: form.file_path,
        file_name: form.file_name,
        file_stem: form.file_stem,
        file_extension: form.file_extension,
        output: form.output,
        close_on_success: form.close_on_success,
    }
}
