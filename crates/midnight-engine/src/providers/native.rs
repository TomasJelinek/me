//! Internal identity adapter over injected native services; no implicit read fallback.
use super::{
    FilesystemProvider, MountedFilesystem, OpenedLocation, ProviderEntry, ProviderError,
    registry::check_cancel,
};
use midnight_core::{
    Cancellation, EntryKind, FileSystem, NodeToken, ProviderId, SizeDirectoryIdentity, StorageKind,
    StoredLocation,
};
use midnight_plugin_host::{CapturedFile, ContentSource};
use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[path = "native_nodes.rs"]
mod nodes;
use nodes::NativeNodes;

#[path = "native_presence.rs"]
mod presence;

#[cfg(test)]
#[path = "native_diagnostic_tests.rs"]
mod diagnostic_tests;

#[cfg(windows)]
#[path = "native_codec/windows.rs"]
mod codec;
#[cfg(target_os = "linux")]
#[path = "native_codec/linux.rs"]
mod codec;
#[cfg(not(any(windows, target_os = "linux")))]
#[path = "native_codec/unsupported.rs"]
mod codec;

pub struct NativeProvider {
    filesystem: Arc<dyn FileSystem>,
    capture: Option<NativeCapture>,
    locale: Option<Arc<dyn midnight_core::LocaleService>>,
    audited: bool,
}

pub type NativeCapture =
    Arc<dyn Fn(&Path, &Cancellation) -> Result<CapturedFile, ProviderError> + Send + Sync>;

fn release_native_fields(
    filesystem: Arc<dyn FileSystem>,
    capture: Option<NativeCapture>,
    locale: Option<Arc<dyn midnight_core::LocaleService>>,
    audited: bool,
) -> Result<(), ProviderError> {
    use crate::copy_nested_retirement::{self as nested, Retained};
    let mut fields = Retained::new((filesystem, capture, locale));
    if !audited || fields.get().1.is_some() {
        return Err(nested::provider_error());
    }
    let (filesystem, capture, locale) = fields.take();
    let mut tail = Retained::new((capture, locale));
    if !nested::checked_step(|| drop(filesystem)) {
        return Err(nested::provider_error());
    }
    if !nested::checked_step(|| drop(tail.take())) {
        return Err(nested::provider_error());
    }
    Ok(())
}

impl NativeProvider {
    #[cfg(test)]
    pub(crate) fn for_audited_test<T>(service: Arc<T>) -> Self
    where
        T: FileSystem + midnight_core::AuditedSynchronousTransferService + 'static,
    {
        Self {
            filesystem: service,
            capture: None,
            locale: None,
            audited: true,
        }
    }

    pub(crate) fn audited(
        installed: midnight_native_filesystem_host::SharedInstalledProvider,
        locale: Option<crate::transfer_composition::QualifiedLocaleInstallation>,
    ) -> Self {
        Self {
            filesystem: installed.service(),
            capture: None,
            locale: locale.map(|installation| installation.service()),
            audited: true,
        }
    }
    pub(crate) fn filesystem(&self) -> Arc<dyn FileSystem> {
        self.filesystem.clone()
    }
    /// Admit one already completed backend listing without native enumeration or stat.
    /// The first read consumes the snapshot; later root reads use this native mount.
    pub(crate) fn capture_root(
        &self,
        path: &Path,
        entries: &[midnight_core::Entry],
        cancel: &Cancellation,
    ) -> Result<OpenedLocation, ProviderError> {
        super::root_seed::preflight(entries, cancel)?;
        native_location(path)?;
        let mut nodes = NativeNodes::default();
        let root = nodes.bind(path.to_owned(), EntryKind::Directory)?;
        let mut ids = std::collections::HashSet::new();
        let mut paths = std::collections::HashSet::new();
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries {
            check_cancel(cancel)?;
            let actual = entry.native_path().ok_or(ProviderError::InvalidResponse(
                "virtual entry in native root snapshot",
            ))?;
            if !actual.is_absolute()
                || actual.parent() != Some(path)
                || actual.as_os_str().as_encoded_bytes().contains(&0)
                || actual.file_name().is_none_or(|name| name != entry.name)
                || !ids.insert(entry.id)
                || !paths.insert(actual)
            {
                return Err(ProviderError::InvalidResponse(
                    "invalid native root snapshot",
                ));
            }
            rows.push(ProviderEntry {
                token: nodes.bind(actual.to_owned(), entry.kind)?,
                raw_name: Arc::from(codec::encode(&entry.name)?),
                display_name: entry.display_name.clone(),
                kind: entry.kind,
                metadata: entry.metadata.clone(),
            });
        }
        let opened = OpenedLocation {
            root,
            mount: Arc::new(NativeMount {
                filesystem: self.filesystem.clone(),
                capture: self.capture.clone(),
                locale: self.locale.clone(),
                audited: self.audited,
                nodes: Mutex::new(nodes),
                root: path.to_owned(),
                admission: OnceLock::new(),
            }),
        };
        super::root_seed::wrap(
            opened,
            rows,
            super::root_seed::RootReadPolicy::NativeRefresh,
            cancel,
        )
    }

