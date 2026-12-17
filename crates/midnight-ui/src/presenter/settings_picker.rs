//! One pending native picker, bound to the original field and draft revision.
use super::*;

/// Options topic identities of the picker pages (`OptionsTopics` in
/// ui/options-navigation.slint); `settings_picker_tests` guards them.
pub(crate) const OPTIONS_TOPIC_EDITORS: i32 = 4;
pub(crate) const OPTIONS_TOPIC_CUSTOM_COMMANDS: i32 = 9;
pub(crate) const OPTIONS_TOPIC_COMPARATORS: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Editor,
    EditorWorkingDirectory,
    ComparatorProgram,
    ComparatorWorkingDirectory,
    CommandProgram,
    WorkingDirectory,
    CommandIcon,
    CommandIconResource,
    /// Options footer choosers; they belong to the Options session, not a page.
    SettingsExport,
    SettingsImport,
}
impl Target {
    fn comparator(self) -> bool {
        matches!(
            self,
            Self::ComparatorProgram | Self::ComparatorWorkingDirectory
        )
    }
    fn settings_file(self) -> bool {
        matches!(self, Self::SettingsExport | Self::SettingsImport)
    }
}
struct Pending {
    id: DesktopRequestId,
    target: Target,
    revision: u64,
    token: String,
    configuration: std::sync::Weak<Vec<UserCommand>>,
    comparator_context: Option<(u64, u64, super::comparator_draft::RowId)>,
    cancelled: bool,
}
#[derive(Default)]
pub(crate) struct State {
    pending: Option<Pending>,
}
impl State {
    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    /// The open picker was invalidated and its cancellation is not yet delivered.
    pub(crate) fn cancellation_pending(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.cancelled)
    }
    pub(crate) fn invalidate(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.cancelled = true;
        }
    }
}

#[cfg(test)]
#[path = "settings_picker_tests.rs"]
mod tests;

/// Preserve a picked path's native spelling while the displayed field still matches.
fn field_path(text: &str, native: Option<&Path>) -> Option<PathBuf> {
    let path = native
        .filter(|path| path.to_string_lossy() == text)
        .unwrap_or_else(|| Path::new(text));
    path.is_absolute().then(|| path.to_owned())
}

