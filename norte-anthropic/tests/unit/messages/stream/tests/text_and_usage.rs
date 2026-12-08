use super::shared::*;

#[tokio::test]
async fn recorded_transcript_pins_the_critical_path() {
    let events = drain_fixture(include_str!(
        "../../../../../fixtures/anthropic.messages.json"
    ))
    .await;
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello, world");
    // Anthropic streams usage cumulatively: input/cache arrive on
    // `message_start`, output on `message_delta`. Fold the last Some per field.
    let mut input = None;
    let mut cache_read = None;
    let mut output = None;
    for event in &events {
        if let StreamEvent::Usage(usage) = event {
            input = usage.input_tokens.or(input);
            cache_read = usage.cache_read_tokens.or(cache_read);
            output = usage.output_tokens.or(output);
        }
    }
    assert_eq!(input, Some(14));
    assert_eq!(cache_read, Some(4));
    assert_eq!(output, Some(2));
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Stop))
    );
}

#[tokio::test]
async fn text_and_usage_decode_with_cumulative_accounting() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":4}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
        r#"{"type":"message_stop"}"#,
    ])
    .await;
    assert_eq!(events[1], StreamEvent::TextStart { index: 0 });
    assert_eq!(
        events[2],
        StreamEvent::TextDelta {
            index: 0,
            text: "Hel".to_owned()
        }
    );
    assert_eq!(
        events[3],
        StreamEvent::TextDelta {
            index: 0,
            text: "lo".to_owned()
        }
    );
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(14));
    assert_eq!(usage.cache_read_tokens, Some(4));
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Stop))
    );
}

#[tokio::test]
async fn a_renamed_usage_counter_is_claimed_under_its_neutral_name() {
    let aliases = [("promptTokenCount".to_owned(), "input_tokens".to_owned())]
        .into_iter()
        .collect();
    let quirks: norte_http::Quirks = [norte_http::Quirk::UsageFieldAliases { fields: aliases }]
        .into_iter()
        .collect();
    let mut stream = map(
        stream_of(&[
            r#"{"type":"message_start","message":{"usage":{"promptTokenCount":7}}}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        ]),
        continuity(),
        &quirks,
    );
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.expect("event"));
    }
    let usage = events
        .iter()
        .rev()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(7));
    assert!(!usage.vendor.contains_key("promptTokenCount"));
}

#[tokio::test]
async fn reports_the_model_from_the_messages_schema() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"model":"claude-revision","usage":{"input_tokens":1}}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        r#"{"type":"message_stop"}"#,
    ])
    .await;
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata { resolved_model: Some(model), .. }
            if model == "claude-revision"
    )));
}

#[tokio::test]
async fn thinking_tokens_are_reported_beside_output_tokens() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":10}}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5,"output_tokens_details":{"thinking_tokens":3}}}"#,
    ])
    .await;
    let usage = events
        .iter()
        .rev()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.output_tokens, Some(5));
    assert_eq!(usage.reasoning_tokens, Some(3));
    assert!(!usage.vendor.contains_key("output_tokens_details"));
}

#[tokio::test]
async fn usage_fields_the_vocabulary_does_not_name_survive_the_merge() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":4,"cache_creation_input_tokens":1,"cache_creation":{"ephemeral_5m_input_tokens":1,"ephemeral_1h_input_tokens":0},"service_tier":"standard"}}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2,"cost":0.00042}}"#,
    ])
    .await;
    let reported = events
        .iter()
        .rev()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(reported.input_tokens, Some(15));
    // The whole prompt: 10 uncached + 4 read + 1 written.
    assert_eq!(reported.output_tokens, Some(2));
    assert_eq!(reported.cache_read_tokens, Some(4));
    assert_eq!(reported.cache_write_tokens, Some(1));
    // The cache breakdown and the tier are not in the neutral vocabulary, and
    // a later payload adds a field instead of replacing the earlier ones.
    assert!(reported.vendor.contains_key("cache_creation"));
    assert_eq!(
        reported.vendor.get("service_tier").and_then(Value::as_str),
        Some("standard")
    );
    assert_eq!(
        reported.vendor.get("cost").and_then(Value::as_f64),
        Some(0.00042)
    );
    // A claimed counter is read out, never duplicated.
    assert!(!reported.vendor.contains_key("input_tokens"));
    assert!(!reported.vendor.contains_key("cache_read_input_tokens"));
    assert!(!reported.vendor.contains_key("cache_creation_input_tokens"));
}
