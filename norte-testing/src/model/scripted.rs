//! A model that answers from a script: each call pops one queued turn and
//! records the request it received.
//!
//! It is the deterministic model the engine's tests drive: no network, no
//! vendor, and every request readable afterwards.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use norte_core::{
    ContinuityAdapter, FinishReason, GenerationCapabilities, Model, ModelRef, ModelRequest,
    ModelStream, Result, StreamEvent,
};
use serde_json::Value;

use super::{OpaqueContinuity, guard, text_capabilities};

/// A deterministic [`Model`]: each call pops one scripted turn and records the
/// request it received.
pub struct ScriptedModel {
    reference: ModelRef,
    capabilities: GenerationCapabilities,
    turns: Mutex<VecDeque<(Vec<StreamEvent>, Duration)>>,
    requests: Mutex<Vec<ModelRequest>>,
    continuity: Arc<dyn ContinuityAdapter>,
}

impl ScriptedModel {
    /// A model for `reference` with text capabilities and no queued turns.
    #[must_use]
    pub fn new(reference: ModelRef) -> Self {
        Self {
            reference,
            capabilities: text_capabilities(),
            turns: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
            continuity: Arc::new(OpaqueContinuity),
        }
    }

    /// Replaces the continuity adapter, so scenarios that depend on vendor token
    /// semantics can drive the engine (e.g. [`StrictContinuity`](super::StrictContinuity)).
    #[must_use]
    pub fn with_continuity(mut self, continuity: Arc<dyn ContinuityAdapter>) -> Self {
        self.continuity = continuity;
        self
    }

    /// Declares different capabilities.
    #[must_use]
    pub fn with_capabilities(mut self, capabilities: GenerationCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Queues one raw turn.
    #[must_use]
    pub fn turn(self, events: Vec<StreamEvent>) -> Self {
        self.turn_delayed(events, Duration::ZERO)
    }

    /// Queues one raw turn, pausing `delay` before every event so cancellation
    /// and back-pressure are observable.
    #[must_use]
    pub fn turn_delayed(self, events: Vec<StreamEvent>, delay: Duration) -> Self {
        guard(&self.turns).push_back((events, delay));
        self
    }

    /// Queues a plain text turn that ends with [`FinishReason::Stop`].
    #[must_use]
    pub fn turn_text(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.turn(vec![
            StreamEvent::TextDelta { index: 0, text },
            StreamEvent::Finish(FinishReason::Stop),
        ])
    }

    /// Queues a turn that emits one tool call and finishes with
    /// [`FinishReason::ToolCalls`].
    #[must_use]
    pub fn turn_tool_call(
        self,
        call_id: norte_core::CallId,
        name: impl Into<String>,
        arguments: &Value,
    ) -> Self {
        let name = name.into();
        self.turn(vec![
            StreamEvent::ToolCallStart {
                index: 0,
                call_id,
                name,
            },
            StreamEvent::ToolCallDelta {
                index: 0,
                call_id,
                name: None,
                arguments: arguments.to_string(),
            },
            StreamEvent::Finish(FinishReason::ToolCalls),
        ])
    }

    /// Queues a stream of text deltas split from `text`, so streaming is
    /// observable across several chunks.
    #[must_use]
    pub fn turn_deltas(self, parts: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut events = Vec::new();
        for (index, part) in parts.into_iter().enumerate() {
            if index == 0 {
                events.push(StreamEvent::TextStart { index: 0 });
            }
            events.push(StreamEvent::TextDelta {
                index: 0,
                text: part.into(),
            });
        }
        events.push(StreamEvent::Finish(FinishReason::Stop));
        self.turn(events)
    }

    /// The requests received so far, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<ModelRequest> {
        guard(&self.requests).clone()
    }

    /// How many requests have been received.
    #[must_use]
    pub fn request_count(&self) -> usize {
        guard(&self.requests).len()
    }

    /// How many scripted turns are still queued.
    #[must_use]
    pub fn remaining_turns(&self) -> usize {
        guard(&self.turns).len()
    }
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    fn reference(&self) -> &ModelRef {
        &self.reference
    }

    fn capabilities(&self) -> &GenerationCapabilities {
        &self.capabilities
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        self.continuity.as_ref()
    }

    async fn stream(&self, request: ModelRequest) -> Result<ModelStream> {
        guard(&self.requests).push(request);
        let (events, delay) = guard(&self.turns)
            .pop_front()
            .unwrap_or_else(|| (Vec::new(), Duration::ZERO));
        let stream = futures_util::stream::iter(events).then(move |event| async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            Ok(event)
        });
        Ok(Box::pin(stream))
    }
}

impl std::fmt::Debug for ScriptedModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptedModel")
            .field("reference", &self.reference)
            .field("remaining_turns", &self.remaining_turns())
            .finish_non_exhaustive()
    }
}
