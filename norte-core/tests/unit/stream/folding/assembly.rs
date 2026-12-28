use super::shared::*;

#[test]
fn text_deltas_assemble_into_one_part() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextStart { index: 0 })
        .expect("start");
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "hel".to_owned(),
        })
        .expect("delta");
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "lo".to_owned(),
        })
        .expect("delta");
    let result = accumulator.finish().expect("finish");
    assert_eq!(result.parts.len(), 1);
    assert_eq!(result.parts[0], Part::Text(TextPart::new("hello")));
}

#[test]
fn refusal_deltas_assemble_into_one_part() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::RefusalDelta {
            index: 2,
            text: "I can".to_owned(),
        })
        .expect("delta");
    accumulator
        .apply(StreamEvent::RefusalDelta {
            index: 2,
            text: "not help".to_owned(),
        })
        .expect("delta");
    let result = accumulator.finish().expect("finish");
    assert_eq!(
        result.parts,
        vec![Part::Refusal(RefusalPart {
            text: "I cannot help".to_owned(),
        })]
    );
}

#[test]
fn citations_attach_to_the_text_part() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "rust".to_owned(),
        })
        .expect("delta");
    accumulator
        .apply(StreamEvent::Citation {
            index: 0,
            citation: Citation {
                source: crate::domain::part::CitationSource::Url("https://example.test".to_owned()),
                title: Some("Example".to_owned()),
            },
        })
        .expect("citation");
    let result = accumulator.finish().expect("finish");
    let Part::Text(text) = &result.parts[0] else {
        panic!("expected a text part");
    };
    assert_eq!(text.text, "rust");
    assert_eq!(text.citations.len(), 1);
    assert_eq!(text.citations[0].title.as_deref(), Some("Example"));
}

#[test]
fn tool_arguments_assemble_across_deltas() {
    let call_id = CallId::new();
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::ToolCallStart {
            index: 0,
            call_id,
            name: "read_file".to_owned(),
        })
        .expect("start");
    for chunk in ["{\"pa", "th\":", "\"/tmp/a\"}"] {
        accumulator
            .apply(StreamEvent::ToolCallDelta {
                index: 0,
                call_id,
                name: None,
                arguments: chunk.to_owned(),
            })
            .expect("delta");
    }
    let result = accumulator.finish().expect("finish");
    let call = result.parts[0].as_tool_call().expect("tool call");
    assert_eq!(call.name.as_str(), "read_file");
    assert_eq!(call.arguments, serde_json::json!({ "path": "/tmp/a" }));
}

#[test]
fn empty_tool_arguments_become_an_empty_object() {
    let call_id = CallId::new();
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::ToolCallStart {
            index: 0,
            call_id,
            name: "list".to_owned(),
        })
        .expect("start");
    let result = accumulator.finish().expect("finish");
    assert_eq!(
        result.parts[0].as_tool_call().expect("call").arguments,
        serde_json::json!({})
    );
}

#[test]
fn parts_are_returned_in_index_order() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 2,
            text: "second".to_owned(),
        })
        .expect("delta");
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 1,
            text: "first".to_owned(),
        })
        .expect("delta");
    let result = accumulator.finish().expect("finish");
    assert_eq!(
        result.parts,
        vec![Part::text("first"), Part::text("second")]
    );
}

#[test]
fn invalid_tool_call_done_preserves_partial_on_retry() {
    for (name, arguments) in [("echo", "{broken"), ("", "{}")] {
        let call_id = CallId::new();
        let mut accumulator = accumulator();
        accumulator
            .apply(StreamEvent::ToolCallStart {
                index: 0,
                call_id,
                name: name.to_owned(),
            })
            .expect("start");
        accumulator
            .apply(StreamEvent::ToolCallDelta {
                index: 0,
                call_id,
                name: None,
                arguments: arguments.to_owned(),
            })
            .expect("delta");
        let first = accumulator.apply(StreamEvent::ToolCallDone { index: 0 });
        assert!(matches!(first, Err(Error::Codec(_))));
        let retry = accumulator.apply(StreamEvent::ToolCallDone { index: 0 });
        assert!(matches!(retry, Err(Error::Codec(_))));
        assert!(matches!(accumulator.finish(), Err(Error::Codec(_))));
    }
}
