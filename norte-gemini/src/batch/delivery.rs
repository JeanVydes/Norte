//! Native inline arrays are bounded HTTP documents, not file downloads.
//! Admit raw row slices under the caller's limits; decode native output on demand.
use super::{GeminiBatch, dto::Row};
use crate::generate::output::Generated;
use futures_util::stream;
use norte_core::{
    Error, Result,
    batch::{BatchDelivery, BatchResults, ItemId, ItemResult, ResultLimits, ResultStream},
    operation::JobRef,
};
use serde::{
    Deserializer as _,
    de::{SeqAccess, Visitor},
};
use serde_json::value::RawValue;
use std::collections::BTreeSet;

#[async_trait::async_trait]
impl BatchResults for GeminiBatch {
    type Source = JobRef;
    type Output = norte_core::Message;

    async fn open_results(
        &self,
        job: JobRef,
        limits: ResultLimits,
    ) -> Result<BatchDelivery<norte_core::Message>> {
        let model = self.model.clone();
        Ok(self
            .native_results(&job, limits)
            .await?
            .try_map(move |generated| model.completed_message(generated)))
    }
}

impl GeminiBatch {
    /// Open typed native results, including multiple candidates, response-wide usage
    /// and wire-only metadata. No normalization or implicit file download occurs.
    ///
    /// # Errors
    /// See the job scope, HTTP and record limits of the portable results reader.
    pub async fn native_results(
        &self,
        job: &JobRef,
        limits: ResultLimits,
    ) -> Result<BatchDelivery<Generated>> {
        let mut op = self.operation(job).await?;
        if let Some(dest) = &mut op.response {
            if dest.responses_file.is_some() && dest.inlined_responses.is_some() {
                return Err(Error::Codec(
                    "ambiguous Gemini batch output destination".into(),
                ));
            }
            if let Some(items) = dest.inlined_responses.take() {
                if op.error.is_some() {
                    return Err(Error::Codec(
                        "Gemini returned both batch output and failure".into(),
                    ));
                }
                return inline_stream(&items.inlined_responses, limits).map(BatchDelivery::Items);
            }
        }
        self.job(&op).map(Box::new).map(BatchDelivery::Snapshot)
    }
}

fn inline_stream(raw: &RawValue, limits: ResultLimits) -> Result<ResultStream<Generated>> {
    let mut problem = None;
    let rows = serde_json::Deserializer::from_str(raw.get()).deserialize_seq(Rows {
        limits,
        problem: &mut problem,
    });
    if let Some(error) = problem {
        return Err(error);
    }
    let rows = rows?;
    Ok(Box::pin(stream::try_unfold(
        (rows.into_iter(), BTreeSet::new()),
        |(mut rows, mut seen)| async move {
            let Some(raw) = rows.next() else {
                return Ok(None);
            };
            let row: Row = serde_json::from_str(raw.get())?;
            let id = ItemId::new(row.metadata.key)?;
            if !seen.insert(id.clone()) {
                return Err(Error::Codec("duplicate batch result id".into()));
            }
            let item = ItemResult {
                id,
                outcome: row.outcome.decode()?,
            };
            Ok(Some((item, (rows, seen))))
        },
    )))
}

struct Rows<'a> {
    limits: ResultLimits,
    // Preserve a native limit error across the Serde visitor error boundary.
    problem: &'a mut Option<Error>,
}
impl<'de> Visitor<'de> for Rows<'_> {
    type Value = Vec<Box<RawValue>>;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an array of Gemini batch responses")
    }
    fn visit_seq<A: SeqAccess<'de>>(
        self,
        mut input: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut rows = Vec::new();
        while let Some(row) = input.next_element::<&'de RawValue>()? {
            let limit = if rows.len() >= self.limits.records {
                Some(("batch result records", self.limits.records))
            } else if row.get().len() > self.limits.line_bytes {
                Some(("batch result line", self.limits.line_bytes))
            } else {
                None
            };
            if let Some((what, limit)) = limit {
                *self.problem = Some(Error::LimitExceeded {
                    what: what.into(),
                    limit,
                });
                return Err(serde::de::Error::custom(what));
            }
            rows.push(row.to_owned());
        }
        Ok(rows)
    }
}