    pub fn new(filesystem: Arc<dyn FileSystem>) -> Self {
        Self {
            filesystem,
            capture: None,
            locale: None,
            audited: false,
        }
    }

    /// Test seam for content capture. Production providers are browse-only:
    /// `NativeProvider::audited` installs no capture, so their content is
    /// Unsupported, never native I/O.
    #[cfg(test)]
    pub(crate) fn with_capture(mut self, capture: NativeCapture) -> Self {
        self.audited = false;
        self.capture = Some(capture);
        self
    }
    pub fn with_locale(mut self, locale: Arc<dyn midnight_core::LocaleService>) -> Self {
        self.audited = false;
        self.locale = Some(locale);
        self
    }
}

/// Encode the exact native address; do not interpret a displayed archive path here.
pub fn native_location(path: &Path) -> Result<StoredLocation, ProviderError> {
    if path.as_os_str().as_encoded_bytes().len() > nodes::MAX_PATH_STORAGE {
        return Err(ProviderError::ResourceLimited);
    }
    if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(ProviderError::InvalidResponse(
            "native location must be an absolute NUL-free path",
        ));
    }
    let bytes = codec::encode(path.as_os_str())?;
    let provider = ProviderId::new(codec::PROVIDER)
        .map_err(|error| ProviderError::Failed(error.to_string()))?;
    Ok(StoredLocation::new(
        provider,
        NonZeroU32::MIN,
        Arc::from(bytes),
    ))
}

impl FilesystemProvider for NativeProvider {
    fn release_on_worker(self: Arc<Self>) -> Result<(), ProviderError> {
        crate::copy_nested_retirement::provider_step(|| {
            let Some(owner) = Arc::into_inner(self) else {
                return Ok(());
            };
            release_native_fields(owner.filesystem, owner.capture, owner.locale, owner.audited)
        })
    }
    fn resolve(
        &self,
        location: &StoredLocation,
        cancel: &Cancellation,
    ) -> Result<OpenedLocation, ProviderError> {
        check_cancel(cancel)?;
        if location.provider().as_str() != codec::PROVIDER
            || location.codec_version() != NonZeroU32::MIN
        {
            return Err(ProviderError::Unsupported);
        }
        if location.address().len() > codec::MAX_ENCODED_ADDRESS_BYTES {
            return Err(ProviderError::ResourceLimited);
        }
        let path = codec::decode(location.address())?;
        if !path.is_absolute() {
            return Err(ProviderError::InvalidResponse("relative native address"));
        }
        let mut nodes = NativeNodes::default();
        let root = nodes.bind(path.clone(), EntryKind::Directory)?;
        Ok(OpenedLocation {
            mount: Arc::new(NativeMount {
                filesystem: self.filesystem.clone(),
                capture: self.capture.clone(),
                locale: self.locale.clone(),
                audited: self.audited,
                nodes: Mutex::new(nodes),
                root: path,
                admission: OnceLock::new(),
            }),
            root,
        })
    }
}

struct NativeMount {
    filesystem: Arc<dyn FileSystem>,
    capture: Option<NativeCapture>,
    locale: Option<Arc<dyn midnight_core::LocaleService>>,
    nodes: Mutex<NativeNodes>,
    audited: bool,
    /// The folder this mount was opened at, and its storage's share of the disk gate,
    /// classified once when first needed.
    root: PathBuf,
    admission: OnceLock<midnight_work_budget::Admission>,
}

