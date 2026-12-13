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

mod metadata;
use norte_core::{
    Error, FileCapabilities, FileCursor, FileDeleteResult, FileDownload, FileListRequest,
    FileMetadata, FileOperation, FilePage, FileUploadRequest, MimeType, ProviderFileRef,
    ProviderFiles, Result, UploadMode,
};
use norte_http::ported::{check_status, read_json};
use norte_http::{Endpoint, HttpMethod, HttpRequest, ServiceBinding, encode_path_segment};

pub use upload::UploadProtocol;

/// The `Google` Gemini Files API as a [provider-file port](norte_core::ProviderFiles).
///
/// The profile's base `URL` is the API root, `.../v1beta`, the shape the
/// [`presets::generate_content`](crate::presets::generate_content) surface fixes. Uploads
/// start at `.../upload/v1beta/files`, which the start request derives from it.
#[derive(Clone)]
pub struct GeminiFiles {
    service: ServiceBinding,
    capabilities: FileCapabilities,
    scope: Option<String>,
}

impl std::fmt::Debug for GeminiFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiFiles")
            .field("profile", self.service.profile())
            .finish_non_exhaustive()
    }
}

impl GeminiFiles {
    /// A Files port against a validated service binding.
    ///
    /// # Errors
    /// Returns an error when the profile uses another wire family or has no valid Files or Uploads route.
    pub fn new(service: ServiceBinding) -> Result<Self> {
        service
            .profile()
            .validate_wire_family(&[crate::WIRE_FILES])?;
        service.profile().collection_route(Endpoint::Files)?;
        service.profile().endpoint_from_origin(Endpoint::Uploads)?;
        Ok(Self {
            service,
            scope: None,
            capabilities: FileCapabilities::builder()
                .operations([
                    FileOperation::Upload,
                    FileOperation::Download,
                    FileOperation::Retrieve,
                    FileOperation::List,
                    FileOperation::Delete,
                ])
                .upload_mode(UploadMode::ResumableSession)
                .expiration()
                .build()?,
        })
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
    pub fn service(&self) -> &ServiceBinding {
        &self.service
    }

    fn file_path(&self, id: &str, suffix: &str) -> Result<String> {
        let id = id
            .strip_prefix("files/")
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                Error::InvalidInput("gemini files: expected a files/{id} resource name".into())
            })?;
        let id = encode_path_segment(id).ok_or_else(|| {
            Error::InvalidInput("gemini files: empty or traversing file id".into())
        })?;
        Ok(format!(
            "{}/{id}{suffix}",
            self.service.profile().collection_route(Endpoint::Files)?
        ))
    }
}

#[async_trait::async_trait]
impl ProviderFiles for GeminiFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    fn validate_reference(&self, reference: &ProviderFileRef) -> Result<()> {
        reference.validate_owner(self.service.profile().provider(), self.scope.as_deref())
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        self.capabilities
            .check(FileOperation::Upload, self.service.profile().provider())?;
        // The start request consumes the request and hands the source back:
        // nothing that is not `Sync` is held across the await.
        let (protocol, source) = UploadProtocol::start(
            self.service.profile(),
            self.service.transport().as_ref(),
            request,
        )
        .await?;
        let value = protocol
            .send(self.service.transport().as_ref(), source)
            .await?;
        self.metadata_of(&value)
    }

    async fn download(&self, reference: &ProviderFileRef) -> Result<FileDownload> {
        self.capabilities
            .check(FileOperation::Download, self.service.profile().provider())?;
        self.validate_reference(reference)?;
        // The administrative name addresses the resource; `alt=media` asks for
        // its bytes rather than its metadata.
        let path = self.file_path(&reference.id, ":download?alt=media")?;
        let request = HttpRequest::on(self.service.profile(), HttpMethod::Get, &path)?;
        let response = self.service.transport().send(request).await?;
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
            .check(FileOperation::Retrieve, self.service.profile().provider())?;
        self.validate_reference(reference)?;
        let path = self.file_path(&reference.id, "")?;
        let request = HttpRequest::on(self.service.profile(), HttpMethod::Get, &path)?;
        let response = self.service.transport().send(request).await?;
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
            .check(FileOperation::List, self.service.profile().provider())?;
        // The filter is not applied to one page locally: a page holds ten
        // entries of the whole collection, so filtering it would silently hide
        // files that a later page holds.
        if request.purpose.is_some() {
            return Err(Error::Unsupported {
                what: "a purpose filter on a gemini file listing".to_owned(),
                provider: self.service.profile().provider().clone(),
            });
        }
        let collection = self.service.profile().collection_route(Endpoint::Files)?;
        let mut url = self.service.profile().endpoint(collection)?;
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
            .service
            .transport()
            .send(
                HttpRequest::on(self.service.profile(), HttpMethod::Get, collection)?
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
            .check(FileOperation::Delete, self.service.profile().provider())?;
        self.validate_reference(reference)?;
        let path = self.file_path(&reference.id, "")?;
        let request = HttpRequest::on(self.service.profile(), HttpMethod::Delete, &path)?;
        let response = self.service.transport().send(request).await?;
        check_status(response).await?;
        // The API answers a deletion with an empty body: the head's success is
        // the confirmation, and nothing more is claimed.
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}
