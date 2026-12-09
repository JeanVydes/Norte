//! Native content and payload shapes shared by request and response codecs.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
/// A native content record. Requests require a role; output fragments can omit it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Content<R, P> {
    /// Role of the author.
    pub role: R,
    /// Ordered content parts.
    pub parts: Vec<P>,
}
/// Inline media shared by the request and response codecs.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Blob {
    /// Native MIME type.
    pub mime_type: String,
    /// Base64-encoded bytes.
    pub data: String,
}
/// Media held at a vendor URI.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileReference {
    /// Native MIME type.
    pub mime_type: String,
    /// URI of the media resource.
    pub file_uri: String,
}
/// A model-generated call. Its arguments follow the caller-supplied tool schema.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionCall<A> {
    /// Tool name.
    pub name: String,
    /// Host-defined JSON arguments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<A>,
    /// Call identifier, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
