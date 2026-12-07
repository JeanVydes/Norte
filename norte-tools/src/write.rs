//! The write executor: whole-file creation and replacement (FR-TOOL-WRITE-1,
//! FR-TOOL-WRITE-2).

use std::path::PathBuf;
use std::sync::Arc;

use norte_core::{
    Digest, Error, FnExecutor, Part, Result, ToolDeclaration, ToolMetadata, ToolOutput,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::files::{FileKind, FileSystem, LocalFileSystem};

/// A whole file, written in one call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct WriteRequest {
    /// The file to write. Parent directories are created.
    #[schemars(example = &"src/greeting.rs")]
    pub path: PathBuf,
    /// The complete contents of the file, verbatim.
    pub content: String,
    /// `true` replaces a file that already exists. `false` makes an existing
    /// file a failed call instead of a replacement. Defaults to `false`.
    #[serde(default)]
    #[schemars(
        default,
        description = "true replaces a file that already exists; false makes an existing file a failed call; defaults to false.",
        example = false
    )]
    pub overwrite: bool,
}

impl WriteRequest {
    /// A request that writes `content` onto `path`, refusing to replace a file
    /// that is already there.
    #[must_use]
    pub fn create(path: impl Into<PathBuf>, content: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            content: content.into(),
            overwrite: false,
        }
    }

    /// A request that writes `content` onto `path`, replacing whatever is
    /// there.
    #[must_use]
    pub fn replace(path: impl Into<PathBuf>, content: impl Into<String>) -> Self {
        Self {
            overwrite: true,
            ..Self::create(path, content)
        }
    }

    /// Replaces an existing file instead of failing on it.
    #[must_use]
    pub fn overwriting(mut self) -> Self {
        self.overwrite = true;
        self
    }
}

/// The outcome code of a write request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WriteCode {
    /// The file did not exist and now does.
    Created,
    /// The file existed, `overwrite` was set, and it was replaced.
    Overwritten,
    /// The file existed and `overwrite` was not set. Nothing was written.
    Exists,
}

/// What one write did. The digest fields are absent when the call refused to
/// replace an existing file, because then nothing on disk changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteOutput {
    /// The outcome code.
    pub code: WriteCode,
    /// The file the request named.
    pub path: PathBuf,
    /// Whether the file existed before the call.
    pub existed: bool,
    /// Whether parent directories were created.
    pub created_directories: bool,
    /// Bytes written, when the file was written.
    pub bytes: Option<usize>,
    /// Lines written, when the file was written.
    pub lines: Option<usize>,
    /// Digest of the content after the call, when the file was written.
    pub content_digest: Option<Digest>,
    /// Digest of the request as the executor judged it.
    pub request_digest: Digest,
}

/// Bounds for the write executor (FR-TOOL-FILE-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteLimits {
    /// Refuse content larger than this.
    pub max_bytes: usize,
}

impl Default for WriteLimits {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Creates or replaces a text file (FR-TOOL-WRITE-1).
///
/// The path comes from the request: what may be written is the host's policy
/// (FR-POL-1), not the executor's business.
#[norte_core::tool(
    name = "write",
    description = "Write a whole text file. Creates the parent directories. overwrite defaults to false: an existing file then makes the call fail. Set overwrite to true to replace it. Use edit to change part of a file."
)]
pub struct WriteTool {
    limits: WriteLimits,
    files: Arc<dyn FileSystem>,
}

impl WriteTool {
    /// A write tool with the default limits.
    #[must_use]
    pub fn new() -> Self {
        Self {
            limits: WriteLimits::default(),
            files: Arc::new(LocalFileSystem),
        }
    }

    /// Sets where the files live.
    ///
    /// The default is [`LocalFileSystem`], the files of this host. A host that
    /// keeps them elsewhere implements [`FileSystem`] and passes it here.
    #[must_use]
    pub fn with_file_system(mut self, files: Arc<dyn FileSystem>) -> Self {
        self.files = files;
        self
    }

