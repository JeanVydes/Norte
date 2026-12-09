//! The MCP SSE reader, against a real HTTP socket: a character split between
//! chunks is not corrupted, and an event that never ends is refused.

use std::sync::Arc;

use norte_mcp::http::HttpTransport as McpHttpTransport;
use norte_mcp::jsonrpc::{Message, Request, RequestId};
use norte_mcp::transport::Transport;
use norte_testing::files_server::{Answer, Server};

/// One JSON-RPC response event, as the server writes it.
fn event(id: u64, text: &str) -> String {
    format!(
        "id: evt-{id}\ndata: {{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"text\":\"{text}\"}}}}\n\n"
    )
}

/// A UTF-8 character split across two HTTP chunks is decoded whole.
///
/// Decoding each chunk on its own with `from_utf8_lossy` turned the two halves
/// of `é` into two replacement characters.
#[tokio::test]
async fn a_character_split_between_chunks_is_not_corrupted() {
    let message = event(1, "café");
    // The character is two bytes, so the split goes inside it: the first chunk
    // ends mid-character, which is the case the reader must survive.
    let split = message.find('é').expect("the character") + 1;
    let server = Server::start(vec![Answer {
        status: "200 OK",
        headers: vec![("content-type".to_owned(), "text/event-stream".to_owned())],
        body: message.clone().into_bytes(),
        split_at: Some(split),
    }]);
    let mut transport = McpHttpTransport::new(
        server.base,
        Arc::new(norte_http::HttpClient::new().expect("client")),
    )
    .expect("transport");

    transport
        .sender()
        .send(Message::Request(Request::new(
            RequestId::Number(1),
            "probe",
            None,
        )))
        .await
        .expect("the stream is read to its end");
    let received = transport.recv().await.expect("recv").expect("one message");
    let Message::Response(response) = received else {
        panic!("expected a response");
    };
    let result = response.result.expect("a result").to_string();
    assert!(result.contains("café"), "{result}");
}

/// An event that never ends is refused at the shared decoder's bound instead
/// of growing without end.
#[tokio::test]
async fn an_endless_event_is_refused_at_the_bound() {
    // The shared decoder bounds one frame at 8 MiB; this is comfortably past it.
    let server = Server::start(vec![Answer {
        status: "200 OK",
        headers: vec![("content-type".to_owned(), "text/event-stream".to_owned())],
        body: vec![b'a'; 9 * 1024 * 1024],
        split_at: None,
    }]);
    let transport = McpHttpTransport::new(
        server.base,
        Arc::new(norte_http::HttpClient::new().expect("client")),
    )
    .expect("transport");

    let error = transport
        .sender()
        .send(Message::Request(Request::new(
            RequestId::Number(1),
            "probe",
            None,
        )))
        .await
        .expect_err("an event with no end is refused");
    assert!(error.to_string().contains("SSE event"), "{error}");
}
