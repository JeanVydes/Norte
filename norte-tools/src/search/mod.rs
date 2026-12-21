//! Search over a host-granted source. Display names are never opened by this tool.
//!
//! Sources own authority, isolation and snapshot consistency. Results are
//! deterministic for one stable source snapshot; they do not grant a later
//! read by name. No local filesystem is implicitly available.

use crate::files::{FileSystem, active};
use async_trait::async_trait;
use norte_core::{
    Error, FnExecutor, Result, ToolContext, ToolDeclaration, ToolMetadata, ToolOutput,
};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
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
    files: Arc<dyn FileSystem>,
    root: PathBuf,
    limits: SearchLimits,
}

impl SearchTool {
    /// Bind the host's source and non-overridable limits.
    #[must_use]
    pub fn new(files: Arc<dyn FileSystem>, root: PathBuf, limits: SearchLimits) -> Self {
        Self {
            files,
            root,
            limits,
        }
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