impl MountedFilesystem for NativeMount {
    fn disk_admission(&self) -> Option<midnight_work_budget::Admission> {
        Some(*self.admission.get_or_init(|| {
            let kind = self
                .filesystem
                .storage_kind(&self.root)
                .unwrap_or(StorageKind::Unknown);
            midnight_work_budget::storage_admission(kind == StorageKind::LocalSsd)
        }))
    }
    fn release_on_worker(self: Arc<Self>) -> Result<(), ProviderError> {
        crate::copy_nested_retirement::provider_step(|| {
            let Some(owner) = Arc::into_inner(self) else {
                return Ok(());
            };
            release_native_fields(owner.filesystem, owner.capture, owner.locale, owner.audited)
        })
    }
    fn browse_directory_identity(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<Option<SizeDirectoryIdentity>, ProviderError> {
        check_cancel(cancel)?;
        let node = self
            .nodes
            .lock()
            .map_err(|_| super::registry::poisoned())?
            .get(node)?;
        if !matches!(node.kind, EntryKind::Directory | EntryKind::DirectoryLink) {
            return Err(ProviderError::Unsupported);
        }
        let identity = self
            .filesystem
            .browse_directory_identity(&node.path, cancel)
            .map_err(|error| match error.kind {
                std::io::ErrorKind::Unsupported => ProviderError::Unsupported,
                std::io::ErrorKind::Interrupted if cancel.is_cancelled() => {
                    ProviderError::Cancelled
                }
                _ => ProviderError::Failed(format!(
                    "{error}\nNative path: {:?}\nError kind: {:?}",
                    error.path, error.kind,
                )),
            })?;
        check_cancel(cancel)?;
        Ok(identity)
    }

    fn resolve_target(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<super::ProviderTarget, ProviderError> {
        check_cancel(cancel)?;
        let node = self
            .nodes
            .lock()
            .map_err(|_| super::registry::poisoned())?
            .get(node)?;
        check_cancel(cancel)?;
        Ok(super::ProviderTarget::Native(node.path.as_ref().clone()))
    }

    fn list(
        &self,
        directory: &NodeToken,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<(), ProviderError> {
        self.enumerate(directory, cancel, false, None, emit)
            .map(|_| ())
    }

    /// Regular files are skipped before stat, locale formatting, name encoding and
    /// token binding, so folder-only branches and probes do not spend the mount's
    /// node budget on them.
    fn list_folders(
        &self,
        directory: &NodeToken,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<(), ProviderError> {
        self.enumerate(directory, cancel, true, None, emit)
            .map(|_| ())
    }

    /// Every enumerated entry also joins the watch observation, a skipped file
    /// with the listing metadata a watch probe reads (one metadata read where
    /// enumeration lacks it), still without locale formatting, encoding or a token.
    /// A directory with more skipped files to read than `OBSERVED_METADATA_READS`
    /// returns its rows without an observation.
    fn list_folders_observed(
        &self,
        directory: &NodeToken,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<Option<[u8; 32]>, ProviderError> {
        let mut observed = crate::watch::signature::Signature::default();
        let complete = self.enumerate(directory, cancel, true, Some(&mut observed), emit)?;
        Ok(complete.then(|| observed.digest(false)))
    }

    fn parent(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<Option<NodeToken>, ProviderError> {
        check_cancel(cancel)?;
        let mut nodes = self.nodes.lock().map_err(|_| super::registry::poisoned())?;
        let node = nodes.get(node)?;
        node.path
            .parent()
            .map(|parent| nodes.bind(parent.to_owned(), EntryKind::Directory))
            .transpose()
    }

    fn open_content(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn ContentSource>, ProviderError> {
        check_cancel(cancel)?;
        let node = self
            .nodes
            .lock()
            .map_err(|_| super::registry::poisoned())?
            .get(node)?;
        if node.kind != EntryKind::File {
            return Err(ProviderError::Unsupported);
        }
        let capture = self.capture.as_ref().ok_or(ProviderError::Unsupported)?;
        let source = capture(&node.path, cancel)?;
        check_cancel(cancel)?;
        Ok(Arc::new(NativeContent(source)))
    }

    /// Forgets tokens the lister no longer holds, including tokens bound by failed,
    /// stopped or presence-only enumerations that were never issued.
    fn retain_nodes(
        &self,
        keep: &std::collections::HashSet<NodeToken>,
    ) -> Result<(), ProviderError> {
        self.nodes
            .lock()
            .map_err(|_| super::registry::poisoned())?
            .retain(keep);
        Ok(())
    }

    fn node_count(&self) -> Option<usize> {
        self.nodes.lock().ok().map(|nodes| nodes.len())
    }
}

/// Most metadata reads an observed folder listing makes for the files it skips. Only
/// files whose enumeration lacks the watch metadata need one, as through the Linux
/// platform filesystem; the installed native provider returns every entry's metadata
/// with its enumeration. Past this budget the listing stops observing and reads no
/// more, so one expansion costs at most this many extra reads; the branch's first
/// watch probe then requests one maintenance pass, as without an observation.
pub(super) const OBSERVED_METADATA_READS: usize = 4_096;

impl NativeMount {
    /// Returns whether every entry was enumerated (the consumer never stopped) and,
    /// when `observed` was given, joined that watch signature: past
    /// `OBSERVED_METADATA_READS` the listing continues without it.
    fn enumerate(
        &self,
        directory: &NodeToken,
        cancel: &Cancellation,
        folders_only: bool,
        mut observed: Option<&mut crate::watch::signature::Signature>,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<bool, ProviderError> {
        check_cancel(cancel)?;
        let node = self
            .nodes
            .lock()
            .map_err(|_| super::registry::poisoned())?
            .get(directory)?;
        if !matches!(node.kind, EntryKind::Directory | EntryKind::DirectoryLink) {
            return Err(ProviderError::Unsupported);
        }
        let observing = observed.is_some();
        let mut reads = 0;
        let mut failure = None;
        let mut stopped = false;
        // A denied Windows compatibility junction lists its target below its own path.
        let result = super::browse_listing::read_browse_directory(
            self.filesystem.as_ref(),
            &node.path,
            node.kind == EntryKind::DirectoryLink,
            cancel,
            &mut |mut entry| {
                if stopped {
                    return false;
                }
                let result = (|| {
                    check_cancel(cancel)?;
                    let path = entry.native_path().ok_or(ProviderError::InvalidResponse(
                        "virtual entry in native listing",
                    ))?;
                    if !path.is_absolute()
                        || path.parent() != Some(node.path.as_path())
                        || path.file_name().is_none_or(|name| name != entry.name)
                    {
                        return Err(ProviderError::InvalidResponse(
                            "native entry outside its directory",
                        ));
                    }
                    if folders_only
                        && !matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
                    {
                        if observed.is_some() && !self.filesystem.listing_metadata_complete(&entry)
                        {
                            if reads == OBSERVED_METADATA_READS {
                                observed = None;
                            } else {
                                reads += 1;
                            }
                        }
                        if let Some(observed) = observed.as_deref_mut() {
                            crate::watch::signature::listing_metadata(
                                self.filesystem.as_ref(),
                                &mut entry,
                            );
                            observed
                                .add(&entry)
                                .map_err(|()| ProviderError::ResourceLimited)?;
                        }
                        return Ok(None);
                    }
                    let path = path.to_owned();
                    if !self.filesystem.listing_metadata_complete(&entry)
                        && let Ok(metadata) = self.filesystem.entry_metadata(&path)
                    {
                        entry.metadata = metadata;
                    }
                    if let Some(observed) = observed.as_deref_mut() {
                        observed
                            .add(&entry)
                            .map_err(|()| ProviderError::ResourceLimited)?;
                    }
                    check_cancel(cancel)?;
                    crate::localize_metadata(&mut entry.metadata, self.locale.as_deref());
                    let token = self
                        .nodes
                        .lock()
                        .map_err(|_| super::registry::poisoned())?
                        .bind(path, entry.kind)?;
                    Ok(Some(ProviderEntry {
                        token,
                        raw_name: Arc::from(codec::encode(&entry.name)?),
                        display_name: entry.display_name,
                        kind: entry.kind,
                        metadata: entry.metadata,
                    }))
                })();
                match result {
                    Ok(None) => true,
                    Ok(Some(entry)) => {
                        stopped = !emit(entry);
                        !stopped
                    }
                    Err(error) => {
                        failure = Some(error);
                        stopped = true;
                        false
                    }
                }
            },
        );
        if let Some(error) = failure {
            return Err(error);
        }
        result.map_err(|error| {
            // Display alone replaces invalid native path units and omits kind.
            // Retain both in the backend description before tree summaries shorten it.
            ProviderError::Failed(format!(
                "{error}\nNative path: {:?}\nError kind: {:?}",
                error.path, error.kind,
            ))
        })?;
        check_cancel(cancel)?;
        Ok(!stopped && observed.is_some() == observing)
    }
}

#[derive(Debug)]
struct NativeContent(CapturedFile);
impl ContentSource for NativeContent {
    fn cleanup_unconfirmed(&self) -> bool {
        self.0.cleanup_unconfirmed()
    }
    fn release_on_worker(self: Arc<Self>) -> Result<(), midnight_plugin_host::Error> {
        let mut reference = crate::copy_nested_retirement::Retained::new(self);
        crate::copy_nested_retirement::content_step(|| {
            if reference.get().cleanup_unconfirmed() {
                return Err(midnight_plugin_host::Error(
                    crate::copy_nested_retirement::unconfirmed().to_string(),
                ));
            }
            let Some(owner) = Arc::into_inner(reference.take()) else {
                return Ok(());
            };
            crate::copy_nested_retirement::release_captured_file(owner.0)
        })
    }
    fn length(&self) -> u64 {
        self.0.length()
    }
    fn display_name(&self) -> String {
        self.0.display_name()
    }
    fn version(&self) -> Vec<u8> {
        self.0.stable_version()
    }
    fn validate(&self) -> Result<(), midnight_plugin_host::Error> {
        self.0.revalidate()
    }
    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, midnight_plugin_host::Error> {
        self.0.read_at(offset, length)
    }
}

#[cfg(test)]
pub(super) fn content_for_taint_test(source: CapturedFile) -> Arc<dyn ContentSource> {
    Arc::new(NativeContent(source))
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "native_seed_tests.rs"]
mod seed_tests;
