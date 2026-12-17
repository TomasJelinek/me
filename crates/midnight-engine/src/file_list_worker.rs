//! Streaming UTF-8 generation to a private, sealed temporary file.
#[cfg(test)]
#[path = "file_list_worker_tests.rs"]
mod tests;
use super::file_list_actor::{Retention, sizes::Captured};
use super::file_list_records::{captured_record, check, error, selected};
use crate::private_spool::{PrivateSpool, SpoolContent, create_private_spool, private_spool_roots};
use crate::retirement::{RetirementLease, WorkerOwned};
use midnight_core::*;
use midnight_worker_platform::spool::{MAX_IO, PrivateSpoolDirectory, Spool};
use std::{collections::BTreeMap, fmt, io, sync::Arc};

/// The spool name of generated file lists (see `private_spool_roots`).
const SPOOL: &str = "file-list";

pub(super) struct OutputReservation {
    pub(super) lease: RetirementLease,
    pub(super) retention: Arc<Retention>,
}
struct Content {
    /// An anonymous spool in this user's first usable private root. It closes
    /// before its root guard, which then removes an unused per-process root.
    spool: PrivateSpool<Spool>,
    #[cfg(test)]
    after_drop: Option<Box<dyn Send + Sync>>,
    // The token survives native Spool destruction and any test-observed unwind.
    _retention: Arc<Retention>,
}
pub(super) struct Text(WorkerOwned<Content>);
#[cfg(test)]
impl Text {
    fn observe_drop(&mut self, probe: Box<dyn Send + Sync>) {
        self.0.after_drop = Some(probe);
    }
}
impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedFileList")
            .field("bytes", &self.0.spool.length())
            .finish()
    }
}
impl GeneratedTextSource for Text {
    fn length(&self) -> u64 {
        self.0.spool.length()
    }
    fn read_at(&self, offset: u64, output: &mut [u8]) -> io::Result<usize> {
        let count = output.len().min(MAX_IO);
        self.0.spool.read_at(offset, &mut output[..count])
    }
}

pub(super) enum Generated {
    Preview {
        text: String,
        items: u64,
        shown: u64,
        partial_item: bool,
    },
    Content {
        source: Arc<Text>,
        items: u64,
    },
}

#[cfg(test)]
fn generate(request: &FileListRequest, cancel: &Cancellation) -> Result<Generated, FsError> {
    let domain = crate::retirement::RetirementDomain::try_start(1, 0).unwrap();
    let quota = Arc::new(tokio::sync::Semaphore::new(1));
    generate_with_sizes(
        request,
        cancel,
        &Captured::default(),
        OutputReservation {
            lease: domain.try_reserve().unwrap(),
            retention: Arc::new(Retention {
                _permit: quota.try_acquire_owned().unwrap(),
            }),
        },
    )
}