impl Presenter {
    pub(crate) fn request_settings_picker(
        &mut self,
        target: Target,
        owner: PathPickerOwner,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.settings_picker.busy() || !self.preferences.loaded || self.operations.closing {
            return;
        }
        let comparator_context = if target.comparator() {
            let Some(context) = self.comparator_picker_context() else {
                return;
            };
            Some(context)
        } else {
            None
        };
        let (kind, title, initial, revision, token) = match target {
            Target::SettingsExport | Target::SettingsImport => {
                let export = target == Target::SettingsExport;
                (
                    if export {
                        PathPickerKind::SettingsSave
                    } else {
                        PathPickerKind::SettingsOpen
                    },
                    if export {
                        "Export configuration"
                    } else {
                        "Import configuration"
                    },
                    self.preferences.settings_file.directory(),
                    self.preferences.settings_file.session(),
                    String::new(),
                )
            }
            Target::ComparatorProgram | Target::ComparatorWorkingDirectory => {
                let Some(rule) = self
                    .comparators
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.selected_rule())
                else {
                    return;
                };
                let directory = target == Target::ComparatorWorkingDirectory;
                let external = &rule.external;
                let initial = if directory {
                    field_path(
                        &external.working_directory,
                        external.native_working_directory.as_deref(),
                    )
                } else {
                    field_path(&external.executable, external.native_executable.as_deref())
                };
                (
                    if directory {
                        PathPickerKind::Directory
                    } else {
                        PathPickerKind::Program
                    },
                    if directory {
                        "Choose comparator working folder"
                    } else {
                        "Choose comparator program"
                    },
                    initial,
                    self.comparators.edit_revision,
                    String::new(),
                )
            }
            Target::Editor | Target::EditorWorkingDirectory => {
                let draft = self.editor_draft();
                let form = draft.selected_form();
                if target == Target::EditorWorkingDirectory && draft.selected.is_none() {
                    return;
                }
                let initial = if target == Target::EditorWorkingDirectory {
                    field_path(
                        &form.working_directory,
                        form.native_working_directory.as_deref(),
                    )
                } else {
                    field_path(&form.executable, form.native.as_deref())
                };
                self.editor.draft = Some(draft);
                (
                    if target == Target::Editor {
                        PathPickerKind::Program
                    } else {
                        PathPickerKind::Directory
                    },
                    if target == Target::Editor {
                        "Choose editor"
                    } else {
                        "Choose editor working folder"
                    },
                    initial,
                    self.editor.revision,
                    String::new(),
                )
            }
            target => {
                let Some(draft) = self.user_command_settings_form() else {
                    return;
                };
                if !self.user_command_settings_current() {
                    return;
                }
                let original = self
                    .preferences
                    .values
                    .user_commands
                    .iter()
                    .find(|command| command.id.as_str() == draft.id);
                let (kind, title, initial) = match target {
                    Target::CommandProgram => {
                        let path = self
                            .user_command_settings
                            .picked_executable
                            .as_deref()
                            .or_else(|| {
                                original.and_then(|command| match &command.invocation {
                                    UserCommandInvocation::Program { executable, .. } => {
                                        Some(executable.as_path())
                                    }
                                    _ => None,
                                })
                            });
                        (
                            PathPickerKind::Program,
                            "Choose command",
                            field_path(&draft.executable, path),
                        )
                    }
                    Target::CommandIcon => {
                        let path = self
                            .user_command_settings
                            .picked_icon
                            .as_deref()
                            .or_else(|| original.and_then(|c| c.icon.as_deref()));
                        (
                            PathPickerKind::CommandIconImage,
                            "Choose toolbar image",
                            field_path(&draft.icon, path),
                        )
                    }
                    Target::CommandIconResource => (
                        PathPickerKind::CommandIconResource,
                        "Choose toolbar icon",
                        None,
                    ),
                    Target::WorkingDirectory => (
                        PathPickerKind::Directory,
                        "Choose working folder",
                        UserCommandTemplate::parse(&draft.working_directory)
                            .ok()
                            .and_then(|template| {
                                let active = self.user_command_directory(self.active);
                                let other = self.user_command_directory(self.active.other());
                                let file = self
                                    .user_command_focus(self.active)
                                    .map(|entry| entry.path.as_path());
                                template
                                    .expand(|var| {
                                        var.value(active.as_deref(), other.as_deref(), file)
                                    })
                                    .ok()
                                    .map(PathBuf::from)
                            }),
                    ),
                    Target::Editor
                    | Target::EditorWorkingDirectory
                    | Target::ComparatorProgram
                    | Target::ComparatorWorkingDirectory
                    | Target::SettingsExport
                    | Target::SettingsImport => unreachable!(),
                };
                (
                    kind,
                    title,
                    initial.filter(|p| p.is_absolute()),
                    self.user_command_settings.edit_revision,
                    self.user_command_settings.token(),
                )
            }
        };
        let (initial_directory, initial_name) =
            if target.settings_file() || kind == PathPickerKind::Directory {
                (initial, None)
            } else {
                (
                    initial
                        .as_deref()
                        .map(|path| path.parent().unwrap_or(path).to_owned()),
                    initial
                        .as_deref()
                        .and_then(Path::file_name)
                        .map(ToOwned::to_owned),
                )
            };
        let id = self.desktop.request();
        if send(Command::PickPath {
            request: id,
            input: PathPickerRequest {
                kind,
                title: title.into(),
                initial_directory,
                initial_name,
                owner,
            },
        }) {
            self.settings_picker.pending = Some(Pending {
                id,
                target,
                revision,
                token,
                configuration: Arc::downgrade(&self.preferences.values.user_commands),
                comparator_context,
                cancelled: false,
            });
        } else {
            let error = "The file picker queue is busy. Try Browse again.";
            if target.settings_file() {
                self.settings_file_failed("The file picker queue is busy. Try again.".into());
            } else if target.comparator() {
                self.comparators.error = error.into();
                self.comparators.error_field = -1;
                self.comparators.revision = self.comparators.revision.saturating_add(1);
            } else if matches!(target, Target::Editor | Target::EditorWorkingDirectory) {
                self.editor.error = error.into();
            } else {
                self.user_command_settings.error = error.into();
            }
        }
    }
    pub(crate) fn settings_picker_context(&mut self, page: i32, send: &dyn Fn(Command) -> bool) {
        if let Some(pending) = &mut self.settings_picker.pending {
            if pending.target.settings_file() {
                // Any page keeps a footer chooser; closing Options cancels it.
                pending.cancelled |= page < 0;
                self.flush_settings_picker(send);
                return;
            }
            let expected = if pending.target.comparator() {
                OPTIONS_TOPIC_COMPARATORS
            } else if matches!(
                pending.target,
                Target::Editor | Target::EditorWorkingDirectory
            ) {
                OPTIONS_TOPIC_EDITORS
            } else {
                OPTIONS_TOPIC_CUSTOM_COMMANDS
            };
            if page != expected {
                pending.cancelled = true;
            }
        }
        self.flush_settings_picker(send);
    }
    pub(crate) fn flush_settings_picker(&mut self, send: &dyn Fn(Command) -> bool) {
        let Some(pending) = &mut self.settings_picker.pending else {
            return;
        };
        pending.cancelled |= self.operations.closing;
        if pending.cancelled
            && send(Command::CancelPathPicker {
                request: pending.id,
            })
        {
            self.settings_picker.pending = None;
        }
    }
    pub(crate) fn settings_path_picked(
        &mut self,
        request: DesktopRequestId,
        result: Result<Option<PathBuf>, FsError>,
    ) {
        if self
            .settings_picker
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != request)
        {
            self.retired.push(Box::new(result));
            return;
        }
        let pending = self.settings_picker.pending.take().unwrap();
        let current = !pending.cancelled
            && !self.operations.closing
            && match pending.target {
                Target::SettingsExport | Target::SettingsImport => {
                    self.preferences.options.open
                        && pending.revision == self.preferences.settings_file.session()
                }
                Target::ComparatorProgram | Target::ComparatorWorkingDirectory => {
                    pending.comparator_context.is_some()
                        && pending.comparator_context == self.comparator_picker_context()
                }
                Target::Editor | Target::EditorWorkingDirectory => {
                    pending.revision == self.editor.revision
                        && self
                            .editor
                            .draft
                            .as_ref()
                            .is_some_and(|d| d.original == self.preferences.values.editor)
                }
                _ => {
                    pending.revision == self.user_command_settings.edit_revision
                        && pending.token == self.user_command_settings.token()
                        && pending.configuration.as_ptr()
                            == Arc::as_ptr(&self.preferences.values.user_commands)
                }
            };
        if !current {
            self.retired.push(Box::new(result));
            return;
        }
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                if pending.target.settings_file() {
                    self.settings_file_failed(format!(
                        "The file chooser failed: {}",
                        error.message
                    ));
                    return;
                }
                let message = crate::error_presentation::describe(&error);
                if pending.target.comparator() {
                    self.comparators.error = message;
                    self.comparators.error_field = -1;
                    self.comparators.revision = self.comparators.revision.saturating_add(1);
                } else if matches!(
                    pending.target,
                    Target::Editor | Target::EditorWorkingDirectory
                ) {
                    self.editor.error = message;
                } else {
                    self.user_command_settings.error = message;
                }
                return;
            }
        };
        if !path.is_absolute() {
            return;
        }
        if pending.target.settings_file() {
            self.settings_file_picked(pending.target == Target::SettingsExport, path);
            return;
        }
        if pending.target.comparator() {
            self.comparator_path_picked(path, pending.target == Target::ComparatorWorkingDirectory);
            return;
        }
        if matches!(
            pending.target,
            Target::Editor | Target::EditorWorkingDirectory
        ) {
            let mut draft = self.editor_draft();
            draft.picked(path, pending.target == Target::EditorWorkingDirectory);
            self.editor.draft = Some(draft);
            self.editor.dirty = true;
            self.editor.error.clear();
            self.editor.revision = self.editor.revision.saturating_add(1);
            return;
        }
        let Some(mut draft) = self.user_command_settings_form() else {
            return;
        };
        match pending.target {
            Target::CommandProgram => {
                draft.executable = path.to_string_lossy().into_owned();
                draft.executable_edited = true;
                self.user_command_settings.picked_executable = Some(path);
            }
            Target::CommandIcon | Target::CommandIconResource => {
                draft.icon = path.to_string_lossy().into_owned();
                draft.icon_edited = true;
                self.user_command_settings.picked_icon = Some(path);
            }
            Target::WorkingDirectory => {
                let Some(text) = path.to_str() else {
                    self.user_command_settings.error = "This folder's path cannot be saved as text. Choose Active folder, or another folder.".into();
                    return;
                };
                // Dollar signs in a picked literal must not become template substitutions.
                draft.working_directory = text.replace('$', "$$");
            }
            Target::Editor
            | Target::EditorWorkingDirectory
            | Target::ComparatorProgram
            | Target::ComparatorWorkingDirectory
            | Target::SettingsExport
            | Target::SettingsImport => unreachable!(),
        }
        self.remember_user_command_form(&pending.token, draft);
        self.user_command_settings.draft_revision =
            self.user_command_settings.draft_revision.saturating_add(1);
        if let Some(form) = self.user_command_settings_form() {
            let token = self.user_command_settings.token();
            self.validate_user_command_setting(&token, &form);
        }
    }
}
