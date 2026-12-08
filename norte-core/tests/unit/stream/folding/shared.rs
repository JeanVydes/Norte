//! The harness the folding cases share.

pub(super) use crate::domain::logprob::{LogprobValue, TokenLogprob};
pub(super) use crate::domain::media::{MediaKind, MediaMetadata, MediaSource, MimeType};
pub(super) use crate::domain::message::{FinishReason, MessageStatus, Usage};
pub(super) use crate::domain::part::{Citation, RefusalPart};
pub(super) use crate::error::{Error, Result};
pub(super) use crate::id::CallId;
pub(super) use crate::model::ModelRequest;
pub(super) use crate::model::StreamLimits;
pub(super) use crate::stream::collect;
pub(super) use crate::stream::{StreamAccumulator, StreamEvent};
pub(super) use crate::{Part, TextPart};
pub(super) use std::collections::BTreeMap;

pub(super) fn accumulator() -> StreamAccumulator {
    StreamAccumulator::new(StreamLimits::default())
}