pub(super) fn generate_with_sizes(
    request: &FileListRequest,
    cancel: &Cancellation,
    captured_sizes: &Captured,
    output: OutputReservation,
) -> Result<Generated, FsError> {
    check(cancel)?;
    if request.template.is_empty() {
        return Err(error("The file list template cannot be empty."));
    }
    let format = FileListTemplate::parse(&request.template).map_err(error)?;
    let environment: BTreeMap<_, _> = format
        .environment_names()
        .map(|name| {
            std::env::var(name)
                .map(|value| (name.to_owned(), value))
                .map_err(|_| {
                    error(format!(
                        "Environment variable {name} is unavailable or not Unicode."
                    ))
                })
        })
        .collect::<Result<_, _>>()?;
    let entries = selected(&request.capture, cancel)?;
    let sizes = captured_sizes.freeze(&entries, cancel)?;
    let sized_record = |entry: &Entry| {
        let mut row = captured_record(entry, &request.capture, &environment, cancel)?;
        if let Some(bytes) = sizes.directory_size(entry) {
            row.size = bytes.to_string();
        }
        Ok::<_, FsError>(row)
    };
    // Only `:max` fields need a first pass over every row. Without one, `render`
    // accepts empty widths and validates each row it renders: clipboard, viewer
    // and file output still validate every row before the spool is finished,
    // while a preview builds only the rows it shows.
    let mut widths = Vec::new();
    if format.needs_measurement() {
        for entry in &entries {
            check(cancel)?;
            format
                .measure(&sized_record(entry)?, &mut widths)
                .map_err(error)?;
        }
    }
    let preview = request.destination == FileListDestination::Preview;
    let mut spool = if preview {
        None
    } else {
        let roots = private_spool_roots(SPOOL, SpoolContent::Large);
        Some(
            create_private_spool(&roots, PrivateSpoolDirectory::create)
                .map_err(|e| error(e.to_string()))?,
        )
    };
    let mut text = String::new();
    // Rows collect into one buffer, so the spool takes one write per MAX_IO
    // bytes rather than one per row.
    let mut chunk = Vec::with_capacity(spool.as_ref().map_or(0, |_| MAX_IO));
    let mut shown = 0;
    let mut partial_item = false;
    for entry in &entries {
        check(cancel)?;
        if preview && (shown >= 12 || text.len() >= 16 * 1024) {
            break;
        }
        let row = format
            .render(&sized_record(entry)?, &widths)
            .map_err(error)?;
        if let Some(spool) = spool.as_deref_mut() {
            let mut bytes = row.as_bytes();
            while !bytes.is_empty() {
                let count = bytes.len().min(MAX_IO - chunk.len());
                chunk.extend_from_slice(&bytes[..count]);
                bytes = &bytes[count..];
                if chunk.len() == MAX_IO {
                    append(spool, &mut chunk, cancel)?;
                }
            }
        } else {
            let remaining = (16usize * 1024).saturating_sub(text.len());
            let mut end = row.len().min(remaining);
            while !row.is_char_boundary(end) {
                end -= 1;
            }
            text.push_str(&row[..end]);
            if end < row.len() {
                partial_item = end > 0;
                shown += u64::from(partial_item);
                break;
            }
            shown += 1;
        }
    }
    check(cancel)?;
    let items = entries.len() as u64;
    match spool {
        Some(mut spool) => {
            if !chunk.is_empty() {
                append(&mut spool, &mut chunk, cancel)?;
            }
            spool.finish().map_err(|e| error(e.to_string()))?;
            Ok(Generated::Content {
                source: Arc::new(Text(output.lease.own(Content {
                    spool,
                    #[cfg(test)]
                    after_drop: None,
                    _retention: output.retention,
                }))),
                items,
            })
        }
        None => Ok(Generated::Preview {
            text,
            items,
            shown,
            partial_item,
        }),
    }
}

/// Write the buffered rows at the end of the spool and empty the buffer.
fn append(spool: &mut Spool, chunk: &mut Vec<u8>, cancel: &Cancellation) -> Result<(), FsError> {
    check(cancel)?;
    spool
        .append(spool.length(), chunk)
        .map_err(|e| error(e.to_string()))?;
    chunk.clear();
    Ok(())
}

struct Source {
    source: Arc<Text>,
    offset: u64,
    entry: TransferEntry,
}
pub(super) fn transfer(source: Arc<Text>) -> Box<dyn TransferSource> {
    let entry = TransferEntry {
        item: MutationItem {
            path: "file-list.txt".into(),
            kind: EntryKind::File,
            metadata: EntryMetadata {
                size: Some(source.length()),
                ..Default::default()
            },
        },
        identity: TransferIdentity {
            device: 0,
            object: [0; 16],
        },
    };
    Box::new(Source {
        source,
        offset: 0,
        entry,
    })
}
impl TransferSource for Source {
    fn entry(&self) -> &TransferEntry {
        &self.entry
    }
    fn native_identity(&self) -> Option<TransferIdentity> {
        None
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        check(cancel)
    }
    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        check(cancel)?;
        let count = self
            .source
            .read_at(self.offset, buffer)
            .map_err(|e| error(e.to_string()))?;
        self.offset += count as u64;
        Ok(count)
    }
    fn next_child(&mut self, _: &Cancellation) -> Result<Option<Box<dyn TransferSource>>, FsError> {
        Ok(None)
    }
}