    /// Sets the bounds on what may be written.
    #[must_use]
    pub fn with_limits(mut self, limits: WriteLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Turns the tool into a declaration the core registry accepts.
    #[must_use]
    pub fn into_declaration(self) -> ToolDeclaration<WriteRequest> {
        ToolDeclaration::new(Self::NAME, Self::DESCRIPTION, std::sync::Arc::new(self))
    }

    async fn run(&self, request: &WriteRequest) -> Result<ToolOutput> {
        if request.path.as_os_str().is_empty() {
            return Err(Error::InvalidInput("write: a path is required".to_owned()));
        }
        if request.content.len() > self.limits.max_bytes {
            return Err(Error::LimitExceeded {
                what: request.path.display().to_string(),
                limit: self.limits.max_bytes,
            });
        }
        let created_directories = !self.files.missing_parents(&request.path).await?.is_empty();
        let request_digest = Digest::of_json(&serde_json::to_value(request)?);

        // With `overwrite`, the file is replaced; without it, the creation is
        // itself the check, so a file that appears once this call has started is
        // not clobbered by a rename (FR-TOOL-WRITE-1).
        let created = if request.overwrite {
            let existed = self.files.kind(&request.path).await? != FileKind::Missing;
            self.files
                .write(&request.path, request.content.as_bytes())
                .await?;
            !existed
        } else {
            self.files
                .create(&request.path, request.content.as_bytes())
                .await?
        };
        if !created && !request.overwrite {
            let output = WriteOutput {
                code: WriteCode::Exists,
                path: request.path.clone(),
                existed: true,
                created_directories: false,
                bytes: None,
                lines: None,
                content_digest: None,
                request_digest,
            };
            return render(&output);
        }

        let output = WriteOutput {
            code: if created {
                WriteCode::Created
            } else {
                WriteCode::Overwritten
            },
            path: request.path.clone(),
            existed: !created,
            created_directories,
            bytes: Some(request.content.len()),
            lines: Some(request.content.lines().count()),
            content_digest: Some(Digest::of(request.content.as_bytes())),
            request_digest,
        };
        render(&output)
    }
}

impl Default for WriteTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl FnExecutor<WriteRequest, ToolOutput> for WriteTool {
    async fn call(&self, request: WriteRequest) -> Result<ToolOutput> {
        self.run(&request).await
    }
}

/// Convenience: build the suite's file writer as an erased function.
#[must_use]
pub fn write_tool() -> std::sync::Arc<dyn norte_core::AnyFunction> {
    std::sync::Arc::new(WriteTool::new().into_declaration())
}

/// Whether any directory between the root and the file has to be created.
fn render(output: &WriteOutput) -> Result<ToolOutput> {
    let body = match output.code {
        WriteCode::Created | WriteCode::Overwritten => {
            let verb = if output.code == WriteCode::Created {
                "wrote"
            } else {
                "replaced"
            };
            let bytes = output.bytes.unwrap_or_default();
            let lines = output.lines.unwrap_or_default();
            let directories = if output.created_directories {
                "; parent directories created"
            } else {
                ""
            };
            format!(
                "{verb} {} ({lines} lines, {bytes} bytes){directories}",
                output.path.display()
            )
        }
        WriteCode::Exists => format!(
            "write refused: {} already exists and overwrite is false; \
             pass overwrite=true to replace it",
            output.path.display()
        ),
    };
    audit(output);
    Ok(ToolOutput {
        parts: vec![Part::text(body)],
        structured: Some(serde_json::to_value(output)?),
        is_error: output.code == WriteCode::Exists,
    })
}

fn audit(output: &WriteOutput) {
    tracing::info!(
        target: "norte.audit",
        tool = "write",
        code = ?output.code,
        path = %output.path.display(),
        bytes = output.bytes,
        content_digest = ?output.content_digest.map(|digest| digest.to_string()),
        request_digest = %output.request_digest,
        "file written"
    );
}

#[cfg(test)]
#[path = "../tests/unit/write/tests.rs"]
mod tests;
