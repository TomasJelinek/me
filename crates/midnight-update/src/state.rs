//! What the update check remembers between runs, in the user's private update folder:
//! when it last asked GitHub, when GitHub allows the next request, and the version the
//! user chose to skip. Losing the file only means one extra check.
use crate::install::write_json;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckState {
    /// Unix seconds of the last answered check.
    pub last_check: u64,
    /// No request before this Unix second (GitHub's rate limit or a backoff).
    pub retry_after: u64,
    /// Failed automatic checks in a row; the backoff doubles with each.
    pub failures: u32,
    /// "Skip this version": the startup check stays quiet about exactly this version.
    pub skipped: Option<String>,
}

/// Reads of a file that another save is replacing are tried this often, this far apart.
const RETRIES: u32 = 20;
const RETRY_PAUSE: std::time::Duration = std::time::Duration::from_millis(5);

#[derive(Clone, Debug)]
pub struct StateStore {
    path: PathBuf,
}

impl StateStore {
    pub fn new(folder: &Path) -> Self {
        Self {
            path: folder.join("update-state.json"),
        }
    }

    /// The saved state; the defaults when nothing was saved or the file is unreadable.
    ///
    /// On Windows a file that another save replaces at this moment can refuse to open for
    /// a moment (access denied while the replaced file is delete-pending, or a sharing
    /// violation). Read as "nothing saved", the next save would drop what was saved, such
    /// as **Skip this version**; so only a missing file means that, and another failure is
    /// read again for up to about 100 ms.
    pub fn load(&self) -> CheckState {
        for attempt in 1..=RETRIES {
            match fs::read(&self.path) {
                Ok(text) => {
                    return Some(text)
                        .filter(|text| text.len() < 64 * 1024)
                        .and_then(|text| serde_json::from_slice(&text).ok())
                        .unwrap_or_default();
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) if attempt < RETRIES => std::thread::sleep(RETRY_PAUSE),
                Err(_) => break,
            }
        }
        CheckState::default()
    }

    pub fn save(&self, state: &CheckState) {
        if let Some(folder) = self.path.parent()
            && crate::platform::create_folders(folder, crate::PRIVATE_FOLDER).is_ok()
        {
            let _ = write_json(&self.path, state);
        }
    }
}
