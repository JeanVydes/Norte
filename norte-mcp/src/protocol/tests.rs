use super::*;
use serde_json::json;

#[test]
fn initialize_uses_camel_case_on_the_wire() {
    let params = InitializeParams {
        protocol_version: PROTOCOL_VERSION.to_owned(),
        capabilities: ClientCapabilities::default(),
        client_info: Implementation::new("c", "1"),
    };
    let value = serde_json::to_value(&params).expect("encode");
    assert_eq!(value["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(value["clientInfo"]["name"], "c");
    assert!(value["capabilities"].is_object());
}

#[test]
fn initialize_result_decodes_and_keeps_unknown_fields() {
    let value = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": { "tools": { "listChanged": true }, "vendor": { "x": 1 } },
        "serverInfo": { "name": "s", "version": "2" },
        "instructions": "be nice",
        "future": true
    });
    let result: InitializeResult = serde_json::from_value(value).expect("decode");
    assert_eq!(result.server_info.name, "s");
    assert_eq!(
        result
            .capabilities
            .tools
            .as_ref()
            .map(|tools| tools.list_changed),
        Some(true)
    );
    assert_eq!(result.instructions.as_deref(), Some("be nice"));
    assert_eq!(result.extra.get("future"), Some(&json!(true)));
    assert!(result.capabilities.extra.contains_key("vendor"));
}

#[test]
fn content_blocks_round_trip_and_capture_unknown_kinds() {
    let text = ContentBlock::text("hello");
    assert_eq!(
        serde_json::to_value(&text).expect("encode"),
        json!({ "type": "text", "text": "hello" })
    );

    let image = ContentBlock::image("AAAA", "image/png");
    assert_eq!(
        serde_json::to_value(&image).expect("encode"),
        json!({ "type": "image", "data": "AAAA", "mimeType": "image/png" })
    );

    let unknown = json!({ "type": "video", "url": "https://x", "extra": 1 });
    let block: ContentBlock = serde_json::from_value(unknown.clone()).expect("decode");
    assert_eq!(block.kind, ContentKind::Other("video".to_owned()));
    assert_eq!(serde_json::to_value(&block).expect("encode"), unknown);
}

#[test]
fn call_tool_result_serializes_its_flags() {
    let result = CallToolResult::new(vec![ContentBlock::text("ok")]);
    let value = serde_json::to_value(&result).expect("encode");
    assert_eq!(value["isError"], false);
    assert!(value.get("structuredContent").is_none());
    let decoded: CallToolResult = serde_json::from_value(value).expect("decode");
    assert!(!decoded.is_error);
}

#[test]
fn resource_contents_support_text_and_blob() {
    let text = serde_json::to_value(ResourceContents::text("file://a", "body")).expect("encode");
    assert_eq!(text["uri"], "file://a");
    assert_eq!(text["text"], "body");

    let blob = serde_json::to_value(ResourceContents::blob("file://b", "image/png", "BBBB"))
        .expect("encode");
    assert_eq!(blob["blob"], "BBBB");
    assert!(blob.get("text").is_none());
}
