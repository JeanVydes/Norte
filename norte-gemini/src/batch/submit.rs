//! Native submission DTOs, with each inline row prepared under the aggregate budget.
use super::{GeminiBatch, GeminiBatchInput, GeminiSubmission, resource};
use norte_core::{
    Error, Model, Result,
    batch::{BatchBody, BatchItem, BatchJob, PreparedRows},
    wire::encode_json_bounded,
};
use norte_http::{GenerationWire, HttpMethod, HttpRequest};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
struct Create<B> {
    batch: B,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Batch<'a, I> {
    model: &'a str,
    display_name: &'a str,
    input_config: I,
}
#[derive(Serialize)]
struct File<'a> {
    #[serde(rename = "fileName")]
    file_name: &'a str,
}
#[derive(Serialize)]
struct Requests<R> {
    requests: R,
}
#[derive(Serialize)]
struct Row<R> {
    request: R,
    metadata: Key,
}
#[derive(Serialize)]
struct Key {
    key: String,
}

impl GeminiBatch {
    pub(super) async fn submit_bounded(&self, input: GeminiSubmission) -> Result<BatchJob> {
        if input.display_name.trim().is_empty() {
            return Err(Error::InvalidInput(
                "Gemini batch display name is required".into(),
            ));
        }
        let model = self.model.reference().model.as_str();
        let model = format!("models/{}", model.strip_prefix("models/").unwrap_or(model));
        resource(&model, "models")?;
        let encode =
            |body: &_| encode_json_bounded(body, self.byte_limit, "native batch request bytes");
        let body = match input.input {
            GeminiBatchInput::File(file) => {
                file.validate_owner(self.model.profile().provider(), self.scope.as_deref())?;
                encode(&Create {
                    batch: Batch {
                        model: &model,
                        display_name: &input.display_name,
                        input_config: File {
                            file_name: resource(&file.id, "files")?,
                        },
                    },
                })?
            }
            GeminiBatchInput::Inline(items) => {
                if !(1..=100_000).contains(&items.len()) {
                    return Err(Error::InvalidInput(
                        "inline batch requires 1..=100000 items".into(),
                    ));
                }
                let mut ids = BTreeSet::new();
                for item in &items {
                    if item.request.model != *self.model.reference() || !ids.insert(&item.id) {
                        return Err(Error::InvalidInput(
                            "duplicate batch key or mismatched model".into(),
                        ));
                    }
                }
                let preflight = BatchBody::new(self.byte_limit);
                let rows = PreparedRows::new(&items, |item: &BatchItem| {
                    preflight.check_item(&item.request)?;
                    Ok(Row {
                        request: self.model.request_body(&item.request)?,
                        metadata: Key {
                            key: item.id.as_str().into(),
                        },
                    })
                });
                let create = Create {
                    batch: Batch {
                        model: &model,
                        display_name: &input.display_name,
                        input_config: Requests {
                            requests: Requests { requests: &rows },
                        },
                    },
                };
                rows.finish(encode_json_bounded(
                    &create,
                    self.byte_limit,
                    "native batch request bytes",
                ))?
            }
        };
        let req = HttpRequest::on(
            self.model.profile(),
            HttpMethod::Post,
            &self
                .model
                .profile()
                .endpoint_for(self.model.reference(), norte_http::Endpoint::BatchSubmit)?,
        )?
        .with_body(norte_http::Body::Bytes {
            content_type: "application/json".into(),
            bytes: body.into(),
        });
        self.job(&self.read(req).await?)
    }
}
