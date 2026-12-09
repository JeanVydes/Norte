//! Pick the native input envelope before serialization. A dotted host extension
//! is the only reason to merge an open JSON object; it cannot override an
//! encoder-owned field, even when counting omits that generation-only field.
use std::collections::BTreeMap;

use norte_core::{
    Error, ModelRef, ModelRequest, Result, VendorExtensionKey, WireFamily, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde::Serialize;
use serde_json::{Map, Value};

use super::super::types::{ResponsesBody, ResponsesPrompt};
use crate::WIRE_RESPONSES;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::responses) enum Mode {
    Stream,
    Count,
    Batch,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(in crate::responses) enum Prepared {
    Generation(ResponsesBody),
    Count(ResponsesPrompt),
    Extended(Map<String, Value>),
}

type Extensions = BTreeMap<VendorExtensionKey, Value>;

pub(super) fn finish(
    model: &ModelRef,
    quirks: &Quirks,
    request: &ModelRequest,
    body: ResponsesBody,
    mode: Mode,
) -> Result<Prepared> {
    let keys = request
        .extensions
        .iter()
        .filter(|(k, _)| k.family().map(WireFamily::as_str) == Some(WIRE_RESPONSES));
    let has_extras = keys.clone().next().is_some();
    if mode != Mode::Stream
        && keys.clone().any(|(k, _)| {
            matches!(
                k.path().and_then(|p| p.split('.').next()),
                Some("stream" | "stream_options")
            )
        })
    {
        return Err(Error::Capability {
            model: model.clone(),
            feature: "streaming options are not supported on this Responses endpoint".into(),
        });
    }
    if !has_extras && !quirks.contains(&Quirk::NoPromptCacheBreakpoints) {
        return Ok(match mode {
            Mode::Stream | Mode::Batch => Prepared::Generation(body),
            Mode::Count => Prepared::Count(body.prompt),
        });
    }
    let object = match mode {
        Mode::Stream | Mode::Batch => extend(model, &body, &request.extensions, quirks)?,
        Mode::Count => {
            let mut input = Extensions::new();
            let mut other = Extensions::new();
            for (key, value) in keys {
                let extras = if count_extension(key, value)? {
                    &mut input
                } else {
                    &mut other
                };
                extras.insert(key.clone(), value.clone());
            }
            if !other.is_empty() {
                // Check collisions/quirks on ignored host extensions without admitting them to the count.
                extend(model, &body.generation, &other, quirks)?;
            }
            extend(model, &body.prompt, &input, quirks)?
        }
    };
    Ok(Prepared::Extended(object))
}

// Filter only host-defined extension roots. Ordinary fields come directly
// from the typed ResponsesPrompt, never by editing a generation request.
fn count_extension(key: &VendorExtensionKey, value: &Value) -> Result<bool> {
    let Some(path) = key.path() else {
        return Ok(false);
    };
    let (root, suffix) = path
        .split_once('.')
        .map_or((path, None), |(root, rest)| (root, Some(rest)));
    // Validate only a host-specified extension, not the typed encoder output.
    // A dotted extension always creates an object at its root.
    let object = suffix.is_some() || value.is_object();
    let direct = suffix.is_none();
    let shape_ok = match root {
        "input" | "model" => true, // Owned by the encoder: the splice refuses any override.
        "instructions" | "truncation" | "previous_response_id" => direct && value.is_string(),
        "parallel_tool_calls" => direct && value.is_boolean(),
        "reasoning" | "text" => object,
        "tool_choice" | "conversation" => object || (direct && value.is_string()),
        "tools" => {
            direct
                && value
                    .as_array()
                    .is_some_and(|items| items.iter().all(Value::is_object))
        }
        _ => return Ok(false),
    };
    if !shape_ok {
        return Err(Error::InvalidInput(format!(
            "invalid Responses count extension `{key}`"
        )));
    }
    Ok(true)
}

fn extend(
    model: &ModelRef,
    native: &impl Serialize,
    extensions: &Extensions,
    quirks: &Quirks,
) -> Result<Map<String, Value>> {
    let Value::Object(mut object) = serde_json::to_value(native)? else {
        return Err(Error::Codec("expected Responses object".into()));
    };
    splice_vendor_extensions(model, WIRE_RESPONSES, extensions, &mut object)?;
    validate_quirks(model, quirks, &object)?;
    Ok(object)
}

fn validate_quirks(
    model: &ModelRef,
    quirks: &Quirks,
    body: &serde_json::Map<String, Value>,
) -> Result<()> {
    // Only fields this wire supports are restricted; seed and stop are Chat-only.
    // Inspect nested fields after splicing both object and dotted extensions.
    for (quirk, field, requested) in [
        (
            Quirk::NoPromptCacheKey,
            "prompt_cache_key",
            body.contains_key("prompt_cache_key"),
        ),
        (
            Quirk::NoPromptCacheBreakpoints,
            "input[*].content[*].prompt_cache_breakpoint",
            body.get("input")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.get("content")
                            .and_then(Value::as_array)
                            .is_some_and(|blocks| {
                                blocks
                                    .iter()
                                    .any(|block| block.get("prompt_cache_breakpoint").is_some())
                            })
                    })
                }),
        ),
    ] {
        if quirks.contains(&quirk) && requested {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("`{field}` (the vendor declares {quirk:?})"),
            });
        }
    }
    Ok(())
}
