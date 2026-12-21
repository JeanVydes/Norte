use async_trait::async_trait;
use norte_core::{Error, Result, ToolContext};

/// Physical traversal budgets, including work buffered before disclosure.
#[derive(Clone, Copy, Debug)]
pub struct WalkLimits {
    /// Directory levels below the root. Zero permits root files only.
    pub max_depth: usize,
    /// All entries including directories and skips.
    pub max_entries: usize,
    /// All file candidates including filtered and skipped files.
    pub max_files: usize,
}

/// One traversal. The host checks current grants and cancellation at every
/// advance, including EOF, and yields at most one entry per call.
#[async_trait]
pub trait FileCursor: Send {
    /// Return one entry in stable order, or None at exhaustion. File names must
    /// be strictly increasing by UTF-8 path components. Skips must not hide candidates.
    ///
    /// # Errors
    /// Fail on revoked authority, cancellation or inconsistent enumeration.
    async fn next(&mut self, context: &ToolContext) -> Result<Option<FileEntry>>;

    /// Revalidate the captured authorization generation for the entire output
    /// (including every emitted label), even on early limit exits. No additional
    /// traversal or file reads are permitted. This does not grant subsequent
    /// disclosure by the consumer, which must check its own authority.
    ///
    /// # Errors
    /// Fail closed if authority has changed or cannot be established.
    async fn finish(self: Box<Self>, context: &ToolContext) -> Result<()>;
}

/// A charged traversal step. Never use the label as a read capability.
pub enum FileEntry {
    /// Directory or non-file skipped by the host.
    SkipNonFile,
    /// A non-disclosable file candidate. Charged against both ceilings.
    SkipFile,
    /// Authorized regular file at the time of enumeration.
    File {
        /// Relative slash-separated display name, at most 4096 UTF-8 bytes.
        path: String,
        /// Pinned descriptor, snapshot or conditionally versioned object.
        file: Box<dyn FileHandle>,
    },
}

/// A single-use capability bound to the object the cursor examined.
#[async_trait]
pub trait FileHandle: Send {
    /// Return the first min(length, cap) bytes, checking current authority and
    /// cancellation during access and before disclosure. No uncharged retries,
    /// extra probes or reopening by display name. An unpinned remote object
    /// requires a version-conditional read. Short reads must imply EOF.
    ///
    /// # Errors
    /// Abort access on denied, cancelled, changed or failed access.
    async fn read(self: Box<Self>, context: &ToolContext, cap: usize) -> Result<Vec<u8>>;
}

pub(crate) fn active(context: &ToolContext) -> Result<()> {
    if context.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
