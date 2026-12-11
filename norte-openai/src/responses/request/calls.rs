//! The vendor id of each tool call, recovered from its continuity token.
//!
//! Two things of a call do not survive in the neutral model: the id the vendor
//! assigned it, and the item id that groups its call and its output. Both live
//! in the opaque token the stream attached, so the index decodes them once per
//! request and every place that writes a call reads it from here.

use std::collections::BTreeMap;

use norte_core::{CallId, Message, Part};

use crate::continuity::OpenAiContinuity;

/// What a call's token carried.
#[derive(Clone, Debug)]
pub struct CallMeta {
    /// The vendor's id for the call.
    pub vendor: String,
    /// The vendor's id for the item, when it assigned one.
    pub item: Option<String>,
}

/// The decoded metadata of each call, by the neutral id of the call.
pub type CallIndex = BTreeMap<CallId, CallMeta>;

/// Reads every call in `messages` and keeps what its token carried.
///
/// A call without a token, or whose token does not decode, is absent from the
/// index: it keeps its neutral id as the vendor one.
pub(super) fn index_messages<'a>(
    continuity: &OpenAiContinuity,
    messages: impl IntoIterator<Item = &'a Message>,
) -> CallIndex {
    let mut index = CallIndex::new();
    for message in messages {
        for part in &message.parts {
            let Part::ToolCall(call) = part else {
                continue;
            };
            let Some(token) = &call.continuity else {
                continue;
            };
            let Ok(value) = continuity.decode(token) else {
                continue;
            };
            let Some(vendor) = norte_core::wire::opt_str(&value, "call_id") else {
                continue;
            };
            index.insert(
                call.call_id,
                CallMeta {
                    vendor: vendor.to_owned(),
                    item: norte_core::wire::opt_str(&value, "id").map(ToOwned::to_owned),
                },
            );
        }
    }
    index
}

/// The id the vendor knows `id` by.
pub fn vendor_call(index: &CallIndex, id: CallId) -> String {
    index
        .get(&id)
        .map_or_else(|| id.to_string(), |meta| meta.vendor.clone())
}
