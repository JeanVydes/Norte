//! Splicing a host's vendor extensions into a wire body.

use super::{
    BTreeMap, ContinuityFragment, ContinuityToken, Error, GenerationCapabilities, Message,
    ModelRef, ModelRequest, ModelStream, ReplayDecision, Result, Value, VendorExtensionKey,
    WireFamily,
};

/// Splices host-declared vendor request extras into a wire body (Section 12).
///
/// Extras live in [`ModelRequest::extensions`] under keys of the form
/// `<wire-family>:<field>` (for example `google.gemini:safetySettings`). Only
/// keys whose family equals `family` are applied; the part after the colon is a
/// dotted path applied inside `body`, creating intermediate objects as needed. A
/// path that collides with a field the adapter already set is a typed
/// [`Error::Capability`], so a host can never silently override adapter-owned
/// wire state.
///
/// # Errors
///
/// Returns [`Error::Capability`] on a colliding path or a scalar the path tries
/// to descend through.
pub fn splice_vendor_extensions(
    model: &ModelRef,
    family: &str,
    extensions: &BTreeMap<VendorExtensionKey, Value>,
    body: &mut serde_json::Map<String, Value>,
) -> Result<()> {
    for (key, value) in extensions {
        if key.family().map(WireFamily::as_str) != Some(family) {
            continue;
        }
        let Some(path) = key.path() else {
            continue;
        };
        let segments: Vec<&str> = path.split('.').collect();
        insert_extension(model, key, &segments, value.clone(), body)?;
    }
    Ok(())
}

fn insert_extension(
    model: &ModelRef,
    key: &VendorExtensionKey,
    segments: &[&str],
    value: Value,
    body: &mut serde_json::Map<String, Value>,
) -> Result<()> {
    let Some((head, rest)) = segments.split_first() else {
        return Ok(());
    };
    if head.is_empty() {
        return Err(Error::Capability {
            model: model.clone(),
            feature: format!("vendor extension `{key}` has an empty path segment"),
        });
    }
    if rest.is_empty() {
        if body.contains_key(*head) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("vendor extension `{key}` collides with a request field"),
            });
        }
        body.insert((*head).to_owned(), value);
        return Ok(());
    }
    let entry = body
        .entry((*head).to_owned())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Value::Object(map) = entry {
        insert_extension(model, key, rest, value, map)
    } else {
        Err(Error::Capability {
            model: model.clone(),
            feature: format!("vendor extension `{key}` conflicts with a scalar request field"),
        })
    }
}

/// Adapter-owned interpretation of continuity tokens.
///
/// Core stores and moves tokens; only the adapter that produced them knows how
/// to build, merge and replay them.
pub trait ContinuityAdapter: Send + Sync {
    /// Builds a token from vendor wire state.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the wire value cannot be encoded.
    fn build(&self, wire: &Value) -> Result<ContinuityToken>;

    /// Merges a streamed fragment into the token under construction.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the fragment is malformed.
    fn merge(
        &self,
        base: Option<ContinuityToken>,
        fragment: ContinuityFragment,
    ) -> Result<ContinuityToken>;

    /// Decides what to do with `token` when replaying `history` into `target`.
    fn replay(
        &self,
        target: &ModelRef,
        history: &[Message],
        token: &ContinuityToken,
    ) -> ReplayDecision;
}

/// The single model port. Streaming is the primitive; a blocking result is the
/// collected stream.
#[async_trait::async_trait]
pub trait Model: Send + Sync {
    /// The exact model this port answers for, as the host named it.
    fn reference(&self) -> &ModelRef;

    /// What this model declares it can do.
    fn capabilities(&self) -> &GenerationCapabilities;

    /// The adapter that interprets this model's continuity tokens.
    fn continuity(&self) -> &dyn ContinuityAdapter;

    /// Runs one generation and returns its events as they arrive.
    ///
    /// A successful stream includes [`crate::StreamEvent::Finish`]. EOF without it is
    /// incomplete, not an implicit successful stop. Usage may follow `Finish`.
    /// An error terminates the stream. Hosts cancel an opening call by dropping
    /// this future, or an active call by dropping the returned stream; tools
    /// have a separate cooperative cancellation contract.
    ///
    /// # Errors
    ///
    /// Returns a transport or wire error when the request cannot be run.
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream>;
}
