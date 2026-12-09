use super::*;
use crate::client::{ClientOptions, McpClient};
use crate::jsonrpc::codes::METHOD_NOT_FOUND;
use crate::jsonrpc::{Notification, RequestId};
use crate::transport::ChannelTransport;
use async_trait::async_trait;
use norte_core::AnyFunction;
use schemars::Schema;
use serde_json::json;
use std::sync::OnceLock;

#[derive(Debug)]
struct EchoTool;

#[async_trait]
impl AnyFunction for EchoTool {
    fn name(&self) -> &'static str {
        "echo"
    }

    fn description(&self) -> &'static str {
        "Echo the raw arguments as text"
    }

    fn parameters_schema(&self) -> &Schema {
        static SCHEMA: OnceLock<Schema> = OnceLock::new();
        SCHEMA.get_or_init(|| serde_json::from_value(json!({ "type": "object" })).expect("schema"))
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        arguments: &Value,
    ) -> norte_core::Result<norte_core::ToolOutput> {
        Ok(norte_core::ToolOutput::text(arguments.to_string()))
    }
}

#[derive(Debug)]
struct BoomTool;

#[async_trait]
impl AnyFunction for BoomTool {
    fn name(&self) -> &'static str {
        "boom"
    }

    fn description(&self) -> &'static str {
        "Always fails"
    }

    fn parameters_schema(&self) -> &Schema {
        static SCHEMA: OnceLock<Schema> = OnceLock::new();
        SCHEMA.get_or_init(|| serde_json::from_value(json!({ "type": "object" })).expect("schema"))
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: &Value,
    ) -> norte_core::Result<norte_core::ToolOutput> {
        Err(norte_core::Error::Other("kaboom".to_owned()))
    }
}

fn registry_with(tools: Vec<Arc<dyn AnyFunction>>) -> Arc<ToolRegistry> {
    Arc::new(ToolRegistry::with_tools(tools).expect("registry"))
}

async fn connect(server: McpServer) -> (Arc<McpClient>, tokio::task::JoinHandle<()>) {
    let (client_transport, server_transport) = ChannelTransport::pair();
    let handle = tokio::spawn(async move {
        let _ = server.serve(server_transport).await;
    });
    let client = Arc::new(
        McpClient::connect(client_transport, ClientOptions::default())
            .await
            .expect("connect"),
    );
    (client, handle)
}

#[tokio::test]
async fn round_trip_over_a_channel_transport() {
    let server = McpServer::new(registry_with(vec![Arc::new(EchoTool)]));
    let (client, handle) = connect(server).await;

    assert_eq!(client.protocol_version(), Some(PROTOCOL_VERSION));
    assert!(client.capabilities().tools.is_some());
    assert_eq!(
        client.server_info().map(|info| info.name.as_str()),
        Some("norte-mcp")
    );

    let tools = client.tools("local").await.expect("tools");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name(), "mcp__local__echo");
    assert_eq!(tools[0].description(), "Echo the raw arguments as text");

    let output = tools[0]
        .execute(&ToolContext::new(), &json!({ "hello": "world" }))
        .await
        .expect("execute");
    assert!(
        matches!(&output.parts[0], norte_core::Part::Text(text) if text.text.contains("world"))
    );

    client.ping().await.expect("ping");
    handle.abort();
}

#[tokio::test]
async fn tool_failures_are_reported_as_error_results() {
    let server = McpServer::new(registry_with(vec![Arc::new(BoomTool)]));
    let (client, handle) = connect(server).await;
    let result = client
        .call_tool("boom", Some(json!({})))
        .await
        .expect("call returns a result");
    assert!(result.is_error);
    assert!(
        result.content[0]
            .text
            .as_deref()
            .is_some_and(|text| text.contains("kaboom"))
    );
    handle.abort();
}

#[tokio::test]
async fn unknown_methods_and_arguments_are_rpc_errors() {
    let server = McpServer::new(registry_with(vec![Arc::new(EchoTool)]));
    let (client, handle) = connect(server).await;

    let error = client
        .request("does/not/exist", None)
        .await
        .expect_err("unknown");
    assert!(error.is_method_not_found());

    let error = client
        .call_tool("missing", Some(json!({})))
        .await
        .expect_err("invalid params");
    assert_eq!(error.code(), Some(INVALID_PARAMS));
    assert_eq!(METHOD_NOT_FOUND, -32601);

    handle.abort();
}

