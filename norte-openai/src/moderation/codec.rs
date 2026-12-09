//! Shared category-score response format and text array encoding.
use crate::assessment_rows::Request;
use crate::assessment_rows::Rows;
use norte_core::{
    Error, Result,
    moderation::{Assessment, ModerationResponse},
};
use norte_http::Endpoint;
use norte_http::ported::binding::JsonBinding;
use std::collections::BTreeMap;
#[derive(serde::Deserialize)]
struct Row {
    flagged: Option<bool>,
    categories: BTreeMap<String, bool>,
    category_scores: BTreeMap<String, f64>,
    category_applied_input_types: Option<BTreeMap<String, Vec<String>>>,
}
/// Dispatch a category-scoring request and enforce its native verdict and correlation contract.
///
/// # Errors
/// Fails on invalid response cardinality, missing native verdicts, or transport errors.
pub async fn assess(
    binding: &JsonBinding,
    endpoint: Endpoint,
    input: impl serde::Serialize,
    n: usize,
) -> Result<ModerationResponse> {
    let rows: Rows<Row> = binding
        .post(
            endpoint,
            &Request {
                model: binding.reference().model.as_str(),
                input,
            },
            binding.byte_limit(),
        )
        .await?;
    rows.check(n)?;
    let results = rows
        .results
        .into_iter()
        .map(|row| {
            if row.flagged.is_none()
                && !binding
                    .quirks()
                    .contains(&norte_http::Quirk::ModerationCategoryVerdictsOnly)
            {
                return Err(Error::Codec("missing native aggregate verdict".into()));
            }
            Ok(Assessment {
                flagged: row.flagged,
                categories: row.categories,
                scores: row.category_scores,
                applied_input_types: row.category_applied_input_types,
            })
        })
        .collect::<Result<_>>()?;
    Ok(ModerationResponse {
        id: rows.id,
        model: rows.model,
        results,
        usage: rows.usage.map(Into::into),
    })
}
