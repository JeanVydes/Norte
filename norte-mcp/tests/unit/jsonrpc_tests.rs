use super::*;
use serde_json::json;

#[test]
fn requests_round_trip() {
    let request = Request::new(RequestId::Number(1), "tools/list", None);
    let encoded = serde_json::to_value(&request).expect("encode");
    assert_eq!(encoded["jsonrpc"], "2.0");
    assert_eq!(encoded["method"], "tools/list");
    assert!(encoded.get("params").is_none());

    let decoded: Message = serde_json::from_value(encoded).expect("decode");
    assert_eq!(decoded, Message::Request(request));
}

#[test]
fn notifications_have_no_id() {
    let decoded =
        Message::from_value(json!({ "jsonrpc": "2.0", "method": "ping" })).expect("notification");
    assert!(matches!(decoded, Message::Notification(_)));
    assert!(decoded.id().is_none());
}

#[test]
fn responses_carry_results_or_errors() {
    let ok = Message::from_value(json!({ "jsonrpc": "2.0", "id": 7, "result": { "x": 1 } }))
        .expect("response");
    match ok {
        Message::Response(response) => {
            assert_eq!(response.into_result().expect("result"), json!({ "x": 1 }));
        }
        other => panic!("unexpected message: {other:?}"),
    }

    let failure = Response::error(RequestId::Number(7), RpcError::new(-32601, "nope", None));
    let error = failure.into_result().expect_err("error");
    assert_eq!(error.code(), Some(-32601));
}

#[test]
fn an_idless_error_answer_is_rejected() {
    let error =
        Message::from_value(json!({ "jsonrpc": "2.0", "error": { "code": 1, "message": "x" } }))
            .expect_err("rejected");
    assert!(matches!(error, McpError::Protocol(_)));
}

#[test]
fn null_id_is_a_notification() {
    let decoded = Message::from_value(json!({ "jsonrpc": "2.0", "id": null, "method": "x" }))
        .expect("notification");
    assert!(matches!(decoded, Message::Notification(_)));
}

#[test]
fn string_ids_are_supported() {
    let decoded = Message::from_value(json!({ "jsonrpc": "2.0", "id": "abc", "method": "x" }))
        .expect("request");
    assert_eq!(decoded.id(), Some(&RequestId::String("abc".to_owned())));
}
