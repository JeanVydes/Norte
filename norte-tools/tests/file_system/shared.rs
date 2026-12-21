use super::InMemory;
use async_trait::async_trait;
use norte_core::{Error, FnExecutor, Result, ToolContext};
use norte_tools::files::{
    FileCursor, FileEntry, FileHandle, FileSystem, LocalFileSystem, WalkLimits,
};
use norte_tools::{
    EditRequest, EditTool, ReadRequest, ReadTool, SearchLimits, SearchRequest, SearchTool,
    WriteRequest, WriteTool,
};
use std::path::Path;
use std::sync::Arc;

struct Snapshot(std::vec::IntoIter<FileEntry>);
struct Bytes(Vec<u8>);

fn active(ctx: &ToolContext) -> Result<()> {
    if ctx.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

pub(super) fn walk(
    memory: &InMemory,
    root: &Path,
    ctx: &ToolContext,
    limits: WalkLimits,
) -> Result<Box<dyn FileCursor>> {
    active(ctx)?;
    let files = memory
        .files
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limit = limits.max_entries.min(limits.max_files);
    if files.len() > limit {
        return Err(Error::LimitExceeded {
            what: "snapshot".into(),
            limit,
        });
    }
    let mut entries = Vec::new();
    for (key, value) in files.iter() {
        active(ctx)?;
        if let Ok(name) = key.strip_prefix(root) {
            if name.components().count() <= limits.max_depth.saturating_add(1) {
                entries.push(FileEntry::File {
                    path: name.to_string_lossy().replace('\\', "/"),
                    file: Box::new(Bytes(value.clone())),
                });
            }
        }
    }
    Ok(Box::new(Snapshot(entries.into_iter())))
}
#[async_trait]
impl FileCursor for Snapshot {
    async fn next(&mut self, ctx: &ToolContext) -> Result<Option<FileEntry>> {
        active(ctx)?;
        Ok(self.0.next())
    }
    async fn finish(self: Box<Self>, ctx: &ToolContext) -> Result<()> {
        active(ctx)
    }
}
#[async_trait]
impl FileHandle for Bytes {
    async fn read(mut self: Box<Self>, ctx: &ToolContext, cap: usize) -> Result<Vec<u8>> {
        active(ctx)?;
        self.0.truncate(cap);
        Ok(self.0)
    }
}

async fn exercise(files: Arc<dyn FileSystem>, root: &Path) -> Result<()> {
    let path = root.join("state.txt");
    let write = WriteTool::new().with_file_system(files.clone());
    let read = ReadTool::new().with_file_system(files.clone());
    let edit = EditTool::new().with_file_system(files.clone());
    let search = SearchTool::new(files.clone(), root.into(), SearchLimits::default());
    assert!(
        !write
            .call(WriteRequest::create(&path, "status alpha\n"))
            .await?
            .is_error
    );
    let out = read.call(ReadRequest::new(&path)).await?;
    assert!(
        out.parts
            .iter()
            .filter_map(norte_core::Part::as_text)
            .any(|s| s.contains("alpha"))
    );
    assert!(
        !edit
            .call(EditRequest::new(&path, "alpha", "beta"))
            .await?
            .is_error
    );
    assert_eq!(files.read(&path, 64).await?, b"status beta\n");
    let result = search
        .search(
            &ToolContext::new(),
            SearchRequest {
                name: None,
                directory: None,
                content: Some("beta".into()),
            },
        )
        .await?;
    assert_eq!(result.matches.len(), 1);
    assert_eq!(
        result.matches.first().map(|m| (m.path.as_str(), m.line)),
        Some(("state.txt", Some(1)))
    );
    Ok(())
}

#[tokio::test]
async fn memory_only_files_are_searchable() -> Result<()> {
    let root = std::env::temp_dir().join(format!("virtual-only-{}", std::process::id()));
    assert!(!root.exists());
    exercise(Arc::new(InMemory::default()), &root).await?;
    assert!(!root.exists());
    Ok(())
}

#[tokio::test]
async fn disk_tools_share_one_instance() -> Result<()> {
    let root = std::env::temp_dir().join(format!("disk-only-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let result = exercise(Arc::new(LocalFileSystem), &root).await;
    std::fs::remove_dir_all(root)?;
    result
}
