use std::collections::VecDeque;

use futures_util::{StreamExt, stream};
use norte_core::{Error, ModelStream, ProviderError, ProviderErrorKind, Result, StreamEvent};

use crate::{Ending, WireEvent};

/// Decodes framed wire events in order, preserving events after `Finish` such as usage.
///
/// The framing is the caller's ([`WireEvent`]): `SSE` today, a binary or
/// line-delimited stream tomorrow, and this pipeline is the same for all of
/// them because it only reads the document and the transport metadata.
///
/// EOF without a decoded [`StreamEvent::Finish`] yields one
/// [`ProviderErrorKind::Decode`] error, unless the wire's [`Ending`] accepts end
/// of input. The first transport or decoding error is emitted unchanged and
/// terminates the stream, immediately dropping its source. Completion is
/// determined by decoded events, not a wire-specific sentinel.
pub fn decode_model_stream<Event>(
    events: impl futures_core::Stream<Item = Result<Event>> + Send + 'static,
    ending: Ending,
    decode: impl FnMut(&Event) -> Result<Vec<StreamEvent>> + Send + 'static,
) -> ModelStream
where
    Event: WireEvent + 'static,
{
    let state = (
        Some(Box::pin(events)),
        decode,
        VecDeque::new(),
        false,
        ending,
    );
    Box::pin(stream::unfold(state, |mut state| async move {
        let (source, decode, pending, saw_finish, ending) = &mut state;
        loop {
            if let Some(event) = pending.pop_front() {
                return Some((Ok(event), state));
            }

            let events = source.as_mut()?;
            let result = match events.next().await {
                Some(Ok(event)) => {
                    let response_status = event.response_status();
                    let transport_retries = event.transport_retries();
                    let has_transport_metadata =
                        response_status.is_some() || transport_retries.is_some();
                    if has_transport_metadata {
                        pending.push_back(StreamEvent::ResponseMetadata {
                            http_status: response_status,
                            retry_count: transport_retries,
                            resolved_model: None,
                            provider_request_id: event.request_id().map(ToOwned::to_owned),
                            provider_response_id: None,
                            provider_conversation_id: None,
                        });
                    }
                    if has_transport_metadata && event.is_empty() {
                        Ok(Vec::new())
                    } else {
                        decode(&event).map_err(|error| {
                            response_error(error, response_status, transport_retries)
                        })
                    }
                }
                Some(Err(error)) => Err(error),
                None => {
                    *source = None;
                    if *saw_finish || *ending == Ending::Eof {
                        return None;
                    }
                    Err(Error::provider(ProviderError::new(
                        ProviderErrorKind::Decode,
                        "Model stream ended before a Finish event (unexpected EOF)",
                    )))
                }
            };
            match result {
                Ok(events) => {
                    *saw_finish |= events
                        .iter()
                        .any(|event| matches!(event, StreamEvent::Finish(_)));
                    pending.extend(events);
                }
                Err(error) => {
                    *source = None;
                    pending.clear();
                    return Some((Err(error), state));
                }
            }
        }
    }))
}

fn response_error(error: Error, status: Option<u16>, retries: Option<u32>) -> Error {
    match error {
        Error::Provider(provider) => {
            let provider = match status {
                Some(status) => provider.with_status(status),
                None => *provider,
            };
            Error::Provider(Box::new(match retries {
                Some(retries) => provider.with_transport_retries(retries),
                None => provider,
            }))
        }
        other => other,
    }
}

#[cfg(test)]
#[path = "../tests/unit/model_stream_tests.rs"]
mod tests;
