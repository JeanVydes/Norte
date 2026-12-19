use super::shared::*;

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
    capabilities: crate::capability::GenerationCapabilities,
    events: Vec<StreamEvent>,
}

#[async_trait::async_trait]
impl crate::model::Model for FixtureModel {
    fn reference(&self) -> &crate::id::ModelRef {
        &self.reference
    }

    fn capabilities(&self) -> &crate::capability::GenerationCapabilities {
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
        reference: crate::id::ModelRef::new(
            "test".parse().expect("provider"),
            "model".parse().expect("model"),
        ),
        capabilities: crate::capability::GenerationCapabilities::default(),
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
