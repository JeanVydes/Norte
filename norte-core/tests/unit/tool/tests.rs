use std::sync::Mutex;

use super::*;
use crate::declare_function;
use crate::tool::registry::FnTool;

#[derive(Debug, schemars::JsonSchema, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    path: String,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Output {
    content: String,
}

#[norte_core::tool(name = "read_file", description = "Read a file")]
#[derive(Debug)]
struct ReadFile;

#[async_trait::async_trait]
impl FnExecutor<Args, Output> for ReadFile {
    async fn call(&self, args: Args) -> Result<Output> {
        Ok(Output { content: args.path })
    }
}

#[tokio::test]
async fn the_metadata_provider_is_awaited() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let seen = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&seen);
    let provider = ToolMetadataProvider::new(move |_info| {
        let counter = Arc::clone(&counter);
        Box::pin(async move {
            // A callback that waits before answering: the point of the
            // future is that a host may have to write something first.
            tokio::task::yield_now().await;
            counter.fetch_add(1, Ordering::SeqCst);
            BTreeMap::from([("tenant".to_owned(), Value::from("one"))])
        })
    });
    let info = ToolCallInfo {
        correlation: CorrelationId::new(),
        turn: 1,
        call_id: CallId::new(),
        tool: ToolName::new("read_file").expect("a valid tool name"),
        arguments: Value::Null,
    };
    let metadata = provider.metadata(&info).await;
    assert_eq!(metadata.get("tenant"), Some(&Value::from("one")));
    assert_eq!(seen.load(Ordering::SeqCst), 1, "the callback ran once");
}

#[test]
fn the_attribute_carries_the_metadata() {
    assert_eq!(ReadFile::NAME, "read_file");
    assert_eq!(ReadFile::DESCRIPTION, "Read a file");
}

#[tokio::test]
async fn cancellation_propagates_through_the_context() {
    let context = ToolContext::new();
    let signal = context.cancellation();
    assert!(!context.is_cancelled());
    signal.cancel();
    assert!(context.is_cancelled());
    context.cancelled().await;
}

#[test]
fn progress_reaches_a_host_supplied_sink() {
    #[derive(Default)]
    struct Sink(Mutex<Vec<ToolProgress>>);

    impl ProgressSink for Sink {
        fn send(&self, progress: ToolProgress) {
            self.0.lock().expect("lock").push(progress);
        }
    }

    let sink = Arc::new(Sink::default());
    let context = ToolContext::new().with_progress(sink.clone());
    context.emit(ToolProgress {
        stream: ToolStream::Stderr,
        bytes: b"hi".to_vec(),
        last: false,
    });
    let sent = sink.0.lock().expect("lock");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].stream, ToolStream::Stderr);
}

#[test]
fn a_wrapper_can_read_the_sink_and_pass_progress_on() {
    // What a host wrapper needs: the engine's sink, and an `emit` that still
    // reaches it. Without the getter the wrapper could only replace the sink,
    // so the live view would end at the wrapper's door.
    #[derive(Default)]
    struct Sink(Mutex<Vec<ToolProgress>>);

    impl ProgressSink for Sink {
        fn send(&self, progress: ToolProgress) {
            self.0.lock().expect("lock").push(progress);
        }
    }

    let engine = Arc::new(Sink::default());
    let context = ToolContext::new().with_progress(engine.clone());
    let passed_on = context.progress().expect("the sink the engine installed");
    passed_on.send(ToolProgress {
        stream: ToolStream::Stdout,
        bytes: b"forwarded".to_vec(),
        last: false,
    });

    let sent = engine.0.lock().expect("lock");
    assert_eq!(
        sent.len(),
        1,
        "the engine's sink received what was passed on"
    );
    assert_eq!(sent[0].bytes, b"forwarded");
}

#[tokio::test]
async fn typed_tool_runs_through_the_erased_view() {
    let declaration: FunctionDeclaration<Args, Output> = ReadFile.declare();
    let function: Arc<dyn AnyFunction> = declaration.into();
    let output = function
        .execute(&ToolContext::new(), &serde_json::json!({ "path": "a" }))
        .await
        .expect("execute");
    assert_eq!(
        output.structured,
        Some(serde_json::json!({ "content": "a" }))
    );
}

#[tokio::test]
async fn unknown_arguments_are_typed_errors() {
    let declaration: FunctionDeclaration<Args, Output> = ReadFile.declare();
    let function: Arc<dyn AnyFunction> = declaration.into();
    let error = function
        .execute(
            &ToolContext::new(),
            &serde_json::json!({ "path": "a", "extra": true }),
        )
        .await
        .expect_err("unknown field");
    assert!(matches!(error, Error::InvalidToolArguments { .. }));
}

#[test]
fn specs_are_derived_from_the_declaration() {
    let declaration: FunctionDeclaration<Args, Output> = ReadFile.declare();
    let function: Arc<dyn AnyFunction> = declaration.into();
    let spec = function.spec().expect("spec");
    assert_eq!(spec.name.as_str(), "read_file");
    assert!(spec.parameters.get("properties").is_some());
}

#[tokio::test]
async fn raw_executors_still_wrap_through_the_macro() {
    let declaration = declare_function!(
        "read_file",
        "Read a file",
        Args,
        Output,
        FnTool::<Args, Output, _>::new(
            |args: Args| async move { Ok(Output { content: args.path }) }
        )
    );
    let function: Arc<dyn AnyFunction> = declaration.into();
    let output = function
        .execute(&ToolContext::new(), &serde_json::json!({ "path": "b" }))
        .await
        .expect("execute");
    assert_eq!(
        output.structured,
        Some(serde_json::json!({ "content": "b" }))
    );
}
