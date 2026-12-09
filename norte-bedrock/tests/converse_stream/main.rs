//! The adapter end to end: a recorded AWS `EventStream` becomes neutral
//! events, and the continuity they carry comes back in the next request.
//!
//! The frames are binary fixtures generated from the Smithy specification, not
//! by this workspace's encoder: a fixture built by the decoder's own writer
//! could share its bugs and still pass. The payloads are `ConverseStream`
//! documents as AWS sends them, and the assertions are on the neutral events a
//! host reads.

mod shared;

mod budget;
mod continuity;
mod errors;
mod invariants;
mod request_fields;
mod text;
mod tools;
