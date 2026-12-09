//! The `Anthropic` Files API, as a [provider-file port](norte_core::ProviderFiles).
//!
//! The Files API is not the Messages API: it has its own version header, its
//! own metadata, and its own rule about what can be downloaded. The profile
//! carries the `anthropic-version` the API requires; [`FILES_API_VERSION`] is
//! the contract this adapter is written against, and a profile that names
//! another version is a profile whose answers this adapter does not promise to
//! read.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use norte_core::{
    Error, FileCapabilities, FileCursor, FileDeleteResult, FileDownload, FileExpiration,
    FileListRequest, FileMetadata, FileOperation, FilePage, FileUploadRequest, MimeType,
    ProviderFileRef, ProviderFiles, Result, UploadMode,
};
use norte_http::ported::{check_status, read_json};
use norte_http::{Body, HttpMethod, HttpRequest, HttpTransport, MultipartField, VendorProfile};

/// Path of the Files collection, relative to the profile's base `URL`.
const COLLECTION: &str = "files";

/// The Files API contract this adapter is written against.
///
/// It is the version the metadata, the expiration and the pagination below
/// follow. It is deliberately separate from the Messages version: a host can
/// pin one for generation and another for files, and mixing fields from two
/// contracts is what produces a response that reads as garbage.
pub const FILES_API_VERSION: &str = "2026-10-21";

/// The shortest and longest lifetime the API accepts, in seconds: one hour to
/// ninety days.
pub const MIN_EXPIRATION_SECONDS: u64 = 3_600;
/// See [`MIN_EXPIRATION_SECONDS`].
pub const MAX_EXPIRATION_SECONDS: u64 = 7_776_000;

/// The `Anthropic` Files API as a [provider-file port](norte_core::ProviderFiles).
///
/// It uploads bytes (`POST /files`), reads metadata, lists, downloads and
/// deletes. Like the `OpenAI` port, it is not part of the request path: the host
/// attaches it to [`AnthropicMedia`](crate::AnthropicMedia) with
/// `with_provider_files` so output files are durable-ized and expired
/// references revived.
///
/// Only files the provider *generated* are downloadable: a file the host
/// uploaded reports `downloadable: false` and `GET /files/{id}/content` answers
/// `file_not_downloadable`. The fallback blob on the reference is what makes
/// such a reference revivable.
#[derive(Clone)]
pub struct AnthropicFiles {
    profile: VendorProfile,
    transport: Arc<dyn HttpTransport>,
    capabilities: FileCapabilities,
}

impl std::fmt::Debug for AnthropicFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicFiles")
            .field("profile", &self.profile)
            .finish_non_exhaustive()
    }
}

impl AnthropicFiles {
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
                .with_upload_modes([UploadMode::SingleRequest])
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
    ///
    /// `downloadable` is kept exactly as reported: its absence means the API
    /// said nothing, which is not the same as `false`.
    fn metadata_of(&self, value: &serde_json::Value) -> Result<FileMetadata> {
        let id = value
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                Error::Codec("anthropic files: the response carries no id".to_owned())
            })?;
        let mut metadata =
            FileMetadata::new(ProviderFileRef::new(self.profile.provider.clone(), id));
        metadata.filename = string(value, "filename");
        metadata.mime = string(value, "mime_type").and_then(|mime| MimeType::new(mime).ok());
        metadata.size_bytes = value.get("size_bytes").and_then(serde_json::Value::as_u64);
        metadata.downloadable = value
            .get("downloadable")
            .and_then(serde_json::Value::as_bool);
        metadata.created_at = rfc3339(value, "created_at");
        metadata.expires_at = rfc3339(value, "expires_at");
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
impl ProviderFiles for AnthropicFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        self.capabilities
            .check(FileOperation::Upload, &self.profile.provider)?;
        let filename = request.filename.clone();
        let mime = request.mime.clone();
        let expiration = request.expiration;
        let bytes = request.bytes_with_limit(usize::MAX).await?;
        let mut fields = vec![MultipartField::File {
            name: "file".to_owned(),
            filename,
            mime: mime.as_str().to_owned(),
            bytes,
        }];
        if let Some(FileExpiration::After(duration)) = expiration {
            let seconds = duration.as_secs();
            if !(MIN_EXPIRATION_SECONDS..=MAX_EXPIRATION_SECONDS).contains(&seconds) {
                return Err(Error::InvalidInput(format!(
                    "anthropic files: expires_in_seconds must be between {MIN_EXPIRATION_SECONDS} and {MAX_EXPIRATION_SECONDS}, got {seconds}"
                )));
            }
            fields.push(MultipartField::Text {
                name: "expires_in_seconds".to_owned(),
                value: seconds.to_string(),
            });
        }
        let mut request = HttpRequest::on(&self.profile, HttpMethod::Post, COLLECTION)?;
        request.body = Body::Multipart(fields);
        let response = self.transport.send(request).await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        self.metadata_of(&body)
    }

    async fn download(&self, reference: &ProviderFileRef) -> Result<FileDownload> {
        self.capabilities
            .check(FileOperation::Download, &self.profile.provider)?;
        let path = format!("{COLLECTION}/{}/content", reference.id);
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
        let path = format!("{COLLECTION}/{}", reference.id);
        let response = self
            .transport
            .send(HttpRequest::on(&self.profile, HttpMethod::Get, &path)?)
            .await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        self.metadata_of(&body)
    }

    async fn list(&self, request: FileListRequest) -> Result<FilePage> {
        self.capabilities
            .check(FileOperation::List, &self.profile.provider)?;
        // The filter is not applied to one page locally: a page holds twenty
        // entries of the whole collection, so filtering it would silently hide
        // files that a later page holds.
        if request.purpose.is_some() {
            return Err(Error::Unsupported {
                what: "a purpose filter on an anthropic file listing".to_owned(),
                provider: self.profile.provider.clone(),
            });
        }
        let mut path = COLLECTION.to_owned();
        let mut separator = '?';
        for (name, value) in [
            ("limit", request.limit.map(|limit| limit.to_string())),
            (
                "page",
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
            .get("data")
            .and_then(serde_json::Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| self.metadata_of(entry).ok())
                    .collect()
            })
            .unwrap_or_default();
        let next_cursor = body
            .get("next_page")
            .and_then(serde_json::Value::as_str)
            .map(FileCursor::new);
        Ok(FilePage::new(files, next_cursor))
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        self.capabilities
            .check(FileOperation::Delete, &self.profile.provider)?;
        let path = format!("{COLLECTION}/{}", reference.id);
        self.transport
            .send(HttpRequest::on(&self.profile, HttpMethod::Delete, &path)?)
            .await?;
        // The API answers a deletion with no body: the head's success is the
        // confirmation, and nothing more is claimed.
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}
