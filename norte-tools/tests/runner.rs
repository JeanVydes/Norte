//! Where a command runs: the runner the shell tool asks to start a process.
//!
//! The tool owns the policy of a call (bounds, redaction, audit, result shape);
//! a runner owns the process. A host that needs its commands in a sandbox, over
//! SSH or in a container implements [`CommandRunner`] and hands it to
//! [`ShellTool::with_runner`](norte_tools::ShellTool::with_runner).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use norte_core::FnExecutor;
use norte_tools::{CommandRunner, LocalRunner, ShellRequest, ShellTool, Spawned};
use tokio::process::Command;

/// A runner that records what the tool asked for and starts the same local
/// command, so the result is a real one.
#[derive(Debug, Default)]
struct Recording {
    scripts: Mutex<Vec<String>>,
}

#[async_trait]
impl CommandRunner for Recording {
    async fn spawn(&self, request: &ShellRequest, command: Command) -> norte_core::Result<Spawned> {
        if let Ok(mut scripts) = self.scripts.lock() {
            scripts.push(request.script.clone());
        }
        LocalRunner.spawn(request, command).await
    }
}

#[tokio::test]
async fn a_host_runner_starts_the_command_the_tool_asked_for() {
    let runner = Arc::new(Recording::default());
    let tool = ShellTool::new().with_runner(runner.clone());

    let output = tool
        .call(ShellRequest::shell("echo through the runner"))
        .await
        .expect("execute");

    assert!(!output.is_error);
    assert_eq!(
        runner.scripts.lock().expect("scripts").as_slice(),
        ["echo through the runner"],
        "the tool asked the runner to start its script"
    );
    assert!(
        output
            .parts
            .first()
            .and_then(|part| part.as_text())
            .is_some_and(|text| text.contains("through the runner")),
        "the runner's process output is the result: {output:?}"
    );
}
