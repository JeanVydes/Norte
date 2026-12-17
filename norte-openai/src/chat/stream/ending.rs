//! A Chat choice's reason and the end of its wire stream are distinct facts.
use futures_util::{StreamExt, stream};
use norte_core::{Error, FinishReason, Result, StreamEvent};
use norte_http::{SseStream, StreamTermination};

pub(super) const DONE: &str = "[DONE]";

#[derive(Clone, Debug)]
pub(super) enum Completion {
    Native,
    AwaitSentinel(Option<FinishReason>),
}

impl Completion {
    pub(super) fn new(termination: Option<StreamTermination>) -> Self {
        match termination {
            Some(StreamTermination::SentinelRequired) => Self::AwaitSentinel(None),
            _ => Self::Native,
        }
    }

    /// The sentinel, not a subsequent TCP EOF, is the end of this profile's input.
    pub(super) fn input(&self, source: SseStream) -> SseStream {
        if matches!(self, Self::Native) {
            return source;
        }
        Box::pin(stream::unfold(Some(source), |source| async {
            let mut source = source?;
            let next = source.next().await?;
            let ended = matches!(&next, Ok(event) if event.data == DONE);
            Some((next, (!ended).then_some(source)))
        }))
    }

    /// Only envelope metadata and usage may follow the completed choice before the sentinel.
    pub(super) fn check_choice(&self) -> Result<()> {
        match self {
            Self::AwaitSentinel(Some(_)) => {
                Err(Error::Codec("Chat choice after its finish reason".into()))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn reason(&mut self, reason: FinishReason, events: &mut Vec<StreamEvent>) {
        match self {
            Self::Native => events.push(StreamEvent::Finish(reason)),
            Self::AwaitSentinel(slot) => *slot = Some(reason),
        }
    }

    pub(super) fn marker(&mut self, events: &mut Vec<StreamEvent>) {
        if let Self::AwaitSentinel(slot) = self {
            events.extend(slot.take().map(StreamEvent::Finish));
        }
    }
}
