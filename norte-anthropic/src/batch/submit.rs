//! Incremental native inline envelope construction under a host byte cap.
use super::{AnthropicBatch, validate_id};
use norte_core::{
    Error, Model, Result,
    batch::{BatchItem, BatchJob, PreparedRows},
};
use norte_http::{HttpMethod, HttpRequest, WireAdapter};
#[derive(serde::Serialize)]
struct Row<B> {
    custom_id: String,
    params: B,
}
#[derive(serde::Serialize)]
struct Create<R> {
    requests: R,
}
use std::collections::BTreeSet;
impl AnthropicBatch {
    pub(super) async fn submit_bounded(&self, input: Vec<BatchItem>) -> Result<BatchJob> {
        if input.is_empty() || input.len() > 100_000 {
            return Err(Error::InvalidInput(
                "Message Batches require 1..=100000 items".into(),
            ));
        }
        let mut ids = BTreeSet::new();
        for item in &input {
            validate_id(item.id.as_str(), 64)?;
            if !ids.insert(&item.id) || item.request.model != *self.model.reference() {
                return Err(Error::InvalidInput(
                    "duplicate batch id or mismatched model".into(),
                ));
            }
        }
        let rows = PreparedRows::new(&input, |item: &BatchItem| {
            norte_core::wire::encode_json_bounded(
                &item.request,
                self.byte_limit,
                "batch host item bytes",
            )?;
            Ok(Row {
                custom_id: item.id.as_str().to_owned(),
                params: self.model.batch_params(&item.request)?,
            })
        });
        let body = rows.finish(norte_core::wire::encode_json_bounded(
            &Create { requests: &rows },
            self.byte_limit,
            "native batch request bytes",
        ))?;
        let request = HttpRequest::on(
            self.model.profile(),
            HttpMethod::Post,
            self.model
                .profile()
                .collection_route(norte_http::Endpoint::BatchJobs)?,
        )?
        .with_body(norte_http::Body::Bytes {
            content_type: "application/json".into(),
            bytes: body.into(),
        });
        self.job(self.send(request).await?)
    }
}
