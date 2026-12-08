//! The `count_tokens` body, which carries no generation parameters.

use super::shared::*;

#[test]
fn count_tokens_body_omits_generation_parameters() {
    let mut request =
        ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    request.params.temperature = Some(0.5);
    request.params.max_output_tokens = Some(64);
    let body = build_count(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["model"], "claude-sonnet-4");
    assert_eq!(body["system"][0]["text"], "rules");
    assert_eq!(body["messages"][0]["content"][0]["text"], "hi");
    assert!(body.get("max_tokens").is_none());
    assert!(body.get("stream").is_none());
    assert!(body.get("temperature").is_none());
}
