//! Prove the Streamable HTTP transport against a real server.
//!
//! Start the reference server:
//!
//! ```sh
//! npx --yes @modelcontextprotocol/server-everything@2.4.1 streamableHttp
//! ```
//!
//! In a second terminal, run the tests:
//!
//! ```sh
//! cargo test -p norte-mcp --test http_probe -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::Duration;

use norte_core::ToolContext;
use norte_mcp::{ClientOptions, HttpTransport, McpClient};
use serde_json::json;

async fn connect() -> Result<Arc<McpClient>, Box<dyn std::error::Error>> {
    let transport = HttpTransport::new(
        "http://localhost:3001/mcp",
        Arc::new(norte_http::HttpClient::new()?),
    )?
    .with_timeout(Duration::from_secs(30));
    Ok(Arc::new(
        McpClient::connect(
            transport,
            ClientOptions::default().with_request_timeout(Duration::from_secs(30)),
        )
        .await?,
    ))
}

#[tokio::test]
#[ignore = "needs the reference server in streamableHttp mode"]
async fn a_real_http_server_handshakes_and_lists_its_tools()
-> Result<(), Box<dyn std::error::Error>> {
    let client = connect().await?;
    println!("PROBE server_info: {:?}", client.server_info());
    println!("PROBE protocol: {:?}", client.protocol_version());

    let definitions = client.list_tools().await?;
    println!("PROBE {} tools over HTTP", definitions.len());
    assert!(!definitions.is_empty(), "a real server exposes tools");
    Ok(())
}

#[tokio::test]
#[ignore = "needs the reference server in streamableHttp mode"]
async fn a_remote_tool_runs_over_http() -> Result<(), Box<dyn std::error::Error>> {
    let client = connect().await?;
    let tools = client.tools("everything").await?;
    let echo = tools
        .iter()
        .find(|tool| tool.name() == "mcp__everything__echo")
        .ok_or("the echo tool")?;
    let output = echo
        .execute(&ToolContext::new(), &json!({ "message": "over http" }))
        .await?;
    let text = output
        .parts
        .iter()
        .filter_map(norte_core::Part::as_text)
        .collect::<Vec<_>>()
        .join("\n");
    println!("PROBE echo returned: {text:?}");
    assert!(text.contains("over http"), "{text}");
    Ok(())
}
