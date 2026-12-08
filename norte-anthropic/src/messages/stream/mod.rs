//! The Anthropic `SSE` stream: a stateful decoder that turns vendor events into
//! core stream events.
//!
//! The entry point is [`map`]; [`decoder`] holds the state machine and the
//! per-event dispatch, split into the content-block lifecycle, the reasoning
//! blocks and the provider-executed tools. [`values`] maps the payloads that
//! need no state.

mod blocks;
mod decoder;
mod provider;
mod reasoning;
mod values;

pub(crate) use decoder::map;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use values::FuzzMessages;

#[cfg(test)]
#[path = "../../../tests/unit/messages/stream/tests/mod.rs"]
mod tests;
