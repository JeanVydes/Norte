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

mod metadata;
use norte_core::{
    Error, FileCapabilities, FileCursor, FileDeleteResult, FileDownload, FileListRequest,
    FileMetadata, FileOperation, FilePage, FileUploadRequest, MimeType, ProviderFileRef,
    ProviderFiles, Result, UploadMode,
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
    scope: Option<String>,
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
            scope: None,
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

    /// Names this port's persistent file namespace with an opaque, non-secret
    /// label. Configure different labels for accounts with different files.
    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    /// The profile this port sends through.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        &self.profile
    }
}

#[async_trait::async_trait]
impl ProviderFiles for GeminiFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    fn validate_reference(&self, reference: &ProviderFileRef) -> Result<()> {
        reference.validate_owner(&self.profile.provider, self.scope.as_deref())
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
        self.validate_reference(reference)?;
        // The administrative name addresses the resource; `alt=media` asks for
        // its bytes rather than its metadata.
        let path = format!("{}:download?alt=media", reference.id);
        let request = HttpRequest::on(&self.profile, HttpMethod::Get, &path)?;
        let response = self.transport.send(request).await?;
        let response = check_status(response).await?;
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
        self.validate_reference(reference)?;
        let request = HttpRequest::on(&self.profile, HttpMethod::Get, reference.id.as_str())?;
        let response = self.transport.send(request).await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        let metadata = self.metadata_of(&body)?;
        if metadata.reference.id != reference.id {
            return Err(Error::Codec(
                "file retrieval returned a different administrative id".to_owned(),
            ));
        }
        Ok(metadata)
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
        let mut url = self.profile.endpoint(COLLECTION)?;
        for (name, value) in [
            ("pageSize", request.limit.map(|limit| limit.to_string())),
            (
                "pageToken",
                request.cursor.as_ref().map(|c| c.as_str().to_owned()),
            ),
        ] {
            if let Some(value) = value {
                url.query_pairs_mut().append_pair(name, &value);
            }
        }
        let response = self
            .transport
            .send(
                HttpRequest::on(&self.profile, HttpMethod::Get, COLLECTION)?
                    .with_url(url.as_str())?,
            )
            .await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        let files = match body.get("files") {
            Some(serde_json::Value::Array(entries)) => entries
                .iter()
                .map(|entry| self.metadata_of(entry))
                .collect::<Result<Vec<_>>>()?,
            None if body.is_object() => Vec::new(),
            _ => {
                return Err(Error::Codec(
                    "gemini files: expected files array".to_owned(),
                ));
            }
        };
        let next_cursor = body
            .get("nextPageToken")
            .and_then(serde_json::Value::as_str)
            .map(FileCursor::new);
        Ok(FilePage::new(files, next_cursor))
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        self.capabilities
            .check(FileOperation::Delete, &self.profile.provider)?;
        self.validate_reference(reference)?;
        let request = HttpRequest::on(&self.profile, HttpMethod::Delete, reference.id.as_str())?;
        let response = self.transport.send(request).await?;
        check_status(response).await?;
        // The API answers a deletion with an empty body: the head's success is
        // the confirmation, and nothing more is claimed.
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}
