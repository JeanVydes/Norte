//! Search over a host-granted source. Display names are never opened by this tool.
//!
//! Sources own authority, isolation and snapshot consistency. Results are
//! deterministic for one stable source snapshot; they do not grant a later
//! read by name. No local filesystem is implicitly available.

use async_trait::async_trait;
use norte_core::{
    Error, FnExecutor, Result, ToolContext, ToolDeclaration, ToolMetadata, ToolOutput,
};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod scan;

/// Host limits, never taken from a model request.
#[derive(Clone, Copy, Debug)]
pub struct SearchLimits {
    /// Maximum directory components below the root (zero means root files only).
    pub max_depth: usize,
    /// Includes directories, filtered and skipped entries.
    pub max_entries: usize,
    /// Maximum file candidates, including filtered files.
    pub max_files: usize,
    /// Maximum searchable bytes per file, excluding one overflow probe.
    pub max_file_bytes: usize,
    /// Maximum attempted payload bytes across files, including overflow probes.
    pub max_total_bytes: usize,
    /// Maximum number of returned paths or matching lines.
    pub max_matches: usize,
    /// Maximum UTF-8 bytes of the JSON text result, including its envelope.
    pub max_output_bytes: usize,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            max_depth: 8,
            max_entries: 4096,
            max_files: 1024,
            max_file_bytes: 128 * 1024,
            max_total_bytes: 4 * 1024 * 1024,
            max_matches: 100,
            max_output_bytes: 8192,
        }
    }
}

/// A host-scoped source, never a model-selected root.
#[async_trait]
pub trait SearchSource: Send + Sync {
    /// Bind the grant only; do not examine entries until the first advance.
    /// During traversal, charge all physical entry and file inspections against
    /// the same ceilings, including rejected or buffered entries never yielded.
    /// The tool independently bounds yielded steps. A source may sort a complete,
    /// bounded directory listing, but must fail closed rather than present an
    /// arbitrarily ordered subset from an incomplete listing as deterministic.
    /// Do not hide examination work in sorting, filtering or remote paging.
    ///
    /// # Errors
    /// Return an error on denied authority, cancellation or traversal failure.
    async fn start(
        &self,
        context: &ToolContext,
        limits: SearchLimits,
    ) -> Result<Box<dyn SearchCursor>>;
}

/// One traversal. The host checks current grants and cancellation at every
/// advance, including EOF, and yields at most one entry per call.
#[async_trait]
pub trait SearchCursor: Send {
    /// Return one entry in stable order, or None at exhaustion. File names must
    /// be strictly increasing by UTF-8 path components. Skips must not hide candidates.
    ///
    /// # Errors
    /// Fail on revoked authority, cancellation or inconsistent enumeration.
    async fn next(&mut self, context: &ToolContext) -> Result<Option<SearchEntry>>;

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
pub enum SearchEntry {
    /// Directory or non-file skipped by the host.
    SkipNonFile,
    /// A non-disclosable file candidate. Charged against both ceilings.
    SkipFile,
    /// Authorized regular file at the time of enumeration.
    File {
        /// Relative slash-separated display name, at most 4096 UTF-8 bytes.
        path: String,
        /// Pinned descriptor, snapshot or conditionally versioned object.
        file: Box<dyn SearchFile>,
    },
}

/// A single-use capability bound to the object the cursor examined.
#[async_trait]
pub trait SearchFile: Send {
    /// Return the first min(length, cap) bytes, checking current authority and
    /// cancellation during access and before disclosure. No uncharged retries,
    /// extra probes or reopening by display name. An unpinned remote object
    /// requires a version-conditional read. Short reads must imply EOF.
    ///
    /// # Errors
    /// Abort the search on denied, cancelled, changed or failed access.
    async fn read(self: Box<Self>, context: &ToolContext, cap: usize) -> Result<Vec<u8>>;
}

/// Regex filters are conjunctive; content is searched only when requested.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    /// Match the file basename. Omit to allow all names.
    pub name: Option<String>,
    /// Match the relative parent directory (empty at root).
    pub directory: Option<String>,
    /// Match individual UTF-8 text lines. Omit for names only.
    pub content: Option<String>,
}

/// One file or one matched line number. No file contents are disclosed.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchMatch {
    /// Source-relative display name.
    pub path: String,
    /// One-based line number for content matches.
    pub line: Option<usize>,
}

/// Bounded output in source path order, then line order.
#[derive(Debug, Serialize, Deserialize)]
pub struct SearchOutput {
    /// At least one limit was reached or a file exceeded the read allowance.
    /// Binary or non-UTF-8 data is outside the content search domain.
    pub truncated: bool,
    /// Matching paths and optional line numbers.
    pub matches: Vec<SearchMatch>,
}

/// No ambient file or directory access.
#[norte_core::tool(
    name = "search",
    description = "Search authorized file names and optional UTF-8 line content with regular expressions. Return relative paths and matching line numbers in bounded JSON text."
)]
pub struct SearchTool {
    source: Arc<dyn SearchSource>,
    limits: SearchLimits,
}

impl SearchTool {
    /// Bind the host's source and non-overridable limits.
    #[must_use]
    pub fn new(source: Arc<dyn SearchSource>, limits: SearchLimits) -> Self {
        Self { source, limits }
    }

    /// Register using the native typed SDK executor.
    #[must_use]
    pub fn into_declaration(self) -> ToolDeclaration<SearchRequest> {
        ToolDeclaration::new(Self::NAME, Self::DESCRIPTION, Arc::new(self))
    }
}

#[async_trait]
impl FnExecutor<SearchRequest, ToolOutput> for SearchTool {
    async fn call(&self, request: SearchRequest) -> Result<ToolOutput> {
        self.call_with_context(&ToolContext::new(), request).await
    }
    async fn call_with_context(
        &self,
        context: &ToolContext,
        request: SearchRequest,
    ) -> Result<ToolOutput> {
        let (result, cursor) = self.scan(context, request).await?;
        let text = serde_json::to_string(&result)?;
        active(context)?;
        cursor.finish(context).await?;
        active(context)?;
        Ok(ToolOutput::text(text))
    }
}

fn active(context: &ToolContext) -> Result<()> {
    if context.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn compile(pattern: Option<&str>) -> Result<Option<Regex>> {
    let Some(pattern) = pattern else {
        return Ok(None);
    };
    if pattern.is_empty() || pattern.len() > 4096 {
        return Err(Error::InvalidInput("search: invalid pattern length".into()));
    }
    RegexBuilder::new(pattern)
        .size_limit(1024 * 1024)
        .dfa_size_limit(256 * 1024)
        .build()
        .map(Some)
        .map_err(|_| Error::InvalidInput("search: invalid or too complex pattern".into()))
}
