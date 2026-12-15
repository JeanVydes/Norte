//! Public SDK search with a version-bound virtual source and no ambient I/O.
#![cfg(not(target_arch = "wasm32"))]
use async_trait::async_trait;
use norte_core::{Error, Result, ToolContext, ToolName, ToolRegistry};
use norte_tools::{
    SearchCursor, SearchEntry, SearchFile, SearchLimits, SearchRequest, SearchSource, SearchTool,
};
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

#[async_trait]
impl SearchSource for Source {
    async fn start(&self, _: &ToolContext, _: SearchLimits) -> Result<Box<dyn SearchCursor>> {
        Ok(Box::new(Cursor(
            self.clone(),
            vec!["", "dir/a.rs", "dir/b.rs", "dir-file"].into_iter(),
        )))
    }
}
#[async_trait]
impl SearchCursor for Cursor {
    async fn finish(self: Box<Self>, _: &ToolContext) -> Result<()> {
        if self.0.revoked {
            return Err(Error::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        Ok(())
    }

    async fn next(&mut self, _: &ToolContext) -> Result<Option<SearchEntry>> {
        Ok(self.1.next().map(|path| {
            self.0.entries.fetch_add(1, Ordering::Relaxed);
            if path.is_empty() {
                SearchEntry::SkipNonFile
            } else if self.0.denied_files {
                SearchEntry::SkipFile
            } else {
                SearchEntry::File {
                    path: path.to_owned(),
                    file: Box::new(File(self.0.clone())),
                }
            }
        }))
    }
}
#[async_trait]
impl SearchFile for File {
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
    let tool = SearchTool::new(Arc::new(source.clone()), limits);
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
    let tool = SearchTool::new(Arc::new(Source::default()), limits);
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
    let tool = SearchTool::new(Arc::new(source.clone()), SearchLimits::default());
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
    let tool = SearchTool::new(Arc::new(source.clone()), limits);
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
    let tool = SearchTool::new(Arc::new(source.clone()), limits);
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
    let tool = SearchTool::new(Arc::new(source.clone()), limits);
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
    let tool = SearchTool::new(Arc::new(source.clone()), limits);
    let result = tool.search(&ToolContext::new(), request()).await?;
    assert!(result.truncated && result.matches.is_empty());
    assert_eq!(source.entries.load(Ordering::Relaxed), 3);
    assert_eq!(source.size.load(Ordering::Relaxed), 0);
    Ok(())
}
