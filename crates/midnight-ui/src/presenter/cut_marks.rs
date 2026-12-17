//! Files cut to the clipboard (Ctrl+X, Cut in a menu) look cut: their icons are drawn
//! pale until a Paste moves them, the app puts something else on the clipboard, or
//! another application takes it (`Event::FileClipboardReleased`). The marks follow the
//! cut's own selection, matched by path, so they show in any panel that lists the files.
use super::*;

/// The files of one cut.
#[derive(Clone)]
pub(crate) struct Marked {
    selection: Arc<SelectionSnapshot>,
    /// The focused item, which a cut of an empty selection takes.
    fallback: Option<PathBuf>,
}

impl Marked {
    fn of(files: &SelectedFiles) -> Self {
        Self {
            selection: files.selection.clone(),
            fallback: files.fallback.clone(),
        }
    }
    fn contains(&self, path: &Path) -> bool {
        if self.selection.is_empty() {
            self.fallback.as_deref() == Some(path)
        } else {
            self.selection.contains_path(path)
        }
    }
}

/// The cut that waits for the clipboard, and the one on it.
#[derive(Default)]
pub(crate) struct CutMarks {
    pending: Option<(DesktopRequestId, Marked)>,
    shown: Option<Marked>,
}

impl Presenter {
    /// A cut of `files` was sent as `request`: its marks show once the clipboard has it.
    pub(super) fn note_cut(&mut self, request: DesktopRequestId, files: &SelectedFiles) {
        self.desktop.cut.pending = Some((request, Marked::of(files)));
    }

    /// The clipboard answered `request`: a finished cut replaces the marks shown.
    pub(super) fn cut_finished(&mut self, request: DesktopRequestId, done: bool) {
        let marks = &mut self.desktop.cut;
        if marks.pending.as_ref().is_some_and(|(id, _)| *id == request) {
            let (_, marked) = marks.pending.take().expect("checked");
            if done {
                marks.shown = Some(marked);
            }
        }
    }

    /// The cut files are no longer on the clipboard.
    pub(super) fn cut_released(&mut self) {
        self.desktop.cut.shown = None;
    }

    /// Whether `path` was cut and is still on the clipboard.
    pub(crate) fn is_cut(&self, path: &Path) -> bool {
        self.desktop
            .cut
            .shown
            .as_ref()
            .is_some_and(|marked| marked.contains(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str], selected: u64) -> SelectedFiles {
        let entries: Vec<Entry> = paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                Entry::new(
                    EntryId(index as u64 + 1),
                    PathBuf::from(path),
                    EntryKind::File,
                )
            })
            .collect();
        let view = Arc::new(DirectoryIndex::from_entries(&entries));
        SelectedFiles {
            selection: Arc::new(
                SelectionSnapshot::from_bits(view.clone(), vec![selected]).unwrap(),
            ),
            view,
            fallback: Some(PathBuf::from(paths[0])),
        }
    }

    #[test]
    fn a_finished_cut_marks_its_files_until_the_clipboard_lets_them_go() {
        let mut p = Presenter::new(PathBuf::from("left"), PathBuf::from("right"));
        let cut = files(&["/a/one", "/a/two", "/a/three"], 0b101);
        let request = DesktopRequestId(41);
        p.note_cut(request, &cut);
        assert!(
            !p.is_cut(Path::new("/a/one")),
            "not before the clipboard has it"
        );
        p.cut_finished(DesktopRequestId(40), true);
        assert!(!p.is_cut(Path::new("/a/one")), "another request's answer");
        p.cut_finished(request, true);
        assert!(p.is_cut(Path::new("/a/one")) && p.is_cut(Path::new("/a/three")));
        assert!(!p.is_cut(Path::new("/a/two")), "only the cut files");
        p.cut_released();
        assert!(!p.is_cut(Path::new("/a/one")));

        // A failed cut marks nothing; an empty selection cuts the focused item.
        p.note_cut(DesktopRequestId(42), &cut);
        p.cut_finished(DesktopRequestId(42), false);
        assert!(!p.is_cut(Path::new("/a/one")));
        let focused = files(&["/b/focused", "/b/other"], 0);
        p.note_cut(DesktopRequestId(43), &focused);
        p.cut_finished(DesktopRequestId(43), true);
        assert!(p.is_cut(Path::new("/b/focused")) && !p.is_cut(Path::new("/b/other")));
    }
}
