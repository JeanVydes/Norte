//! Native request bodies stay typed unless the host explicitly supplies dotted wire extras.
use std::collections::BTreeMap;

use norte_core::{
    Error, ModelRef, Result, VendorExtensionKey, WireFamily, splice_vendor_extensions,
};
use serde::Serialize;
use serde_json::{Map, Value};

type Extensions = BTreeMap<VendorExtensionKey, Value>;

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum Body<T> {
    Native(T),
    Extended(Map<String, Value>),
}

pub(crate) fn prepare<T: Serialize>(
    native: T,
    model: &ModelRef,
    family: &str,
    extensions: &Extensions,
    named: Option<BTreeMap<String, norte_http::FieldValue>>,
    check: impl FnOnce(&Map<String, Value>) -> Result<()>,
) -> Result<Body<T>> {
    if named.is_none()
        && !extensions
            .keys()
            .any(|key| key.family().map(WireFamily::as_str) == Some(family))
    {
        return Ok(Body::Native(native));
    }
    let Value::Object(mut fields) = serde_json::to_value(native)? else {
        return Err(Error::Codec("expected native request object".into()));
    };
    for (name, value) in named.into_iter().flatten() {
        if fields.contains_key(&name) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!(
                    "named wire field `{name}` collides with a {family} request field"
                ),
            });
        }
        fields.insert(name, serde_json::to_value(value)?);
    }
    splice_vendor_extensions(model, family, extensions, &mut fields)?;
    check(&fields)?;
    Ok(Body::Extended(fields))
}

pub(crate) fn reject_stream_options(
    model: &ModelRef,
    family: &str,
    extensions: &Extensions,
) -> Result<()> {
    if extensions.keys().any(|key| {
        key.family().map(WireFamily::as_str) == Some(family)
            && key
                .path()
                .and_then(|p| p.split('.').next())
                .is_some_and(is_stream_option)
    }) {
        return Err(Error::Capability {
            model: model.clone(),
            feature: format!("streaming options are not supported on this {family} endpoint"),
        });
    }
    Ok(())
}

pub(crate) fn is_stream_option(field: &str) -> bool {
    matches!(field, "stream" | "stream_options")
}
