//! The setup the shell cases share.

use std::sync::Mutex;

use super::super::*;

pub(super) fn request(script: &str) -> ShellRequest {
    ShellRequest::shell(script)
}

pub(super) fn structured(output: &ToolOutput) -> Value {
    output.structured.clone().expect("structured")
}

/// Waits until `path` exists, so a test that races a spawned process never
/// depends on how long the process takes to start.
pub(super) async fn wait_for(path: &std::path::Path) {
    for _ in 0..1000 {
        if path.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for {}", path.display());
}

pub(super) fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("norte-command-{}-{label}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

pub(super) fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Waits for the process to record its own id, so the test never races the
/// child's first write.
#[cfg(unix)]
pub(super) fn read_pid(path: &std::path::Path) -> i32 {
    for _ in 0..500 {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(pid) = text.trim().parse() {
                return pid;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the process never recorded its pid at {}", path.display());
}

/// A sink that keeps what it is handed, for a test that has to know when a
/// byte went past rather than when the process wrote it.
#[derive(Default)]
pub(super) struct Echo(pub(super) Mutex<String>);

impl norte_core::ProgressSink for Echo {
    fn send(&self, progress: ToolProgress) {
        self.0
            .lock()
            .expect("lock")
            .push_str(&String::from_utf8_lossy(&progress.bytes));
    }
}

/// Waits for `needle` to appear in what the sink has been handed.
pub(super) async fn wait_for_progress(sink: &Arc<Echo>, needle: &str) {
    for _ in 0..1000 {
        if sink.0.lock().expect("lock").contains(needle) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for {needle:?} in the tool's progress");
}

#[derive(Default)]
pub(super) struct Sink(pub(super) Mutex<Vec<ToolProgress>>);

impl norte_core::ProgressSink for Sink {
    fn send(&self, progress: ToolProgress) {
        self.0.lock().expect("lock").push(progress);
    }
}

#[derive(Default)]
pub(super) struct Blobs(pub(super) Mutex<BTreeMap<BlobId, Vec<u8>>>);

#[async_trait::async_trait]
impl BlobStore for Blobs {
    async fn put(&self, bytes: &[u8]) -> Result<BlobId> {
        let id = BlobId::of(bytes);
        self.0.lock().expect("lock").insert(id, bytes.to_vec());
        Ok(id)
    }

    async fn get(&self, id: BlobId) -> Result<Vec<u8>> {
        self.0
            .lock()
            .expect("lock")
            .get(&id)
            .cloned()
            .ok_or(Error::BlobNotFound(id))
    }

    async fn contains(&self, id: BlobId) -> Result<bool> {
        Ok(self.0.lock().expect("lock").contains_key(&id))
    }
}

#[test]
pub(super) fn the_shell_defaults_its_interpreter() {
    let request: ShellRequest = serde_json::from_value(serde_json::json!({
        "script": "echo hi"
    }))
    .expect("a script is enough");
    assert_eq!(request.shell, DEFAULT_SHELL);
    assert_eq!(request.script, "echo hi");
}

#[test]
pub(super) fn the_schema_is_flat_and_the_shell_is_optional() {
    // The point of the tool: no discriminator to forget and no nested
    // `command` object. A model that sends `{"script": "cargo test"}` is
    // always understood.
    let declaration = ShellTool::new().into_declaration();
    let schema = serde_json::to_value(&declaration.parameters).expect("schema");
    let properties = schema["properties"].as_object().expect("properties");
    assert!(
        properties.contains_key("script"),
        "script is a top-level field"
    );
    assert!(
        properties.contains_key("shell"),
        "shell is a top-level field"
    );
    assert!(
        !properties.contains_key("command"),
        "there is no nested command object: {schema}"
    );
    assert!(
        schema.get("oneOf").is_none(),
        "no variant list to guess from: {schema}"
    );
    assert_eq!(properties["shell"]["default"], "sh");
    let required = schema["required"].as_array().expect("required");
    assert!(
        !required.iter().any(|field| field == "shell"),
        "shell stays optional: {schema}"
    );
    assert!(
        required.iter().any(|field| field == "script"),
        "script is required: {schema}"
    );
}
