//! Where a file tool reads and writes, as a trait a host can replace.
//!
//! The read, write and edit executors own the policy of a call: what is
//! requested, what is bounded, what a failure says. What they do not own is
//! *where* the bytes live. A [`crate::files::FileSystem`] does that, and a host that keeps its
//! files somewhere else — an object store, a container, an in-memory tree for a
//! simulation or a test — implements the trait and hands it to
//! [`ReadTool::with_file_system`](crate::ReadTool::with_file_system),
//! [`WriteTool::with_file_system`](crate::WriteTool::with_file_system) or
//! [`EditTool::with_file_system`](crate::EditTool::with_file_system).
//!
//! [`crate::files::LocalFileSystem`] is the default: the files of this host.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use norte_core::Result;

/// What a path holds, as far as a tool cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// A regular file, which is the only thing a tool reads or writes.
    File,
    /// A directory.
    Directory,
    /// Something else: a FIFO, a socket or a device, which can block a call
    /// forever and is refused.
    Other,
    /// Nothing is there.
    Missing,
}

/// Reads and writes the files a tool is given.
///
/// A path is the key: an implementation maps it onto whatever its storage
/// calls a name, so the tool's requests stay the same wherever the bytes are.
#[async_trait]
pub trait FileSystem: Send + Sync {
    /// What is at `path`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the path cannot be inspected.
    async fn kind(&self, path: &Path) -> Result<FileKind>;

    /// Reads `path`, refusing anything larger than `max_bytes`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when it cannot be read, a limit error when it is
    /// larger than `max_bytes`, and an input error when it is not a regular
    /// file.
    async fn read(&self, path: &Path, max_bytes: usize) -> Result<Vec<u8>>;

    /// Replaces `path` with `bytes` as one step: a reader sees the old content
    /// or the new one, never a half-written file.
    ///
    /// The call runs on the blocking pool, so abandoning the future does not
    /// undo a write that already started: the write finishes, and only the
    /// confirmation of it is lost.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the write fails.
    async fn write(&self, path: &Path, bytes: &[u8]) -> Result<()>;

    /// Writes `bytes` onto `path` only if nothing is there, and says whether it
    /// wrote. The check and the write are one step, so the loser of a race
    /// cannot silently replace the winner.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the write fails for a reason other than the
    /// name being taken.
    async fn create(&self, path: &Path, bytes: &[u8]) -> Result<bool>;

    /// The directories a write to `path` would have to create: every missing
    /// ancestor, from the closest one up.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the path cannot be inspected.
    async fn missing_parents(&self, path: &Path) -> Result<Vec<PathBuf>>;
}

/// The default file system: the files of this host.
///
/// Each operation runs the blocking system call on the runtime's blocking pool
/// instead of on the executor thread. A read is quick until it is not, and
/// `sync_all` on a write can wait on a device for a long time: running that
/// inside a future would stall every other task sharing the thread.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalFileSystem;

/// Runs `operation` on the blocking pool and awaits its answer.
///
/// A join failure means the blocking task panicked or the runtime is shutting
/// down. It does not prove the operation had no effect: the task may have
/// written bytes before it failed. What is lost is a reliable confirmation of
/// the result, which is reported as an I/O error rather than hidden.
///
/// Dropping the future does not cancel the operation either: once it started it
/// runs to its end on the blocking pool, so a caller that abandons the wait has
/// abandoned only the wait, not the write.
#[cfg(not(target_arch = "wasm32"))]
async fn blocking<T, F>(operation: F) -> Result<T>
where
    F: FnOnce() -> Result<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(operation).await {
        Ok(result) => result,
        Err(error) => Err(norte_core::Error::Io(std::io::Error::other(
            error.to_string(),
        ))),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[async_trait]
impl FileSystem for LocalFileSystem {
    async fn kind(&self, path: &Path) -> Result<FileKind> {
        let path = path.to_owned();
        blocking(move || {
            Ok(match std::fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => FileKind::File,
                Ok(metadata) if metadata.is_dir() => FileKind::Directory,
                Ok(_) => FileKind::Other,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => FileKind::Missing,
                Err(error) => return Err(crate::fs::io_error(&path, &error)),
            })
        })
        .await
    }

    async fn read(&self, path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
        let path = path.to_owned();
        blocking(move || crate::fs::read_bytes(&path, max_bytes)).await
    }

    async fn write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let path = path.to_owned();
        let bytes = bytes.to_vec();
        blocking(move || crate::fs::write_atomic(&path, &bytes)).await
    }

    async fn create(&self, path: &Path, bytes: &[u8]) -> Result<bool> {
        let path = path.to_owned();
        let bytes = bytes.to_vec();
        blocking(move || crate::fs::write_new(&path, &bytes)).await
    }

    async fn missing_parents(&self, path: &Path) -> Result<Vec<PathBuf>> {
        let path = path.to_owned();
        blocking(move || Ok(crate::fs::missing_parents(&path))).await
    }
}
