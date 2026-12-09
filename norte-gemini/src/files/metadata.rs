//! Decode distinct administrative and inference locators and provider-reported metadata.
use super::GeminiFiles;
use chrono::{DateTime, Utc};
use norte_core::{
    ChecksumAlgorithm, Error, FileChecksum, FileMetadata, FileOrigin, FileState, MimeType,
    ProviderFileRef, Result,
};

impl GeminiFiles {
    /// One provider file object, as the API reports it.
    pub(super) fn metadata_of(&self, value: &serde_json::Value) -> Result<FileMetadata> {
        // An upload answer nests the resource under `file`; a get or list
        // answer is the resource itself.
        let file = value.get("file").unwrap_or(value);
        let id = file
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Codec("gemini files: the response carries no name".to_owned()))?;
        let mut metadata = FileMetadata::new(ProviderFileRef {
            provider: self.profile.provider.clone(),
            id: id.to_owned(),
            inference_uri: string(file, "uri"),
            scope: self.scope.clone(),
        });
        metadata.display_name = string(file, "displayName");
        metadata.downloadable = if file
            .get("downloadUri")
            .and_then(serde_json::Value::as_str)
            .is_some()
        {
            Some(true)
        } else if file.get("source").and_then(serde_json::Value::as_str) == Some("UPLOADED") {
            Some(false)
        } else {
            None
        };
        metadata.mime = string(file, "mimeType").and_then(|mime| MimeType::new(mime).ok());
        // `sizeBytes` is a decimal string in this API, not a number.
        metadata.size_bytes = file
            .get("sizeBytes")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| value.parse().ok());
        metadata.created_at = rfc3339(file, "createTime");
        metadata.updated_at = rfc3339(file, "updateTime");
        metadata.expires_at = rfc3339(file, "expirationTime");
        if file
            .get("expirationTime")
            .is_some_and(|value| !value.is_null())
            && metadata.expires_at.is_none()
        {
            return Err(Error::Codec(
                "gemini files: invalid expirationTime".to_owned(),
            ));
        }
        metadata.state = string(file, "state").map(|state| match state.as_str() {
            "PROCESSING" => FileState::Processing,
            "ACTIVE" => FileState::Ready,
            "FAILED" => FileState::Failed,
            other => FileState::Unknown(other.to_owned()),
        });
        metadata.origin = string(file, "source").map(|source| match source.as_str() {
            "UPLOADED" => FileOrigin::Uploaded,
            "GENERATED" => FileOrigin::Generated,
            "REGISTERED" => FileOrigin::Registered,
            _ => FileOrigin::Unknown(source),
        });
        metadata.checksum = string(file, "sha256Hash").map(|value| FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value,
        });
        // The URI a generation request refers to, and the download location
        // when the API offers one, are kept under their own keys: neither is
        // the administrative name, and inferring one from the other is what
        // this module exists to avoid.
        for key in ["uri", "downloadUri"] {
            if let Some(uri) = string(file, key) {
                metadata
                    .extensions
                    .insert(key.to_owned(), serde_json::Value::from(uri));
            }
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
