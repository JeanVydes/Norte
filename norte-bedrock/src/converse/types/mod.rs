//! The `Converse` shapes: what Norte writes, and what AWS sends back.
//!
//! The request side is split by what it carries (the body, the conversation,
//! the tools), the response side by what an event means (the envelope, the
//! blocks, the errors). Every type is `pub(crate)`: the adapter's public surface
//! is the adapter, and the wire's shapes stay its own.

pub(crate) mod events;
pub(crate) mod messages;
pub(crate) mod request;
pub(crate) mod response;
pub(crate) mod tools;
