//! A file system the host provides, built only on the `FileSystem` port.
//!
//! The default reads and writes this host's disk. A host may keep its files
//! somewhere else entirely: an object store, a container, or a tree in memory
//! for a simulation. These cases observe writes and edits through the port.

#[path = "file_system/shared.rs"]
mod shared;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use norte_core::{FnExecutor, Result};
use norte_tools::files::{FileKind, FileSystem};
use norte_tools::{
    EditCode, EditOutcome, EditRequest, EditTool, WriteCode, WriteOutput, WriteRequest, WriteTool,
};

/// A file system in memory, keyed by path.
#[derive(Debug, Default)]
struct InMemory {
    files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
    mutations: AtomicUsize,
}

impl InMemory {
    fn contents(&self, path: &Path) -> Option<Vec<u8>> {
        self.files.lock().ok()?.get(path).cloned()
    }
}

#[async_trait]
impl FileSystem for InMemory {
    async fn walk(
        &self,
        root: &Path,
        ctx: &norte_core::ToolContext,
        limits: norte_tools::files::WalkLimits,
    ) -> Result<Box<dyn norte_tools::files::FileCursor>> {
        shared::walk(self, root, ctx, limits)
    }
    async fn kind(&self, path: &Path) -> Result<FileKind> {
        let files = self
            .files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(match files.get(path) {
            Some(_) => FileKind::File,
            None => FileKind::Missing,
        })
    }

    async fn read(&self, path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
        let files = self
            .files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bytes = files.get(path).cloned().ok_or_else(|| {
            norte_core::Error::InvalidInput(format!("{} is not there", path.display()))
        })?;
        if bytes.len() > max_bytes {
            return Err(norte_core::Error::LimitExceeded {
                what: path.display().to_string(),
                limit: max_bytes,
            });
        }
        Ok(bytes)
    }

    async fn write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.mutations.fetch_add(1, Ordering::Relaxed);
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    async fn create(&self, path: &Path, bytes: &[u8]) -> Result<bool> {
        self.mutations.fetch_add(1, Ordering::Relaxed);
        let mut files = self
            .files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if files.contains_key(path) {
            return Ok(false);
        }
        files.insert(path.to_path_buf(), bytes.to_vec());
        Ok(true)
    }

    async fn missing_parents(&self, _path: &Path) -> Result<Vec<PathBuf>> {
        Ok(Vec::new())
    }
}

fn request(path: &str, content: &str, overwrite: bool) -> WriteRequest {
    if overwrite {
        WriteRequest::replace(path, content)
    } else {
        WriteRequest::create(path, content)
    }
}

/// The tool's structured output, decoded.
///
/// A helper outside a `#[test]` cannot panic, so the failure is returned and
/// the test unwraps it at the call site.
fn output(out: &norte_core::ToolOutput) -> Result<WriteOutput> {
    let structured = out.structured.clone().unwrap_or_default();
    serde_json::from_value(structured).map_err(norte_core::Error::from)
}

#[tokio::test]
async fn a_host_file_system_receives_the_write() {
    let files = Arc::new(InMemory::default());
    let tool = WriteTool::new().with_file_system(files.clone());

    let result = tool
        .call(request("notes/today.md", "hello", false))
        .await
        .expect("write");

    assert_eq!(output(&result).expect("decoded").code, WriteCode::Created);
    assert_eq!(
        files.contents(Path::new("notes/today.md")),
        Some(b"hello".to_vec()),
        "the bytes are in the host's store, not on this disk"
    );
    assert!(!Path::new("notes/today.md").exists());
}

#[tokio::test]
async fn a_host_file_system_decides_whether_a_name_is_taken() {
    let files = Arc::new(InMemory::default());
    let tool = WriteTool::new().with_file_system(files.clone());

    tool.call(request("a.txt", "first", false))
        .await
        .expect("first");
    let refused = tool
        .call(request("a.txt", "second", false))
        .await
        .expect("exists is an answer, not an error");
    assert_eq!(output(&refused).expect("decoded").code, WriteCode::Exists);
    assert_eq!(files.contents(Path::new("a.txt")), Some(b"first".to_vec()));

    let replaced = tool
        .call(request("a.txt", "second", true))
        .await
        .expect("overwrite");
    assert_eq!(
        output(&replaced).expect("decoded").code,
        WriteCode::Overwritten
    );
    assert_eq!(files.contents(Path::new("a.txt")), Some(b"second".to_vec()));
}

#[tokio::test]
async fn a_partial_edit_with_no_net_change_does_not_write() {
    let path = PathBuf::from("notes/state.txt");
    let original = b"status: alpha\n";
    let files = Arc::new(InMemory {
        files: Mutex::new(BTreeMap::from([(path.clone(), original.to_vec())])),
        ..InMemory::default()
    });
    let request = EditRequest::new(&path, "status: alpha", "status: beta")
        .with_edit("status: beta", "status: beta")
        .with_edit("status: beta", "status: alpha");
    let output = EditTool::new()
        .with_file_system(files.clone())
        .call(request)
        .await
        .expect("reported partial outcome");
    assert!(output.is_error);
    let outcome: EditOutcome =
        serde_json::from_value(output.structured.expect("structured")).expect("native outcome");
    assert_eq!(outcome.code, EditCode::Partial);
    assert!(!outcome.written);
    assert_eq!(
        outcome
            .matches
            .iter()
            .map(|edit| edit.edit)
            .collect::<Vec<_>>(),
        [0, 2]
    );
    assert_eq!(
        outcome
            .failures
            .iter()
            .map(|edit| edit.edit)
            .collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(files.contents(&path).as_deref(), Some(original.as_slice()));
    assert_eq!(files.mutations.load(Ordering::Relaxed), 0);
    let report = output
        .parts
        .first()
        .and_then(norte_core::Part::as_text)
        .expect("text report");
    assert!(report.contains("nothing was written"), "{report}");
    assert!(!report.contains("were written"), "{report}");
}
