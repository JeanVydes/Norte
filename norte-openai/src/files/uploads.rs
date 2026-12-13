//! The `OpenAI` Uploads API: a transfer in parts that ends in one File.
//!
//! It is separate from [`OpenAiFiles`] on purpose. The upload resource has its
//! own id, its own expiration and its own lifecycle; only `complete` turns it
//! into a [`norte_core::ProviderFileRef`]. A transport failure during any of
//! these calls is ambiguous, because the provider may have accepted the
//! request, so none of them is retried blindly.

use jiff::Timestamp;
use norte_core::{Error, FileMetadata, FileSource, MimeType, PartReader, Result};
use norte_http::ported::{check_status, read_json};
use norte_http::{
    Body, Endpoint, HttpMethod, HttpRequest, MultipartField, ServiceBinding, encode_path_segment,
};

use super::OpenAiFiles;

/// The largest part the Uploads API accepts.
pub const MAX_PART_BYTES: usize = 64 * 1024 * 1024;

/// A transfer in progress: an id that is not yet a file id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadSession {
    /// The transfer's id, `upload_*`.
    pub id: String,
    /// The filename the completed file will carry.
    pub filename: String,
    /// The bytes the provider expects in total.
    pub bytes: u64,
    /// When the transfer stops being accepted.
    pub expires_at: Option<Timestamp>,
}

/// The `OpenAI` Uploads API, over the shared transport.
#[derive(Clone)]
pub struct OpenAiUploads {
    /// The Files adapter the completed transfer is read through: an upload ends
    /// in one File, and there is one decoder for a File answer.
    files: OpenAiFiles,
}

impl std::fmt::Debug for OpenAiUploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiUploads")
            .field("profile", self.files.service.profile())
            .finish_non_exhaustive()
    }
}

impl OpenAiUploads {
    /// An Uploads client against a validated service binding.
    ///
    /// # Errors
    /// Returns an error when the profile has no valid Uploads route or Files route.
    pub fn new(service: ServiceBinding) -> Result<Self> {
        service.profile().collection_route(Endpoint::Uploads)?;
        Ok(Self {
            files: OpenAiFiles::new(service)?,
        })
    }

