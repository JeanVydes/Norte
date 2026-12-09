//! The Bedrock-specific request fields, as the extensions a host writes.
//!
//! Everything here is a field `Converse` has and the neutral core does not:
//! guardrails, performance configuration, request metadata, the service tier,
//! the response field paths, and the model's own parameters under
//! `additionalModelRequestFields`. They are read from the request's extensions
//! under this wire's family, so the core never learns an AWS concept.
//!
//! A sub-path nests: `bedrock.converse:additionalModelRequestFields.top_k`
//! writes `{"additionalModelRequestFields": {"top_k": …}}`. Two extensions that
//! would write the same leaf are a typed error, never a last-one-wins.

use norte_core::{Error, ModelRef, ModelRequest, Result, WireFamily, splice_vendor_extensions};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::super::types::request::GenerationExtensions;
use crate::WIRE_CONVERSE;

/// The cache TTL is consumed when constructing the native cache block.
pub(crate) const CACHE_TTL: &str = "cachePoint.ttl";

/// Host-supplied native fields, not a second representation of the conversation.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Fields {
    pub additional_model_request_fields: Option<Map<String, Value>>,
    #[serde(flatten)]
    pub generation: GenerationExtensions,
}

pub(super) fn read(model: &ModelRef, request: &ModelRequest) -> Result<Fields> {
    let mut has_fields = false;
    for key in request
        .extensions
        .keys()
        .filter(|key| key.family().map(WireFamily::as_str) == Some(WIRE_CONVERSE))
    {
        match key.path() {
            Some(CACHE_TTL) => continue,
            Some(
                "guardrailConfig"
                | "performanceConfig"
                | "requestMetadata"
                | "serviceTier"
                | "additionalModelResponseFieldPaths"
                | "additionalModelRequestFields",
            ) => {}
            Some(path) if path.starts_with("additionalModelRequestFields.") => {}
            _ => {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("vendor extension `{key}` on the converse wire"),
                });
            }
        }
        has_fields = true;
    }
    if !has_fields {
        return Ok(Fields::default());
    }
    // Resolve dotted paths/collisions only in the explicitly open host extras,
    // never by serializing the native conversation. cachePoint.ttl is read by
    // the cache-block encoder, not forwarded as a top-level field.
    let mut fields = Map::new();
    splice_vendor_extensions(model, WIRE_CONVERSE, &request.extensions, &mut fields)?;
    Ok(serde_json::from_value(Value::Object(fields))?)
}
