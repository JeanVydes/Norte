//! The `Google` Gemini Files API, as a [provider-file port](norte_core::ProviderFiles).
//!
//! Three references are kept apart, because the API gives them different
//! meanings: `name` is the administrative identifier (`files/abc`), `uri` is
//! what a generation request refers to, and `downloadUri` is where the content
//! can be read when the API offers one. Collapsing them into one string loses
//! which of them a stored reference holds and what may be done with it.
//!
//! Uploading uses the resumable protocol the API documents: a start request
//! with the length and media type answers an upload `URL` in a header, and the
//! bytes are then sent to it with an offset and a command.

mod upload;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use norte_core::{
    ChecksumAlgorithm, Error, FileCapabilities, FileChecksum, FileCursor, FileDeleteResult,
    FileDownload, FileListRequest, FileMetadata, FileOperation, FilePage, FileState,
    FileUploadRequest, MimeType, ProviderFileRef, ProviderFiles, Result, UploadMode,
};
use norte_http::ported::{check_status, read_json};
use norte_http::{HttpMethod, HttpRequest, HttpTransport, VendorProfile};

pub use upload::UploadProtocol;

/// Path of the Files collection, relative to the profile's base `URL`.
const COLLECTION: &str = "files";

/// The `Google` Gemini Files API as a [provider-file port](norte_core::ProviderFiles).
///
/// The profile's base `URL` is the API root, `.../v1beta`, the shape the
/// [`gemini_profile`](crate::presets::gemini_profile) preset fixes. Uploads
/// start at `.../upload/v1beta/files`, which the start request derives from it.
#[derive(Clone)]
pub struct GeminiFiles {
    profile: VendorProfile,
    transport: Arc<dyn HttpTransport>,
    capabilities: FileCapabilities,
}

impl std::fmt::Debug for GeminiFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiFiles")
            .field("profile", &self.profile)
            .finish_non_exhaustive()
    }
}

impl GeminiFiles {
    /// A Files port against `profile`, sending through `transport`.
    #[must_use]
    pub fn new(profile: VendorProfile, transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            profile,
            transport,
            capabilities: FileCapabilities::new()
                .with_operations([
                    FileOperation::Upload,
                    FileOperation::Download,
                    FileOperation::Retrieve,
                    FileOperation::List,
                    FileOperation::Delete,
                ])
                .with_upload_modes([UploadMode::ResumableSession])
                .with_limits(None, None, None)
                .with_features(true, false, false),
        }
    }

    /// The profile this port sends through.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        &self.profile
    }

    /// One provider file object, as the API reports it.
    fn metadata_of(&self, value: &serde_json::Value) -> Result<FileMetadata> {
        // An upload answer nests the resource under `file`; a get or list
        // answer is the resource itself.
        let file = value.get("file").unwrap_or(value);
        let id = file
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Codec("gemini files: the response carries no name".to_owned()))?;
        let mut metadata =
            FileMetadata::new(ProviderFileRef::new(self.profile.provider.clone(), id));
        metadata.filename = string(file, "displayName");
        metadata.mime = string(file, "mimeType").and_then(|mime| MimeType::new(mime).ok());
        // `sizeBytes` is a decimal string in this API, not a number.
        metadata.size_bytes = file
            .get("sizeBytes")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| value.parse().ok());
        metadata.created_at = rfc3339(file, "createTime");
        metadata.updated_at = rfc3339(file, "updateTime");
        metadata.expires_at = rfc3339(file, "expirationTime");
        metadata.state = string(file, "state").map(|state| match state.as_str() {
            "PROCESSING" => FileState::Processing,
            "ACTIVE" => FileState::Ready,
            "FAILED" => FileState::Failed,
            other => FileState::Unknown(other.to_owned()),
        });
        metadata.origin = string(file, "source").and_then(|source| match source.as_str() {
            "UPLOADED" => Some(norte_core::FileOrigin::Uploaded),
            "GENERATED" => Some(norte_core::FileOrigin::Generated),
            "REGISTERED" => Some(norte_core::FileOrigin::Registered),
            _ => None,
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

#[async_trait::async_trait]
impl ProviderFiles for GeminiFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        self.capabilities
            .check(FileOperation::Upload, &self.profile.provider)?;
        // The start request consumes the request and hands the source back:
        // nothing that is not `Sync` is held across the await.
        let (protocol, source) =
            UploadProtocol::start(&self.profile, self.transport.as_ref(), request).await?;
        let value = protocol.send(self.transport.as_ref(), source).await?;
        self.metadata_of(&value)
    }

    async fn download(&self, reference: &ProviderFileRef) -> Result<FileDownload> {
        self.capabilities
            .check(FileOperation::Download, &self.profile.provider)?;
        // The administrative name addresses the resource; `alt=media` asks for
        // its bytes rather than its metadata.
        let path = format!("{}?alt=media", reference.id);
        let request = HttpRequest::on(&self.profile, HttpMethod::Get, &path)?;
        let response = self.transport.send(request).await?;
        let head = response.head;
        Ok(FileDownload {
            content_length: head
                .header("content-length")
                .and_then(|value| value.parse().ok()),
            mime: head
                .header("content-type")
                .and_then(|value| MimeType::new(value).ok()),
            headers: head.headers,
            body: response.body,
        })
    }

    async fn retrieve(&self, reference: &ProviderFileRef) -> Result<FileMetadata> {
        self.capabilities
            .check(FileOperation::Retrieve, &self.profile.provider)?;
        let request = HttpRequest::on(&self.profile, HttpMethod::Get, reference.id.as_str())?;
        let response = self.transport.send(request).await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        self.metadata_of(&body)
    }

    async fn list(&self, request: FileListRequest) -> Result<FilePage> {
        self.capabilities
            .check(FileOperation::List, &self.profile.provider)?;
        // The filter is not applied to one page locally: a page holds ten
        // entries of the whole collection, so filtering it would silently hide
        // files that a later page holds.
        if request.purpose.is_some() {
            return Err(Error::Unsupported {
                what: "a purpose filter on a gemini file listing".to_owned(),
                provider: self.profile.provider.clone(),
            });
        }
        let mut path = COLLECTION.to_owned();
        let mut separator = '?';
        for (name, value) in [
            ("pageSize", request.limit.map(|limit| limit.to_string())),
            (
                "pageToken",
                request.cursor.as_ref().map(|c| c.as_str().to_owned()),
            ),
        ] {
            if let Some(value) = value {
                path.push(separator);
                path.push_str(name);
                path.push('=');
                path.push_str(&value);
                separator = '&';
            }
        }
        let response = self
            .transport
            .send(HttpRequest::on(&self.profile, HttpMethod::Get, &path)?)
            .await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        let files = body
            .get("files")
            .and_then(serde_json::Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| self.metadata_of(entry).ok())
                    .collect()
            })
            .unwrap_or_default();
        let next_cursor = body
            .get("nextPageToken")
            .and_then(serde_json::Value::as_str)
            .map(FileCursor::new);
        Ok(FilePage::new(files, next_cursor))
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        self.capabilities
            .check(FileOperation::Delete, &self.profile.provider)?;
        let request = HttpRequest::on(&self.profile, HttpMethod::Delete, reference.id.as_str())?;
        let response = self.transport.send(request).await?;
        check_status(response).await?;
        // The API answers a deletion with an empty body: the head's success is
        // the confirmation, and nothing more is claimed.
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}