    /// Names the namespace of files returned by a completed upload, using the
    /// same opaque, non-secret label as the corresponding Files port.
    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.files = self.files.with_scope(scope);
        self
    }

    /// Starts a transfer of `bytes` named `filename`.
    ///
    /// # Errors
    ///
    /// Returns an error when the provider refuses the creation. A transport
    /// failure here is ambiguous and is not retried.
    pub async fn create(
        &self,
        filename: &str,
        mime: &MimeType,
        purpose: &str,
        bytes: u64,
    ) -> Result<UploadSession> {
        let body = serde_json::json!({
            "filename": filename,
            "mime_type": mime.as_str(),
            "purpose": purpose,
            "bytes": bytes,
        });
        let route = self
            .files
            .service
            .profile()
            .collection_route(Endpoint::Uploads)?;
        let request = HttpRequest::post_json(self.files.service.profile(), route, &body)?;
        let response = self.files.service.transport().send(request).await?;
        let response = check_status(response).await?;
        let value = read_json(response).await?;
        let id = value
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Codec("openai uploads: the transfer carries no id".to_owned()))?;
        Ok(UploadSession {
            id: id.to_owned(),
            filename: filename.to_owned(),
            bytes,
            expires_at: value
                .get("expires_at")
                .and_then(serde_json::Value::as_i64)
                .and_then(|seconds| Timestamp::from_second(seconds).ok()),
        })
    }

    /// Adds one part and returns the id that names it in `complete`.
    ///
    /// # Errors
    ///
    /// Returns an error when the part is larger than [`MAX_PART_BYTES`] or the
    /// provider refuses it.
    pub async fn add_part(&self, session: &UploadSession, bytes: Vec<u8>) -> Result<String> {
        if bytes.len() > MAX_PART_BYTES {
            return Err(Error::LimitExceeded {
                what: "upload part".to_owned(),
                limit: MAX_PART_BYTES,
            });
        }
        let path = self.session_path(&session.id, "parts")?;
        let fields = vec![MultipartField::File {
            name: "data".to_owned(),
            filename: session.filename.clone(),
            mime: "application/octet-stream".to_owned(),
            bytes,
        }];
        let mut request = HttpRequest::on(self.files.service.profile(), HttpMethod::Post, &path)?;
        request.body = Body::Multipart(fields);
        let response = self.files.service.transport().send(request).await?;
        let response = check_status(response).await?;
        let value = read_json(response).await?;
        value
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| Error::Codec("openai uploads: the part carries no id".to_owned()))
    }

    /// Finishes the transfer and returns the file it produced.
    ///
    /// `part_ids` is ordered: the provider concatenates the parts in this
    /// order, not in the order they were sent.
    ///
    /// # Errors
    ///
    /// Returns an error when the provider refuses the completion. It is not
    /// idempotent and is not retried blindly.
    pub async fn complete(
        &self,
        session: &UploadSession,
        part_ids: &[String],
    ) -> Result<FileMetadata> {
        let path = self.session_path(&session.id, "complete")?;
        let body = serde_json::json!({ "part_ids": part_ids });
        let request = HttpRequest::post_json(self.files.service.profile(), &path, &body)?;
        let response = self.files.service.transport().send(request).await?;
        let response = check_status(response).await?;
        let value = read_json(response).await?;
        // The completion answers with the File under `file`. Anything else is
        // not a file: the upload's own id must never be read as one.
        let file = value.get("file").ok_or_else(|| {
            Error::Codec("openai uploads: the completion carries no file".to_owned())
        })?;
        self.files.metadata_of(file)
    }

    /// Cancels a transfer that has not been completed.
    ///
    /// # Errors
    ///
    /// Returns an error when the provider refuses the cancellation.
    pub async fn cancel(&self, session: &UploadSession) -> Result<()> {
        let path = self.session_path(&session.id, "cancel")?;
        let request = HttpRequest::on(self.files.service.profile(), HttpMethod::Post, &path)?;
        let response = self.files.service.transport().send(request).await?;
        check_status(response).await?;
        Ok(())
    }

    fn session_path(&self, id: &str, suffix: &str) -> Result<String> {
        let id = encode_path_segment(id).ok_or_else(|| {
            Error::InvalidInput("openai uploads: empty or traversing upload id".into())
        })?;
        Ok(format!(
            "{}/{id}/{suffix}",
            self.files
                .service
                .profile()
                .collection_route(Endpoint::Uploads)?
        ))
    }

    /// Uploads `source` by parts and completes it, returning the file.
    ///
    /// Memory stays bounded by one part, never by the file: each part is read
    /// from the source, sent, and dropped before the next is read. The source
    /// must know its length, because `create` states the total up front.
    ///
    /// # Errors
    ///
    /// Returns an error when the source cannot be read or the provider refuses
    /// any step. A failure after `create` leaves the transfer to expire on its
    /// own: it is reported, not silently cancelled, because cancelling would
    /// hide that the caller may still be able to complete it.
    pub async fn upload(
        &self,
        filename: &str,
        mime: &MimeType,
        purpose: &str,
        source: FileSource,
    ) -> Result<FileMetadata> {
        let length = source.len().ok_or_else(|| {
            Error::InvalidInput(
                "openai uploads: the transfer needs the total length up front".to_owned(),
            )
        })?;
        let session = self.create(filename, mime, purpose, length).await?;
        let mut parts = PartReader::new(source, MAX_PART_BYTES)?;
        let mut part_ids = Vec::new();
        while let Some(part) = parts.next_part().await? {
            part_ids.push(self.add_part(&session, part).await?);
        }
        self.complete(&session, &part_ids).await
    }
}
