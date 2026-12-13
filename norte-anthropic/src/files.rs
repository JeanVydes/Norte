//! The `Anthropic` Files API, as a [provider-file port](norte_core::ProviderFiles).
//!
//! The Files API is not the Messages API: it has its own version header, its
//! own metadata, and its own rule about what can be downloaded. The profile
//! carries the `anthropic-version` the API requires; [`crate::files::FILES_API_VERSION`] is
//! the contract this adapter is written against, and a profile that names
//! another version is a profile whose answers this adapter does not promise to
//! read.

mod metadata;
use norte_core::{
    Error, FileCapabilities, FileCursor, FileDeleteResult, FileDownload, FileExpiration,
    FileListRequest, FileMetadata, FileOperation, FilePage, FileUploadRequest, MimeType,
    ProviderFileRef, ProviderFiles, Result, UploadMode,
};
use norte_http::ported::{check_status, read_json};
use norte_http::{
    Body, Endpoint, HttpMethod, HttpRequest, MultipartField, ServiceBinding, encode_path_segment,
};

/// Maximum bytes of a single upload (500 MB).
const MAX_FILE_BYTES: u64 = 500_000_000;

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
    service: ServiceBinding,
    capabilities: FileCapabilities,
    scope: Option<String>,
}

impl std::fmt::Debug for AnthropicFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicFiles")
            .field("profile", self.service.profile())
            .finish_non_exhaustive()
    }
}

impl AnthropicFiles {
    /// A Files port against a validated service binding.
    ///
    /// # Errors
    /// Returns an error when the profile uses another wire family or has no valid Files route.
    pub fn new(service: ServiceBinding) -> Result<Self> {
        service
            .profile()
            .validate_wire_family(&[crate::WIRE_FILES])?;
        service.profile().collection_route(Endpoint::Files)?;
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
                .upload_mode(UploadMode::SingleRequest)
                .max_file_bytes(MAX_FILE_BYTES)
                .max_single_upload_bytes(MAX_FILE_BYTES)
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
        let id = encode_path_segment(id).ok_or_else(|| {
            Error::InvalidInput("anthropic files: empty or traversing file id".into())
        })?;
        Ok(format!(
            "{}/{id}{suffix}",
            self.service.profile().collection_route(Endpoint::Files)?
        ))
    }
}

#[async_trait::async_trait]
impl ProviderFiles for AnthropicFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    fn validate_reference(&self, reference: &ProviderFileRef) -> Result<()> {
        reference.validate_owner(self.service.profile().provider(), self.scope.as_deref())
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        self.capabilities
            .check(FileOperation::Upload, self.service.profile().provider())?;
        if request.purpose.is_some() {
            return Err(Error::Unsupported {
                what: "an upload purpose on an anthropic file".to_owned(),
                provider: self.service.profile().provider().clone(),
            });
        }
        let filename = request.filename.clone();
        let mime = request.mime.clone();
        let expiration = request.expiration;
        let bytes = request
            .bytes_with_limit(usize::try_from(MAX_FILE_BYTES).unwrap_or(usize::MAX))
            .await?;
        let mut fields = vec![MultipartField::File {
            name: "file".to_owned(),
            filename,
            mime: mime.as_str().to_owned(),
            bytes,
        }];
        if let Some(FileExpiration::After(duration)) = expiration {
            let seconds = duration.as_secs();
            if duration.subsec_nanos() != 0
                || !(MIN_EXPIRATION_SECONDS..=MAX_EXPIRATION_SECONDS).contains(&seconds)
            {
                return Err(Error::InvalidInput(format!(
                    "anthropic files: expires_in_seconds must be between {MIN_EXPIRATION_SECONDS} and {MAX_EXPIRATION_SECONDS}, got {seconds}"
                )));
            }
            fields.push(MultipartField::Text {
                name: "expires_in_seconds".to_owned(),
                value: seconds.to_string(),
            });
        }
        let collection = self.service.profile().collection_route(Endpoint::Files)?;
        let mut request = HttpRequest::on(self.service.profile(), HttpMethod::Post, collection)?;
        request.body = Body::Multipart(fields);
        let response = self.service.transport().send(request).await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        self.metadata_of(&body)
    }

    async fn download(&self, reference: &ProviderFileRef) -> Result<FileDownload> {
        self.capabilities
            .check(FileOperation::Download, self.service.profile().provider())?;
        self.validate_reference(reference)?;
        let path = self.file_path(&reference.id, "/content")?;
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
        let response = self
            .service
            .transport()
            .send(HttpRequest::on(
                self.service.profile(),
                HttpMethod::Get,
                &path,
            )?)
            .await?;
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
        // The filter is not applied to one page locally: a page holds twenty
        // entries of the whole collection, so filtering it would silently hide
        // files that a later page holds.
        if request.purpose.is_some() {
            return Err(Error::Unsupported {
                what: "a purpose filter on an anthropic file listing".to_owned(),
                provider: self.service.profile().provider().clone(),
            });
        }
        let collection = self.service.profile().collection_route(Endpoint::Files)?;
        let mut url = self.service.profile().endpoint(collection)?;
        for (name, value) in [
            ("limit", request.limit.map(|limit| limit.to_string())),
            (
                "page",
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
        let files = body
            .get("data")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| Error::Codec("anthropic files: expected data array".to_owned()))?
            .iter()
            .map(|entry| self.metadata_of(entry))
            .collect::<Result<Vec<_>>>()?;
        let next_cursor = body
            .get("next_page")
            .and_then(serde_json::Value::as_str)
            .map(FileCursor::new);
        Ok(FilePage::new(files, next_cursor))
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        self.capabilities
            .check(FileOperation::Delete, self.service.profile().provider())?;
        self.validate_reference(reference)?;
        let path = self.file_path(&reference.id, "")?;
        let response = self
            .service
            .transport()
            .send(HttpRequest::on(
                self.service.profile(),
                HttpMethod::Delete,
                &path,
            )?)
            .await?;
        check_status(response).await?;
        // The API answers a deletion with no body: the head's success is the
        // confirmation, and nothing more is claimed.
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}
