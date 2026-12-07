//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_request_cannot_override_a_host_variable() {
    let tool = ShellTool::new().with_env(BTreeMap::from([(
        "FROM_HOST".to_owned(),
        "host".to_owned(),
    )]));
    let request = request("echo $FROM_HOST").with_env("FROM_HOST", "request");
    let output = tool.call(request).await.expect("execute");
    assert_eq!(structured(&output)["stdout"], "host\n");
}

#[tokio::test]
async fn the_process_does_not_inherit_the_ambient_environment() {
    // The test process has an environment; the child must see none of it
    // unless the host or the request put it there (FR-TOOL-BASH-6).
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let tool = ShellTool::new();
    let output = tool
        .call(request("printf '[%s]' \"${HOME:-}\""))
        .await
        .expect("execute");
    assert_eq!(
        structured(&output)["stdout"],
        "[]",
        "the child saw the ambient HOME={}",
        home.to_string_lossy()
    );
}

#[tokio::test]
async fn a_request_may_add_a_variable_the_host_did_not_set() {
    let tool = ShellTool::new();
    let request = request("echo $FROM_REQUEST").with_env("FROM_REQUEST", "added");
    let output = tool.call(request).await.expect("execute");
    assert_eq!(structured(&output)["stdout"], "added\n");
}
