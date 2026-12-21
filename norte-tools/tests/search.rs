//! Public SDK search with a version-bound virtual source and no ambient I/O.
#![cfg(not(target_arch = "wasm32"))]
use async_trait::async_trait;
use norte_core::{Error, Result, ToolContext, ToolName, ToolRegistry};
use norte_tools::files::{FileCursor, FileEntry, FileHandle, FileKind, FileSystem, WalkLimits};
use norte_tools::{SearchLimits, SearchRequest, SearchTool};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Clone, Default)]
struct Source {
    size: Arc<AtomicUsize>,
    entries: Arc<AtomicUsize>,
    cancel: bool,
    revoked: bool,
    denied_files: bool,
}
struct Cursor(Source, std::vec::IntoIter<&'static str>);
struct File(Source);
fn unsupported<T>() -> Result<T> {
    Err(Error::Io(std::io::ErrorKind::Unsupported.into()))
}

#[async_trait]
impl FileSystem for Source {
    async fn kind(&self, _: &Path) -> Result<FileKind> {
        unsupported()
    }
    async fn read(&self, _: &Path, _: usize) -> Result<Vec<u8>> {
        unsupported()
    }
    async fn write(&self, _: &Path, _: &[u8]) -> Result<()> {
        unsupported()
    }
    async fn create(&self, _: &Path, _: &[u8]) -> Result<bool> {
        unsupported()
    }
    async fn missing_parents(&self, _: &Path) -> Result<Vec<PathBuf>> {
        unsupported()
    }
    async fn walk(
        &self,
        root: &Path,
        _: &ToolContext,
        _: WalkLimits,
    ) -> Result<Box<dyn FileCursor>> {
        if root != Path::new(".") {
            return unsupported();
        }
        Ok(Box::new(Cursor(
            self.clone(),
            vec!["", "dir/a.rs", "dir/b.rs", "dir-file"].into_iter(),
        )))
    }
}
#[async_trait]
impl FileCursor for Cursor {
    async fn finish(self: Box<Self>, _: &ToolContext) -> Result<()> {
        if self.0.revoked {
            return Err(Error::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        Ok(())
    }

    async fn next(&mut self, _: &ToolContext) -> Result<Option<FileEntry>> {
        Ok(self.1.next().map(|path| {
            self.0.entries.fetch_add(1, Ordering::Relaxed);
            if path.is_empty() {
                FileEntry::SkipNonFile
            } else if self.0.denied_files {
                FileEntry::SkipFile
            } else {
                FileEntry::File {
                    path: path.to_owned(),
                    file: Box::new(File(self.0.clone())),
                }
            }
        }))
    }
}
#[async_trait]
impl FileHandle for File {
    async fn read(self: Box<Self>, context: &ToolContext, cap: usize) -> Result<Vec<u8>> {
        let bytes: Vec<_> = b"hello\nhello".iter().copied().take(cap).collect();
        self.0.size.fetch_add(bytes.len(), Ordering::Relaxed);
        if self.0.cancel {
            context.cancellation().cancel();
        }
        Ok(bytes)
    }
}

fn request() -> SearchRequest {
    SearchRequest {
        directory: Some("^dir$".into()),
        name: Some(r"\.rs$".into()),
        content: Some("^hello".into()),
    }
}

#[tokio::test]
async fn budgets_include_discards_probes_and_skips() -> Result<()> {
    let source = Source::default();
    let limits = SearchLimits {
        max_file_bytes: 4,
        max_total_bytes: 7,
        max_entries: 3,
        ..SearchLimits::default()
    };
    let tool = SearchTool::new(Arc::new(source.clone()), ".".into(), limits);
    let result = tool.search(&ToolContext::new(), request()).await?;
    assert!(result.truncated && result.matches.is_empty());
    assert_eq!(source.size.load(Ordering::Relaxed), 7);
    assert_eq!(source.entries.load(Ordering::Relaxed), 3);
    Ok(())
}

#[tokio::test]
async fn registry_correlates_bounded_content_matches() -> Result<()> {
    let limits = SearchLimits {
        max_matches: 3,
        max_output_bytes: 180,
        ..SearchLimits::default()
    };
    let tool = SearchTool::new(Arc::new(Source::default()), ".".into(), limits);
    let mut registry = ToolRegistry::new();
    registry.register_tool_declaration(tool.into_declaration())?;
    let output = registry
        .execute(
            &ToolContext::new(),
            &ToolName::new("search")?,
            serde_json::to_value(request())?,
        )
        .await?;
    let [norte_core::Part::Text(part)] = output.parts.as_slice() else {
        panic!("missing SDK text result")
    };
    assert!(part.text.len() <= limits.max_output_bytes);
    let result: norte_tools::SearchOutput = serde_json::from_str(&part.text)?;
    assert!(result.truncated);
    let hits: Vec<_> = result
        .matches
        .iter()
        .map(|item| (item.path.as_str(), item.line))
        .collect();
    assert_eq!(
        hits,
        [
            ("dir/a.rs", Some(1)),
            ("dir/a.rs", Some(2)),
            ("dir/b.rs", Some(1))
        ]
    );
    Ok(())
}

#[tokio::test]
async fn names_do_not_read_and_cancellation_suppresses_output() -> Result<()> {
    let source = Source {
        cancel: true,
        ..Source::default()
    };
    let tool = SearchTool::new(
        Arc::new(source.clone()),
        ".".into(),
        SearchLimits::default(),
    );
    let names = SearchRequest {
        content: None,
        ..request()
    };
    let result = tool.search(&ToolContext::new(), names).await?;
    assert_eq!(result.matches.len(), 2);
    assert_eq!(source.size.load(Ordering::Relaxed), 0);
    assert!(matches!(
        tool.search(&ToolContext::new(), request()).await,
        Err(Error::Cancelled)
    ));
    Ok(())
}

#[tokio::test]
async fn serialized_envelope_is_charged_before_a_hit_is_added() -> Result<()> {
    let limits = SearchLimits {
        max_output_bytes: 42,
        ..SearchLimits::default()
    };
    let source = Source::default();
    let tool = SearchTool::new(Arc::new(source.clone()), ".".into(), limits);
    let output = tool.search(&ToolContext::new(), request()).await?;
    assert!(output.truncated && output.matches.is_empty());
    assert!(serde_json::to_vec(&output)?.len() <= limits.max_output_bytes);
    assert_eq!(source.entries.load(Ordering::Relaxed), 2);
    Ok(())
}

#[tokio::test]
async fn invalid_depth_is_refused_before_a_read() {
    let limits = SearchLimits {
        max_depth: 0,
        ..SearchLimits::default()
    };
    let source = Source::default();
    let tool = SearchTool::new(Arc::new(source.clone()), ".".into(), limits);
    assert!(matches!(
        tool.search(&ToolContext::new(), request()).await,
        Err(Error::InvalidInput(_))
    ));
    assert_eq!(source.size.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn early_name_limit_still_checks_disclosure() {
    let source = Source {
        revoked: true,
        ..Source::default()
    };
    let limits = SearchLimits {
        max_matches: 1,
        ..SearchLimits::default()
    };
    let tool = SearchTool::new(Arc::new(source.clone()), ".".into(), limits);
    let names = SearchRequest {
        content: None,
        ..request()
    };
    assert!(
        matches!(tool.search(&ToolContext::new(), names).await, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied)
    );
    assert_eq!(source.entries.load(Ordering::Relaxed), 2);
    assert_eq!(source.size.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn denied_candidates_count_against_file_limit() -> Result<()> {
    let source = Source {
        denied_files: true,
        ..Source::default()
    };
    let limits = SearchLimits {
        max_files: 2,
        ..SearchLimits::default()
    };
    let tool = SearchTool::new(Arc::new(source.clone()), ".".into(), limits);
    let result = tool.search(&ToolContext::new(), request()).await?;
    assert!(result.truncated && result.matches.is_empty());
    assert_eq!(source.entries.load(Ordering::Relaxed), 3);
    assert_eq!(source.size.load(Ordering::Relaxed), 0);
    Ok(())
}

#[tokio::test]
async fn unsupported_root_is_not_an_empty_search() {
    let tool = SearchTool::new(
        Arc::new(Source::default()),
        "unsupported".into(),
        SearchLimits::default(),
    );
    assert!(
        matches!(tool.search(&ToolContext::new(),request()).await,Err(Error::Io(error)) if error.kind()==std::io::ErrorKind::Unsupported)
    );
}