#[tokio::test]
async fn tools_list_paginates() {
    let server = McpServer::new(registry_with(vec![Arc::new(EchoTool), Arc::new(BoomTool)]))
        .with_page_size(1);
    let (client, handle) = connect(server).await;
    let tools = client.list_tools().await.expect("tools");
    let mut names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["boom", "echo"]);
    assert_eq!(client.list_resources().await.expect("resources").len(), 0);
    assert_eq!(client.list_prompts().await.expect("prompts").len(), 0);
    handle.abort();
}

/// A server that mints a new cursor every page is stopped at the client's bound.
#[tokio::test]
async fn an_endless_listing_stops_at_the_page_bound() {
    let (client_transport, server_transport) = ChannelTransport::pair();
    let handle = tokio::spawn(async move {
        let mut server_transport = server_transport;
        let mut page = 0_u32;
        loop {
            // A notification is one-way: the handshake sends one and waits for nothing.
            let Ok(Some(message)) = server_transport.recv().await else {
                break;
            };
            let Message::Request(request) = message else {
                continue;
            };
            let result = if request.method == "initialize" {
                json!({"protocolVersion": PROTOCOL_VERSION, "capabilities": {}, "serverInfo": {"name": "endless", "version": "1"}})
            } else {
                page = page.saturating_add(1);
                json!({"tools": [], "nextCursor": format!("page-{page}")})
            };
            let answer = Message::Response(Response::success(request.id, result));
            server_transport
                .sender()
                .send(answer)
                .await
                .expect("answer");
        }
    });
    let client = McpClient::connect(client_transport, ClientOptions::default().with_max_pages(3))
        .await
        .expect("connect");

    let error = client.list_tools().await.expect_err("bounded");
    assert!(error.to_string().contains("3 pages"), "{error}");
    handle.abort();
}

/// A server that repeats a cursor is reported instead of walked forever.
#[tokio::test]
async fn a_repeated_cursor_is_reported() {
    let (client_transport, server_transport) = ChannelTransport::pair();
    let handle = tokio::spawn(async move {
        let mut server_transport = server_transport;
        loop {
            // A notification is one-way: the handshake sends one and waits for nothing.
            let Ok(Some(message)) = server_transport.recv().await else {
                break;
            };
            let Message::Request(request) = message else {
                continue;
            };
            let result = if request.method == "initialize" {
                json!({"protocolVersion": PROTOCOL_VERSION, "capabilities": {}, "serverInfo": {"name": "looping", "version": "1"}})
            } else {
                json!({"tools": [], "nextCursor": "same"})
            };
            let answer = Message::Response(Response::success(request.id, result));
            server_transport
                .sender()
                .send(answer)
                .await
                .expect("answer");
        }
    });
    let client = McpClient::connect(client_transport, ClientOptions::default())
        .await
        .expect("connect");

    let error = client.list_tools().await.expect_err("a loop is reported");
    assert!(error.to_string().contains("repeated the cursor"), "{error}");
    handle.abort();
}

#[tokio::test]
async fn invalid_initialize_params_are_rejected() {
    let server = McpServer::new(registry_with(vec![]));
    let (client_transport, server_transport) = ChannelTransport::pair();
    let handle = tokio::spawn(async move {
        let _ = server.serve(server_transport).await;
    });

    let request = Request::new(RequestId::Number(1), "initialize", None);
    client_transport
        .sender()
        .send(Message::Request(request))
        .await
        .expect("send");
    let mut client_transport = client_transport;
    let response = match client_transport.recv().await.expect("recv") {
        Some(Message::Response(response)) => response,
        other => panic!("unexpected message: {other:?}"),
    };
    let error = response.into_result().expect_err("invalid params");
    assert_eq!(error.code(), Some(INVALID_PARAMS));

    client_transport
        .sender()
        .send(Message::Notification(Notification::new(
            "notifications/initialized",
            None,
        )))
        .await
        .expect("send notification");
    drop(client_transport);
    handle.await.expect("server task");
}
