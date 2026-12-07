use super::*;
use crate::domain::logprob::LogprobValue;
use crate::model::StreamLimits;

fn accumulator() -> StreamAccumulator {
    StreamAccumulator::new(StreamLimits::default())
}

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
fn media_deltas_assemble_into_one_typed_part() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::MediaStart {
            index: 0,
            kind: MediaKind::Image,
            mime: MimeType::new("image/png").expect("mime"),
            metadata: MediaMetadata {
                width: Some(1024),
                height: Some(768),
                ..MediaMetadata::default()
            },
        })
        .expect("start");
    accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![1, 2],
            last: false,
        })
        .expect("chunk");
    let completed = accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![3, 4],
            last: true,
        })
        .expect("chunk")
        .expect("completed part");
    let Part::Media(media) = completed else {
        panic!("expected a media part");
    };
    assert_eq!(media.kind, MediaKind::Image);
    assert_eq!(media.mime.as_str(), "image/png");
    assert_eq!(media.metadata.width, Some(1024));
    assert_eq!(media.metadata.height, Some(768));
    assert_eq!(media.source, MediaSource::Inline(vec![1, 2, 3, 4]));
    let result = accumulator.finish().expect("finish");
    assert_eq!(result.parts, vec![Part::Media(media)]);
    assert_eq!(result.finish_reason, None);
}

#[test]
fn media_metadata_settles_after_the_bytes_start() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::MediaStart {
            index: 0,
            kind: MediaKind::Audio,
            mime: MimeType::new("audio/pcm16").expect("mime"),
            metadata: MediaMetadata::default(),
        })
        .expect("start");
    accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![1, 2],
            last: false,
        })
        .expect("chunk");
    accumulator
        .apply(StreamEvent::MediaMetadata {
            index: 0,
            metadata: MediaMetadata {
                transcript: Some("hi".to_owned()),
                ..MediaMetadata::default()
            },
        })
        .expect("metadata");
    let completed = accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: Vec::new(),
            last: true,
        })
        .expect("chunk")
        .expect("completed part");
    let Part::Media(media) = completed else {
        panic!("expected a media part");
    };
    assert_eq!(media.metadata.transcript.as_deref(), Some("hi"));
    assert_eq!(media.source, MediaSource::Inline(vec![1, 2]));
}

#[test]
fn the_part_budget_is_enforced() {
    let mut accumulator = StreamAccumulator::new(StreamLimits {
        max_part_bytes: 3,
        ..StreamLimits::default()
    });
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "abc".to_owned(),
        })
        .expect("within budget");
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "d".to_owned(),
        })
        .expect_err("over budget");
    let message = accumulator.finish().expect("finish partial stream");
    assert_eq!(message.parts[0].as_text().expect("text"), "abc");
}

struct FixtureModel {
    reference: crate::id::ModelRef,
    capabilities: crate::capability::Capabilities,
    events: Vec<StreamEvent>,
}

#[async_trait::async_trait]
impl crate::model::Model for FixtureModel {
    fn reference(&self) -> &crate::id::ModelRef {
        &self.reference
    }

    fn capabilities(&self) -> &crate::capability::Capabilities {
        &self.capabilities
    }

    fn continuity(&self) -> &dyn crate::model::ContinuityAdapter {
        panic!("fixture emits no continuity fragments")
    }

    async fn stream(&self, _request: ModelRequest) -> Result<crate::model::ModelStream> {
        Ok(Box::pin(futures_util::stream::iter(
            self.events.clone().into_iter().map(Ok),
        )))
    }
}

#[tokio::test]
async fn collect_requires_finish_even_for_an_empty_stream() {
    let mut model = FixtureModel {
        reference: "test/model".parse().expect("model"),
        capabilities: crate::capability::Capabilities::default(),
        events: Vec::new(),
    };
    for events in [
        Vec::new(),
        vec![StreamEvent::TextDelta {
            index: 0,
            text: "partial".to_owned(),
        }],
        vec![StreamEvent::Part {
            index: 0,
            part: Part::text("complete part, incomplete stream"),
        }],
    ] {
        model.events = events;
        let error = collect(
            &model,
            ModelRequest::new(model.reference.clone(), Vec::new()),
        )
        .await
        .expect_err("EOF without Finish");
        assert!(matches!(error, Error::Codec(message) if message.contains("Finish")));
    }
    for (reason, status) in [
        (FinishReason::Stop, MessageStatus::Complete),
        (FinishReason::ToolCalls, MessageStatus::Complete),
        (FinishReason::Length, MessageStatus::Truncated),
        (FinishReason::Cancelled, MessageStatus::Interrupted),
    ] {
        model.events = vec![
            StreamEvent::Finish(reason.clone()),
            StreamEvent::Usage(Usage {
                output_tokens: Some(3),
                ..Usage::default()
            }),
        ];
        let message = collect(
            &model,
            ModelRequest::new(model.reference.clone(), Vec::new()),
        )
        .await
        .expect("explicit finish permits an empty response");
        let origin = message.origin.expect("origin");
        assert_eq!(origin.finish_reason, reason);
        assert_eq!(origin.status, status);
        assert_eq!(origin.usage.output_tokens, Some(3));
    }
}

