//! Identity preservation independent of the wire that produced the indices.
use super::{RankedDocument, RerankRequest};
use crate::{Error, Result};
use std::collections::BTreeSet;
/// Match original document identities in the provider-specified order.
///
/// # Errors
/// Refuses an incomplete, excess, invalid or ambiguous rank list.
pub fn correlate(
    rows: impl ExactSizeIterator<Item = (usize, f64)>,
    request: &RerankRequest,
) -> Result<Vec<RankedDocument>> {
    let expected = request
        .top_k
        .map_or(request.documents.len(), std::num::NonZeroUsize::get);
    if rows.len() != expected {
        return Err(Error::Codec(
            "incomplete or excess reranking results".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    rows.map(|(index, score)| {
        let doc = request
            .documents
            .get(index)
            .ok_or_else(|| Error::Codec("invalid ranked document index".into()))?;
        if !seen.insert(index) || !score.is_finite() {
            return Err(Error::Codec(
                "invalid ranked score or duplicate index".into(),
            ));
        }
        Ok(RankedDocument {
            index,
            id: doc.id.clone(),
            score,
        })
    })
    .collect()
}
