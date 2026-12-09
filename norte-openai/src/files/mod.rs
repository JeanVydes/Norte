//! The `OpenAI` Files API, as a [provider-file port](norte_core::ProviderFiles).
//!
//! Two related APIs live here. Files ([`OpenAiFiles`]) manages whole files:
//! upload, metadata, listing, content and deletion. Uploads
//! ([`OpenAiUploads`]) is a transfer API: it accepts parts and, once completed,
//! produces the File. An `upload_id` is not a `file_id`, so the two are separate
//! types and a transfer is never mistaken for the file it will become.

mod uploads;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use norte_core::{
    Error, FileCapabilities, FileCursor, FileDeleteResult, FileDownload, FileExpiration,
    FileListRequest, FileMetadata, FileOperation, FilePage, FileState, FileUploadRequest, MimeType,
    ProviderFileRef, ProviderFiles, Result, UploadMode,
};
use norte_http::ported::{check_status, read_json};
use norte_http::{Body, HttpMethod, HttpRequest, HttpTransport, MultipartField, VendorProfile};

pub use uploads::{MAX_PART_BYTES, OpenAiUploads, UploadSession};

/// Path of the Files collection, relative to the profile's base `URL`.
const COLLECTION: &str = "files";

/// The `purpose` the API requires on upload when the caller names none.
/// `user_data` fits files kept for reference over any endpoint, unlike
/// `assistants` or `fine-tune`.
const DEFAULT_PURPOSE: &str = "user_data";

/// The largest file a single-request upload may carry, as the API states it.
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// The `OpenAI` Files API as a [provider-file port](norte_core::ProviderFiles).
///
/// It uploads bytes (`POST /files`), fetches them back (`GET /files/{id}/content`),
/// reads metadata, lists and deletes. It is not part of the request path: the
/// host attaches it to [`OpenAiMedia`](crate::OpenAiMedia) with
/// `with_provider_files`, so an output file can be durable-ized into a blob and
/// an expired reference revived from that blob.
///
/// The purpose belongs to the upload, not to the adapter: one instance can send
/// a document as `user_data` and a batch input as `batch`.
#[derive(Clone)]
pub struct OpenAiFiles {
    profile: VendorProfile,
    transport: Arc<dyn HttpTransport>,
    capabilities: FileCapabilities,
}

impl std::fmt::Debug for OpenAiFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiFiles")
            .field("profile", &self.profile)
            .finish_non_exhaustive()
    }
}

impl OpenAiFiles {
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
                .with_limits(Some(MAX_FILE_BYTES), Some(MAX_FILE_BYTES), None)
                .with_features(true, true, false),
        }
    }

    /// The profile this port sends through.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        &self.profile
    }

    /// A reference to `id` in this profile's space.
    fn reference(&self, id: &str) -> ProviderFileRef {
        ProviderFileRef::new(self.profile.provider.clone(), id)
    }

    fn request(&self, method: HttpMethod, path: &str) -> Result<HttpRequest> {
        HttpRequest::on(&self.profile, method, path)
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

#[async_trait::async_trait]
impl ProviderFiles for OpenAiFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        self.capabilities
            .check(FileOperation::Upload, &self.profile.provider)?;
        let mime = request.mime.clone();
        let filename = request.filename.clone();
        let purpose = request
            .purpose
            .clone()
            .unwrap_or_else(|| DEFAULT_PURPOSE.to_owned());
        let expiration = request.expiration;
        // A single-request upload carries the whole file in the multipart body,
        // so it is bounded by what the API accepts for one request: a larger
        // file belongs to the Uploads API, which sends parts.
        let bytes = request
            .bytes_with_limit(usize::try_from(MAX_FILE_BYTES).unwrap_or(usize::MAX))
            .await?;
        let mut fields = vec![
            MultipartField::File {
                name: "file".to_owned(),
                filename,
                mime: mime.as_str().to_owned(),
                bytes,
            },
            MultipartField::Text {
                name: "purpose".to_owned(),
                value: purpose,
            },
        ];
        if let Some(FileExpiration::After(duration)) = expiration {
            // `expires_after` is a form field with bracketed sub-keys.
            fields.push(MultipartField::Text {
                name: "expires_after[anchor]".to_owned(),
                value: "created_at".to_owned(),
            });
            fields.push(MultipartField::Text {
                name: "expires_after[seconds]".to_owned(),
                value: duration.as_secs().to_string(),
            });
        }
        let mut request = self.request(HttpMethod::Post, COLLECTION)?;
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
        let request = HttpRequest {
            accept: "application/octet-stream".to_owned(),
            ..HttpRequest::on(&self.profile, HttpMethod::Get, &path)?
        };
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
            .send(self.request(HttpMethod::Get, &path)?)
            .await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        self.metadata_of(&body)
    }

    async fn list(&self, request: FileListRequest) -> Result<FilePage> {
        self.capabilities
            .check(FileOperation::List, &self.profile.provider)?;
        let mut path = COLLECTION.to_owned();
        let mut separator = '?';
        for (name, value) in [
            ("limit", request.limit.map(|limit| limit.to_string())),
            ("purpose", request.purpose.clone()),
            (
                "after",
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
            .send(self.request(HttpMethod::Get, &path)?)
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
            .get("next_cursor")
            .and_then(serde_json::Value::as_str)
            .map(FileCursor::new);
        Ok(FilePage::new(files, next_cursor))
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        self.capabilities
            .check(FileOperation::Delete, &self.profile.provider)?;
        let path = format!("{COLLECTION}/{}", reference.id);
        let response = self
            .transport
            .send(self.request(HttpMethod::Delete, &path)?)
            .await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        let deleted = body
            .get("deleted")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        Ok(FileDeleteResult::new(reference.clone(), deleted))
    }
}
