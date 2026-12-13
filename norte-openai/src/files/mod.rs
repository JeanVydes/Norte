//! The `OpenAI` Files API, as a [provider-file port](norte_core::ProviderFiles).
//!
//! Two related APIs live here. Files ([`OpenAiFiles`]) manages whole files:
//! upload, metadata, listing, content and deletion. Uploads
//! ([`OpenAiUploads`]) is a transfer API: it accepts parts and, once completed,
//! produces the File. An `upload_id` is not a `file_id`, so the two are separate
//! types and a transfer is never mistaken for the file it will become.

mod uploads;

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

pub use uploads::{MAX_PART_BYTES, OpenAiUploads, UploadSession};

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
    service: ServiceBinding,
    capabilities: FileCapabilities,
    scope: Option<String>,
}

impl std::fmt::Debug for OpenAiFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiFiles")
            .field("profile", self.service.profile())
            .finish_non_exhaustive()
    }
}

impl OpenAiFiles {
    /// A Files port against a validated service binding.
    ///
    /// # Errors
    /// Returns an error when the profile has no valid Files collection route.
    pub fn new(service: ServiceBinding) -> Result<Self> {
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
                .purpose()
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

    fn request(&self, method: HttpMethod, path: &str) -> Result<HttpRequest> {
        HttpRequest::on(self.service.profile(), method, path)
    }

    fn file_path(&self, id: &str, suffix: &str) -> Result<String> {
        let id = encode_path_segment(id).ok_or_else(|| {
            Error::InvalidInput("openai files: empty or traversing file id".into())
        })?;
        Ok(format!(
            "{}/{id}{suffix}",
            self.service.profile().collection_route(Endpoint::Files)?
        ))
    }
}

#[async_trait::async_trait]
impl ProviderFiles for OpenAiFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    fn validate_reference(&self, reference: &ProviderFileRef) -> Result<()> {
        reference.validate_owner(self.service.profile().provider(), self.scope.as_deref())
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        self.capabilities
            .check(FileOperation::Upload, self.service.profile().provider())?;
        let mime = request.mime.clone();
        let filename = request.filename.clone();
        let purpose = request
            .purpose
            .clone()
            .unwrap_or_else(|| DEFAULT_PURPOSE.to_owned());
        let expiration = request.expiration;
        match expiration {
            Some(FileExpiration::After(duration))
                if duration.subsec_nanos() != 0
                    || !(3_600..=2_592_000).contains(&duration.as_secs()) =>
            {
                return Err(Error::InvalidInput(
                    "openai files: expiration must be 3600–2592000 whole seconds".to_owned(),
                ));
            }
            Some(FileExpiration::Never) if purpose == "batch" => {
                return Err(Error::Unsupported {
                    what: "permanent batch file retention".to_owned(),
                    provider: self.service.profile().provider().clone(),
                });
            }
            _ => {}
        }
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
        let collection = self.service.profile().collection_route(Endpoint::Files)?;
        let mut request = self.request(HttpMethod::Post, collection)?;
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
        let mut request = HttpRequest::on(self.service.profile(), HttpMethod::Get, &path)?;
        "application/octet-stream".clone_into(&mut request.accept);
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
            .send(self.request(HttpMethod::Get, &path)?)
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
        let collection = self.service.profile().collection_route(Endpoint::Files)?;
        let mut url = self.service.profile().endpoint(collection)?;
        for (name, value) in [
            ("limit", request.limit.map(|limit| limit.to_string())),
            ("purpose", request.purpose.clone()),
            (
                "after",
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
                self.request(HttpMethod::Get, collection)?
                    .with_url(url.as_str())?,
            )
            .await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        let files = body
            .get("data")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| Error::Codec("openai files: expected data array".to_owned()))?
            .iter()
            .map(|entry| self.metadata_of(entry))
            .collect::<Result<Vec<_>>>()?;
        let next_cursor = match body.get("has_more") {
            Some(serde_json::Value::Bool(true)) => Some(FileCursor::new(
                body.get("last_id")
                    .and_then(serde_json::Value::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| {
                        Error::Codec("openai files: a non-final page needs last_id".to_owned())
                    })?,
            )),
            Some(serde_json::Value::Bool(false)) | None => None,
            _ => {
                return Err(Error::Codec(
                    "openai files: expected boolean has_more".to_owned(),
                ));
            }
        };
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
            .send(self.request(HttpMethod::Delete, &path)?)
            .await?;
        let response = check_status(response).await?;
        let body = read_json(response).await?;
        if body.get("id").and_then(serde_json::Value::as_str) != Some(&reference.id) {
            return Err(Error::Codec(
                "openai files: deletion confirmed a different file".to_owned(),
            ));
        }
        let deleted = body
            .get("deleted")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| {
                Error::Codec("openai files: missing deletion confirmation".to_owned())
            })?;
        Ok(FileDeleteResult::new(reference.clone(), deleted))
    }
}
