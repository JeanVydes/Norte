//! The `OpenAI` Files API, as a [provider-file port](norte_core::ProviderFiles).
//!
//! Two related APIs live here. Files ([`OpenAiFiles`]) manages whole files:
//! upload, metadata, listing, content and deletion. Uploads
//! ([`OpenAiUploads`]) is a transfer API: it accepts parts and, once completed,
//! produces the File. An `upload_id` is not a `file_id`, so the two are separate
//! types and a transfer is never mistaken for the file it will become.

mod operations;
mod uploads;

mod metadata;
use norte_core::{Error, FileCapabilities, FileOperation, Result, UploadMode};
use norte_http::{Endpoint, HttpMethod, HttpRequest, ServiceBinding, encode_path_segment};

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
