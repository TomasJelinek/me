//! A measurement, not a check (run it explicitly): the process's handles, threads and
//! GDI/USER objects before and after full comparisons with subfolders and contents of
//! the tree in `MIDNIGHT_COMPARE_LEAK_DIR` (`left` and `right`).
use super::*;
use std::{fs, path::Path, process::Command};

fn counts() -> String {
    let script = format!(
        "Add-Type -Namespace W -Name G -MemberDefinition '[DllImport(\"user32.dll\")] public static extern uint GetGuiResources(System.IntPtr p, uint f);'; \
         $p = Get-Process -Id {pid}; \
         \"handles $($p.HandleCount) threads $($p.Threads.Count) gdi $([W.G]::GetGuiResources($p.Handle, 0)) user $([W.G]::GetGuiResources($p.Handle, 1)) private MiB $([math]::Round($p.PrivateMemorySize64 / 1MB))\"",
        pid = std::process::id()
    );
    let output = Command::new("pwsh")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn displayed(root: &Path) -> Vec<Entry> {
    let mut entries: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|item| item.unwrap())
        .enumerate()
        .map(|(index, item)| {
            let metadata = item.metadata().unwrap();
            let kind = if metadata.is_dir() {
                EntryKind::Directory
            } else {
                EntryKind::File
            };
            let mut entry = Entry::new(EntryId(index as u64 + 1), item.path(), kind);
            entry.metadata.size = metadata.is_file().then_some(metadata.len());
            entry.metadata.modified = metadata.modified().ok();
            entry
        })
        .collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}

fn request(root: &Path, id: u64) -> Arc<CompareRequest> {
    let sides = [(PaneId::Left, "left"), (PaneId::Right, "right")].map(|(pane, side)| {
        let path = root.join(side);
        let entries = displayed(&path);
        CompareSide {
            tree: None,
            view: Arc::new(DirectoryIndex::from_entries(&entries)),
            source: VisibleDirectory {
                pane,
                navigation: NavigationId(1),
                path,
                entries: entries.into(),
            },
            view_revision: 0,
        }
    });
    Arc::new(CompareRequest {
        id: CompareId(id),
        sides,
        options: CompareOptions {
            by_content: true,
            recursive: true,
            ..CompareOptions::default()
        },
    })
}

#[test]
#[ignore = "measures a native tree from MIDNIGHT_COMPARE_LEAK_DIR; run explicitly"]
fn native_comparison_resource_counts() {
    let root = std::path::PathBuf::from(std::env::var_os("MIDNIGHT_COMPARE_LEAK_DIR").unwrap());
    let service = midnight_platform::LocalFileSystem::new(None);
    eprintln!("before: {}", counts());
    for run in 1..=3 {
        let cancel = Cancellation::default();
        let mut report = |_: &CompareProgress| {};
        let result = compute::compare(
            request(&root, run),
            &|| false,
            Some(compute::Deep {
                find: &service,
                transfer: Some(&service),
                cancel: &cancel,
                report: &mut report,
            }),
        )
        .unwrap();
        eprintln!(
            "run {run}: walked {} folders {} files, read {} pairs, errors {}, limited {}; {}",
            result.walked_folders,
            result.walked_files,
            result.content_files,
            result.errors,
            result.limited,
            counts()
        );
        drop(result);
        eprintln!("run {run} dropped: {}", counts());
    }
}
