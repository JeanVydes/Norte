use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::*;

pub(super) use norte_core::Part;

pub(super) const SOURCE: &str = concat!(
    "use std::fmt;\n",
    "\n",
    "pub struct Config {\n",
    "    pub port: u16,\n",
    "}\n",
    "\n",
    "pub fn main() {\n",
    "    let config = Config { port: 80 };\n",
    "    println!(\"{config:?}\");\n",
    "}\n",
);

pub(super) fn scratch(name: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let ticket = COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory =
        std::env::temp_dir().join(format!("norte-edit-{name}-{}-{ticket}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("scratch");
    directory
}

/// A file seeded with `content`, and the request that edits it.
pub(super) fn seeded(
    name: &str,
    content: &str,
    specs: Vec<(&str, &str)>,
) -> (PathBuf, EditRequest) {
    let path = scratch(name).join("main.rs");
    std::fs::write(&path, content).expect("seed");
    let request = EditRequest {
        path: path.clone(),
        edits: specs
            .into_iter()
            .map(|(old, new)| EditSpec {
                old: old.to_owned(),
                new: new.to_owned(),
                occurrence: None,
            })
            .collect(),
    };
    (path, request)
}

pub(super) async fn run(request: &EditRequest) -> ToolOutput {
    EditTool::new().call(request.clone()).await.expect("edit")
}

pub(super) fn structured(output: &ToolOutput) -> serde_json::Value {
    output.structured.clone().expect("structured")
}

pub(super) fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("read")
}

/// The text of a failed result, for an assertion that has to explain itself.
pub(super) fn describe_failure(output: &ToolOutput) -> String {
    output
        .parts
        .first()
        .and_then(Part::as_text)
        .unwrap_or_default()
        .to_owned()
}
