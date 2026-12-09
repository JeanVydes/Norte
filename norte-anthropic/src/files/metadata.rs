//! Decode provider file metadata without inventing values for absent fields.
use super::AnthropicFiles;
use chrono::{DateTime, Utc};
use norte_core::{Error, FileMetadata, MimeType, ProviderFileRef, Result};

impl AnthropicFiles {
    /// One provider file object, as the API reports it.
    ///
    /// `downloadable` is kept exactly as reported: its absence means the API
    /// said nothing, which is not the same as `false`.
    pub(super) fn metadata_of(&self, value: &serde_json::Value) -> Result<FileMetadata> {
        let id = value
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                Error::Codec("anthropic files: the response carries no id".to_owned())
            })?;
        let mut metadata = FileMetadata::new(ProviderFileRef {
            provider: self.profile.provider.clone(),
            id: id.to_owned(),
            inference_uri: None,
            scope: self.scope.clone(),
        });
        metadata.filename = string(value, "filename");
        metadata.mime = string(value, "mime_type").and_then(|mime| MimeType::new(mime).ok());
        metadata.size_bytes = value.get("size_bytes").and_then(serde_json::Value::as_u64);
        metadata.downloadable = value
            .get("downloadable")
            .and_then(serde_json::Value::as_bool);
        metadata.created_at = rfc3339(value, "created_at");
        metadata.expires_at = rfc3339(value, "expires_at");
        if value
            .get("expires_at")
            .is_some_and(|value| !value.is_null())
            && metadata.expires_at.is_none()
        {
            return Err(Error::Codec(
                "anthropic files: invalid expires_at".to_owned(),
            ));
        }
        Ok(metadata)
    }
}

fn string(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
}

fn rfc3339(value: &serde_json::Value, key: &str) -> Option<DateTime<Utc>> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
}
