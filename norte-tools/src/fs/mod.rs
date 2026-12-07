//! File-system support shared by the write and edit executors: bounded reads,
//! atomic writes and the error shape both report (FR-TOOL-FILE-1, FR-TOOL-FILE-3).

use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use norte_core::{Error, Result};

/// How many symbolic links a write follows before it gives the name up as a
/// loop and refuses the call.
const MAX_LINK_HOPS: usize = 8;
/// How many temporary names to try before giving a collision up for good.
const TEMPORARY_ATTEMPTS: usize = 8;

/// Reads `path`, refusing anything larger than `max_bytes`.
///
/// The path must be a regular file. Opening a FIFO with no writer blocks
/// forever, and a socket or device can block or produce unbounded input, so
/// those are refused by type before the open: a tool call must not be able to
/// wedge the turn.
///
/// The size check is taken from the bytes actually read, not from metadata, so a
/// file that grows between the stat and the read cannot slip past the limit.
pub(crate) fn read_bytes(path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    require_regular_file(path)?;
    let file = std::fs::File::open(path).map_err(|error| io_error(path, &error))?;
    let cap = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::new();
    file.take(cap)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(path, &error))?;
    if bytes.len() > max_bytes {
        return Err(Error::LimitExceeded {
            what: path.display().to_string(),
            limit: max_bytes,
        });
    }
    Ok(bytes)
}

/// Refuses a path that is not a regular file.
///
/// `metadata` follows symbolic links, so a link to a FIFO is refused too. The
/// check is deliberately before the open: checking after would already be
/// blocked inside `open(2)`.
fn require_regular_file(path: &Path) -> Result<()> {
    let metadata = std::fs::metadata(path).map_err(|error| io_error(path, &error))?;
    if metadata.file_type().is_file() {
        return Ok(());
    }
    Err(Error::InvalidInput(format!(
        "{} is not a regular file; FIFOs, sockets and devices are refused because they can block \
         a tool indefinitely",
        path.display()
    )))
}

/// Writes `bytes` onto `path` through a sibling temporary file that is renamed
/// into place, so an interrupted call never leaves a half-written file and a
/// reader sees either the old file or the new one. Parent directories are
/// created and the temporary is removed when anything fails. An overwritten
/// file keeps its permissions (FR-TOOL-FILE-1).
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let path = &followed(path)?;
    let temporary = stage(path, bytes)?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(io_error(path, &error));
    }
    sync_parent(path);
    Ok(())
}

/// Writes `bytes` onto `path` only if nothing is there, and says whether it
/// wrote. The link *is* the check: a writer that looks first and then renames
/// lets the loser of a race silently replace the winner, because `rename`
/// always clobbers (FR-TOOL-WRITE-1). A filesystem where a hard link is
/// impossible cannot give that guarantee at all, and says so rather than
/// quietly doing the racy thing.
pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<bool> {
    let path = &followed(path)?;
    let temporary = stage(path, bytes)?;
    let created = match std::fs::hard_link(&temporary, path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {
            let _ = std::fs::remove_file(&temporary);
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!(
                    "{}: this filesystem cannot create a file without a hard link; \
                     pass overwrite=true to create or replace it",
                    path.display()
                ),
            )));
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            return Err(io_error(path, &error));
        }
    };
    let _ = std::fs::remove_file(&temporary);
    sync_parent(path);
    Ok(created)
}

/// Every directory a write to `path` would have to create, closest first.
///
/// The walk stops at the first ancestor that exists: everything above it does
/// too, so an empty answer means the parent is already there.
pub(crate) fn missing_parents(path: &Path) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    let mut parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    while let Some(directory) = parent {
        if directory.exists() {
            break;
        }
        missing.push(directory.to_path_buf());
        parent = directory
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
    }
    missing
}

/// Names an error after the file it is about: `std::io::Error` alone loses the
/// path, and the path is what the model needs to retry.
pub(crate) fn io_error(path: &Path, error: &std::io::Error) -> Error {
    Error::Io(std::io::Error::new(
        error.kind(),
        format!("{}: {error}", path.display()),
    ))
}

/// The name a write lands on: when the last component of `path` is a symbolic
/// link, the link is followed and what it points at is what gets written, so
/// editing a linked file never replaces the link with a copy of the file — what
/// a dotfile manager, a linked configuration or a checkout of symlinked sources
/// would lose. Only that last component is resolved: which names may be reached
/// through a directory is still the host's business, not this crate's
/// (FR-POL-1).
fn followed(path: &Path) -> Result<PathBuf> {
    let mut target = path.to_path_buf();
    for _ in 0..MAX_LINK_HOPS {
        let Ok(metadata) = std::fs::symlink_metadata(&target) else {
            return Ok(target);
        };
        if !metadata.file_type().is_symlink() {
            return Ok(target);
        }
        let Ok(link) = std::fs::read_link(&target) else {
            return Ok(target);
        };
        target = if link.is_absolute() {
            link
        } else {
            target
                .parent()
                .map_or(link.clone(), |parent| parent.join(&link))
        };
    }
    Err(io_error(
        path,
        &std::io::Error::other("too many symbolic links to follow"),
    ))
}

/// Places `bytes` in a sibling temporary of `path` and answers with its name,
/// parents created. The temporary is opened with `create_new`, so it is never
/// written through a name that is already there: a symbolic link planted at a
/// guessed name would otherwise have this write truncate whatever it points at.
/// The name carries a random part, so guessing it in advance takes more than
/// reading the process id (FR-TOOL-FILE-1).
fn stage(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        std::fs::create_dir_all(parent).map_err(|error| io_error(parent, &error))?;
    }
    let mut attempt = 0usize;
    loop {
        attempt = attempt.saturating_add(1);
        let temporary = temporary_path(path);
        match place(&temporary, path, bytes) {
            Ok(()) => return Ok(temporary),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if attempt == TEMPORARY_ATTEMPTS {
                    return Err(io_error(path, &error));
                }
            }
            Err(error) => {
                let _ = std::fs::remove_file(&temporary);
                return Err(io_error(path, &error));
            }
        }
    }
}

fn place(temporary: &Path, target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    if let Ok(metadata) = std::fs::metadata(target) {
        let _ = std::fs::set_permissions(temporary, metadata.permissions());
    }
    drop(file);
    Ok(())
}

/// Makes the new name durable where the platform allows a directory to be
/// synced: the content is flushed before the name appears, and this flushes the
/// directory entry afterwards, so a power cut cannot lose a file that was
/// already reported written. A platform that will not open a directory simply
/// has nothing more to give.
fn sync_parent(path: &Path) {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    if let Ok(directory) = std::fs::File::open(parent) {
        let _ = directory.sync_all();
    }
}

fn temporary_path(path: &Path) -> PathBuf {
    let name = path.file_name().map_or_else(
        || "file".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!(
        ".{name}.{}.{}.norte-tmp",
        std::process::id(),
        ticket()
    ))
}

/// A number that cannot be guessed before the call and differs on every one:
/// the counter is hashed with the hasher's per-process random seed.
fn ticket() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.finish()
}

#[cfg(test)]
#[path = "../../tests/unit/fs/tests.rs"]
mod tests;
