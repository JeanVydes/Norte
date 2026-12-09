//! Decode provider file metadata without inventing values for absent fields.
use super::OpenAiFiles;
use chrono::{DateTime, Utc};
use norte_core::{Error, FileMetadata, FileState, ProviderFileRef, Result};

impl OpenAiFiles {
    /// A reference to `id` in this profile's space.
    fn reference(&self, id: &str) -> ProviderFileRef {
        ProviderFileRef {
            provider: self.profile.provider.clone(),
            id: id.to_owned(),
            inference_uri: None,
            scope: self.scope.clone(),
        }
    }

    /// One provider file object, as the API reports it.
    ///
    /// Every field is read from the answer; none is filled in when the provider
    /// stayed silent. It is here, not in the adapter, so a completed upload reads
    /// its file the same way a Files call does.
    pub(super) fn metadata_of(&self, value: &serde_json::Value) -> Result<FileMetadata> {
        let id = value
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Codec("openai files: the response carries no id".to_owned()))?;
        let mut metadata = FileMetadata::new(self.reference(id));
        metadata.filename = string(value, "filename");
        metadata.size_bytes = value.get("bytes").and_then(serde_json::Value::as_u64);
        metadata.purpose = string(value, "purpose");
        metadata.created_at = unix_seconds(value, "created_at");
        metadata.expires_at = unix_seconds(value, "expires_at");
        if value
            .get("expires_at")
            .is_some_and(|value| !value.is_null())
            && metadata.expires_at.is_none()
        {
            return Err(Error::Codec("openai files: invalid expires_at".to_owned()));
        }
        // The `status` field is documented as deprecated; it is the only state
        // the API reports, and it is kept as the provider wrote it.
        metadata.state = string(value, "status").map(|status| match status.as_str() {
            "uploaded" | "processed" => FileState::Ready,
            "error" => FileState::Failed,
            other => FileState::Unknown(other.to_owned()),
        });
        Ok(metadata)
    }
}

fn string(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
}

fn unix_seconds(value: &serde_json::Value, key: &str) -> Option<DateTime<Utc>> {
    value
        .get(key)
        .and_then(serde_json::Value::as_i64)
        .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
}
