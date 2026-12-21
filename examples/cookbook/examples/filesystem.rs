//! Share the same backend across all four file tools without touching disk.
use norte::tools::files::{FileSystem, LocalFileSystem};
use norte::tools::{EditTool, ReadTool, SearchLimits, SearchTool, WriteTool};
use std::sync::Arc;

fn main() {
    let files: Arc<dyn FileSystem> = Arc::new(LocalFileSystem);
    let _read = ReadTool::new().with_file_system(files.clone());
    let _write = WriteTool::new().with_file_system(files.clone());
    let _edit = EditTool::new().with_file_system(files.clone());
    let _search = SearchTool::new(files, ".".into(), SearchLimits::default());
}
