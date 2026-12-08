//! Tests for the moderation labels a candidate carries.

use super::super::*;
use super::fixtures::*;
use serde_json::json;

#[tokio::test]
async fn safety_ratings_are_surfaced_verbatim() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"hi"}]},"safetyRatings":[{"category":"HARM_CATEGORY_HATE_SPEECH","probability":"NEGLIGIBLE","probabilityScore":0.1,"blocked":false}]}]}"#,
    ])
    .await;
    let StreamEvent::SafetyRatings { ratings } = &events[1] else {
        panic!("expected safety ratings, got {events:?}");
    };
    assert_eq!(ratings[0].category, "HARM_CATEGORY_HATE_SPEECH");
    assert_eq!(ratings[0].probability.as_deref(), Some("NEGLIGIBLE"));
    assert!(!ratings[0].blocked);
    assert_eq!(ratings[0].extension["probabilityScore"], json!(0.1));
}