#[test]
fn continuity_survives_before_and_after_part_completion() {
    use crate::domain::continuity::{ContinuityScope, ContinuityToken};

    let token = ContinuityToken::new(
        "test.wire".parse().expect("wire family"),
        ContinuityScope::Any,
        1,
        vec![1, 2],
    );
    for attach_before in [true, false] {
        let mut accumulator = accumulator();
        if attach_before {
            accumulator
                .attach_continuity(0, token.clone())
                .expect("within budget");
        }
        let completed = accumulator
            .apply(StreamEvent::Part {
                index: 0,
                part: Part::text("complete"),
            })
            .expect("part")
            .expect("completed part");
        if attach_before {
            assert_eq!(completed.continuity(), Some(&token));
        } else {
            accumulator
                .attach_continuity(0, token.clone())
                .expect("within budget");
        }
        assert_eq!(
            accumulator.finish().expect("finish").parts[0].continuity(),
            Some(&token)
        );
    }

    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::ToolCallStart {
            index: 0,
            call_id: CallId::new(),
            name: "list".to_owned(),
        })
        .expect("start");
    accumulator
        .apply(StreamEvent::ToolCallDone { index: 0 })
        .expect("done");
    accumulator
        .attach_continuity(0, token.clone())
        .expect("within budget");
    assert_eq!(
        accumulator.finish().expect("finish").parts[0].continuity(),
        Some(&token)
    );
}

#[test]
fn restarting_an_index_does_not_discard_partial_content() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "partial".to_owned(),
        })
        .expect("delta");
    assert!(matches!(
        accumulator.apply(StreamEvent::TextStart { index: 0 }),
        Err(Error::Codec(_))
    ));
    assert_eq!(
        accumulator.finish().expect("recover partial").parts,
        vec![Part::text("partial")]
    );
}

#[test]
fn closed_indices_cannot_be_reopened_by_deltas() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "partial".to_owned(),
        })
        .expect("delta");
    accumulator
        .apply(StreamEvent::Part {
            index: 0,
            part: Part::text("complete"),
        })
        .expect("part");
    for event in [
        StreamEvent::TextStart { index: 0 },
        StreamEvent::TextDelta {
            index: 0,
            text: "replacement".to_owned(),
        },
    ] {
        assert!(matches!(accumulator.apply(event), Err(Error::Codec(_))));
    }
    assert_eq!(
        accumulator.finish().expect("finish").parts,
        vec![Part::text("complete")]
    );
}

#[test]
fn tool_argument_parsing_agrees_at_done_and_finish() {
    for arguments in ["", " \n\t", "{\"path\":\"/tmp/a\"}", "{"] {
        let mut accumulator = accumulator();
        accumulator
            .apply(StreamEvent::ToolCallDelta {
                index: 0,
                call_id: CallId::new(),
                name: Some("read_file".to_owned()),
                arguments: arguments.to_owned(),
            })
            .expect("delta");
        let finished = accumulator.clone().finish();
        let closed = accumulator.apply(StreamEvent::ToolCallDone { index: 0 });
        match (finished, closed) {
            (Ok(finished), Ok(Some(closed))) => {
                assert_eq!(finished.parts, vec![closed]);
                assert_eq!(accumulator.finish().expect("finish").parts, finished.parts);
            }
            (Err(Error::Codec(finished)), Err(Error::Codec(closed))) => {
                assert_eq!(finished, closed);
            }
            other => panic!("parsing disagreed: {other:?}"),
        }
    }
}

#[test]
fn logprobs_do_not_reach_the_accumulator() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::TextStart { index: 0 })
        .expect("start");
    accumulator
        .apply(StreamEvent::Logprobs {
            index: 0,
            entries: vec![TokenLogprob {
                token: "rust".to_owned(),
                logprob: LogprobValue::new(-0.25),
                bytes: None,
                alternatives: Vec::new(),
                extension: BTreeMap::new(),
            }],
        })
        .expect("logprobs");
    accumulator
        .apply(StreamEvent::TextDelta {
            index: 0,
            text: "rust".to_owned(),
        })
        .expect("delta");
    let result = accumulator.finish().expect("finish");
    assert_eq!(
        result.parts,
        vec![Part::text("rust")],
        "probabilities are informational and leave no part behind"
    );
}
