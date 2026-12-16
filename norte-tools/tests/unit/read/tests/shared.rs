//! The setup the read cases share.

use std::sync::atomic::{AtomicU64, Ordering};

use std::path::PathBuf;

use norte_core::Part;

use super::super::*;

pub(super) fn scratch(name: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let ticket = COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory =
        std::env::temp_dir().join(format!("norte-read-{name}-{}-{ticket}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("scratch");
    directory
}

pub(super) fn seed(directory: &std::path::Path, name: &str, content: &str) -> PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, content).expect("seed");
    path
}

/// A read with nothing selected: the whole file, from its first line.
pub(super) fn plain(path: &std::path::Path) -> ReadRequest {
    ReadRequest {
        path: path.to_path_buf(),
        lines: None,
        tail: None,
        pattern: None,
        context: None,
        invert: false,
        ignore_case: false,
        count_only: false,
        max_matches: None,
    }
}

pub(super) fn matching(path: &std::path::Path, pattern: &str) -> ReadRequest {
    ReadRequest {
        pattern: Some(pattern.to_owned()),
        ..plain(path)
    }
}

pub(super) async fn read(tool: ReadTool, request: ReadRequest) -> ReadOutput {
    let output = tool.call(request).await.expect("the read itself works");
    assert!(!output.is_error, "the read did not fail");
    serde_json::from_value(output.structured.expect("structured output"))
        .expect("the structured output is the documented shape")
}

pub(super) async fn failure(tool: ReadTool, request: ReadRequest) -> Error {
    tool.call(request).await.expect_err("the read fails")
}

pub(super) async fn rendered(tool: ReadTool, request: ReadRequest) -> String {
    let output = tool.call(request).await.expect("the read works");
    output
        .parts
        .first()
        .and_then(Part::as_text)
        .expect("the result carries text")
        .to_owned()
}

pub(super) fn numbers(output: &ReadOutput) -> Vec<usize> {
    output.lines.iter().map(|line| line.number).collect()
}
