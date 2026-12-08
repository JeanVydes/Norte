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

use std::collections::BTreeMap;

use norte_core::{Error, ModelRef, ModelRequest, Result};
use serde_json::{Map, Value};

/// The cache TTL a breakpoint carries, when the host asks for one: the value is
/// one the wire knows (`"5m"` or `"1h"`), in `cachePoint`'s own object.
pub(crate) const CACHE_TTL: &str = "cachePoint.ttl";

/// The prefix of every additional-model field this wire nests.
const ADDITIONAL: &str = "additionalModelRequestFields.";

/// The fields that are a plain member of the body, with no nesting.
const PLAIN: [(&str, &str); 5] = [
    ("guardrailConfig", "guardrailConfig"),
    ("performanceConfig", "performanceConfig"),
    ("requestMetadata", "requestMetadata"),
    ("serviceTier", "serviceTier"),
    (
        "additionalModelResponseFieldPaths",
        "additionalModelResponseFieldPaths",
    ),
];

/// Splices the wire's own extensions into `body`.
///
/// # Errors
///
/// Returns a capability error when an extension collides with a field the
/// encoder already wrote, when a path the wire does not have is named, or when
/// a path needs an object and finds a scalar.
pub(crate) fn splice(
    model: &ModelRef,
    request: &ModelRequest,
    body: &mut Map<String, Value>,
) -> Result<()> {
    let mut additional: BTreeMap<&str, Value> = BTreeMap::new();
    for (key, value) in &request.extensions {
        if key.family().map(norte_core::WireFamily::as_str) != Some(crate::WIRE_CONVERSE) {
            continue;
        }
        let Some(path) = key.path() else {
            continue;
        };
        if path == CACHE_TTL {
            // Read by the breakpoint placement, not written as a field.
            continue;
        }
        if let Some(field) = PLAIN
            .iter()
            .find_map(|(wire, field)| (*wire == path).then_some(*field))
        {
            write(model, body, field, value.clone())?;
            continue;
        }
        let Some(rest) = path.strip_prefix(ADDITIONAL) else {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("vendor extension `{key}` on the converse wire"),
            });
        };
        if additional.insert(rest, value.clone()).is_some() {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("vendor extension `{key}` repeats a field"),
            });
        }
    }
    if !additional.is_empty() {
        let mut fields = body
            .remove("additionalModelRequestFields")
            .unwrap_or_else(|| Value::Object(Map::new()));
        let object = fields.as_object_mut().ok_or_else(|| Error::Capability {
            model: model.clone(),
            feature: "additionalModelRequestFields is not an object".to_owned(),
        })?;
        for (name, value) in additional {
            write(model, object, name, value)?;
        }
        body.insert("additionalModelRequestFields".to_owned(), fields);
    }
    Ok(())
}

/// Writes `value` at `field`, refusing to replace what is already there.
fn write(model: &ModelRef, body: &mut Map<String, Value>, field: &str, value: Value) -> Result<()> {
    if body.contains_key(field) {
        return Err(Error::Capability {
            model: model.clone(),
            feature: format!("vendor extension `{field}` collides with a request field"),
        });
    }
    body.insert(field.to_owned(), value);
    Ok(())
}
