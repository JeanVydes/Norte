use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

fn scratch(name: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let ticket = COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "norte-write-{name}-{}-{ticket}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).expect("scratch");
    directory
}

fn request(path: &std::path::Path, content: &str, overwrite: bool) -> WriteRequest {
    WriteRequest {
        path: path.to_path_buf(),
        content: content.to_owned(),
        overwrite,
    }
}

fn structured(output: &ToolOutput) -> serde_json::Value {
    output.structured.clone().expect("structured")
}

#[tokio::test]
async fn creates_a_file_and_its_parent_directories() {
    let directory = scratch("create");
    let path = directory.join("src").join("config.rs");
    let output = WriteTool::new()
        .call(request(&path, "pub struct Config;\n", false))
        .await
        .expect("write");
    assert!(!output.is_error, "creating a file is not a failure");
    let structured = structured(&output);
    assert_eq!(structured["code"], "created");
    assert_eq!(structured["existed"], false);
    assert_eq!(structured["created_directories"], true);
    assert_eq!(structured["lines"], 1);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "pub struct Config;\n"
    );
    assert!(structured["content_digest"].is_string());
}

#[tokio::test]
async fn refuses_to_replace_a_file_without_overwrite() {
    let directory = scratch("refuse");
    let path = directory.join("kept.txt");
    std::fs::write(&path, "the original\n").expect("seed");
    let output = WriteTool::new()
        .call(request(&path, "the replacement\n", false))
        .await
        .expect("refused");
    assert!(output.is_error, "a refusal is a failed result");
    let structured = structured(&output);
    assert_eq!(structured["code"], "exists");
    assert_eq!(structured["existed"], true);
    assert!(
        structured["bytes"].is_null(),
        "nothing was written, so there is nothing to report"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "the original\n",
        "the file is untouched"
    );
}

#[tokio::test]
async fn replaces_a_file_when_overwrite_is_set() {
    let directory = scratch("replace");
    let path = directory.join("kept.txt");
    std::fs::write(&path, "the original\n").expect("seed");
    let output = WriteTool::new()
        .call(request(&path, "the replacement\n", true))
        .await
        .expect("write");
    assert!(!output.is_error);
    assert_eq!(structured(&output)["code"], "overwritten");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "the replacement\n"
    );
}

#[tokio::test]
async fn writes_an_empty_file() {
    let directory = scratch("empty");
    let path = directory.join("empty.txt");
    let output = WriteTool::new()
        .call(request(&path, "", false))
        .await
        .expect("write");
    let structured = structured(&output);
    assert_eq!(structured["bytes"], 0);
    assert_eq!(structured["lines"], 0);
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
}

#[tokio::test]
async fn an_empty_path_is_invalid_input() {
    let error = WriteTool::new()
        .call(request(std::path::Path::new(""), "text", true))
        .await
        .expect_err("invalid");
    assert!(matches!(error, Error::InvalidInput(reason) if reason.contains("path")));
}

#[tokio::test]
async fn writing_over_a_directory_names_the_path() {
    let directory = scratch("isdir");
    let error = WriteTool::new()
        .call(request(&directory, "text", true))
        .await
        .expect_err("directory");
    assert!(
        error
            .to_string()
            .contains(directory.to_string_lossy().as_ref())
    );
}

#[tokio::test]
async fn a_write_leaves_no_temporary_file_behind() {
    let directory = scratch("clean");
    let path = directory.join("file.txt");
    WriteTool::new()
        .call(request(&path, "content", true))
        .await
        .expect("write");
    let entries = std::fs::read_dir(&directory).expect("dir").count();
    assert_eq!(entries, 1);
}

#[tokio::test]
async fn the_rich_declarator_keeps_the_rendered_envelope() {
    let mut registry = norte_core::ToolRegistry::new();
    registry.register_tool(&WriteTool::new()).expect("register");
    let name = norte_core::ToolName::new("write").expect("name");
    let spec = registry.spec(&name).expect("spec");
    assert_eq!(spec.description, <WriteTool as ToolMetadata>::DESCRIPTION);

    let directory = scratch("envelope");
    let path = directory.join("from-registry.txt");
    let output = registry
        .execute(
            &norte_core::ToolContext::new(),
            &name,
            serde_json::json!({
                "path": path,
                "content": "through the registry\n",
                "overwrite": false
            }),
        )
        .await
        .expect("execute");
    assert!(!output.is_error);
    assert!(!output.parts.is_empty(), "a completed call reports output");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "through the registry\n"
    );
}

#[tokio::test]
async fn content_over_the_limit_is_refused_before_anything_is_written() {
    let directory = scratch("over-limit");
    let path = directory.join("big.txt");
    let tool = WriteTool::new().with_limits(WriteLimits { max_bytes: 4 });

    let error = tool
        .call(request(&path, "0123456789", false))
        .await
        .expect_err("over the limit");

    assert!(matches!(error, Error::LimitExceeded { limit: 4, .. }));
    assert!(!path.exists(), "the file was never created");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_of_two_concurrent_creations_wins() {
    let directory = scratch("two-writers");
    let path = directory.join("contested.txt");
    let tool = WriteTool::new();

    let first = tokio::spawn({
        let tool = tool.clone();
        let path = path.clone();
        async move { tool.call(request(&path, "one\n", false)).await }
    });
    let second = tokio::spawn({
        let tool = tool.clone();
        let path = path.clone();
        async move { tool.call(request(&path, "two\n", false)).await }
    });
    let first = first.await.expect("join").expect("call");
    let second = second.await.expect("join").expect("call");

    let winners = [&first, &second]
        .iter()
        .filter(|output| !output.is_error)
        .count();
    assert_eq!(winners, 1, "one file, one creator, whoever got there first");
    let content = std::fs::read_to_string(&path).expect("read");
    assert!(
        content == "one\n" || content == "two\n",
        "the loser wrote nothing over the winner: {content:?}"
    );
}

#[test]
fn the_write_defaults_are_the_documented_ones() {
    assert_eq!(WriteLimits::default().max_bytes, 16 * 1024 * 1024);
}

#[tokio::test]
async fn unknown_arguments_are_rejected_before_the_body_runs() {
    let mut registry = norte_core::ToolRegistry::new();
    registry.register_tool(&WriteTool::new()).expect("register");
    let name = norte_core::ToolName::new("write").expect("name");
    let error = registry
        .execute(
            &norte_core::ToolContext::new(),
            &name,
            serde_json::json!({
                "path": "ignored.txt",
                "content": "text",
                "overwrite": false,
                "mode": "append"
            }),
        )
        .await
        .expect_err("unknown field (FR-TOOL-2)");
    assert!(matches!(error, Error::InvalidToolArguments { .. }));
}

#[test]
fn a_write_request_defaults_overwrite_to_false() {
    let request: WriteRequest = serde_json::from_value(serde_json::json!({
        "path": "new.txt",
        "content": "hello\n"
    }))
    .expect("write request");
    assert!(!request.overwrite);
}

#[test]
fn the_write_schema_leaves_overwrite_optional() {
    let declaration = WriteTool::new().into_declaration();
    let schema = serde_json::to_value(&declaration.parameters).expect("schema");
    assert!(
        !schema["required"]
            .as_array()
            .is_some_and(|required| required.iter().any(|field| field == "overwrite")),
        "overwrite must stay optional: {schema}"
    );
    assert_eq!(schema["properties"]["overwrite"]["default"], false);
}
