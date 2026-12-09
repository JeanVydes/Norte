//! What a files adapter can do.

use crate::error::{Error, Result};
use crate::id::ProviderId;

/// One operation a files adapter may offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum FileOperation {
    /// Sending bytes and receiving a reference.
    Upload,
    /// Reading a file's content back.
    Download,
    /// Reading a file's metadata.
    Retrieve,
    /// Enumerating files.
    List,
    /// Removing a file.
    Delete,
    /// Registering an object that already exists in external storage, without
    /// copying its bytes.
    Register,
}

/// How an upload's bytes are transferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum UploadMode {
    /// One request carries the whole file.
    SingleRequest,
    /// Several requests each carry a part, and a final request names the parts
    /// in order.
    MultipartSession,
    /// One session accepts bytes at offsets, and can continue from the last
    /// confirmed offset.
    ResumableSession,
}

/// What one adapter can do.
///
/// These are capabilities of the adapter and its wire, not of an account or a
/// single file: whether *this* file is downloadable is
/// [`FileMetadata::downloadable`](crate::FileMetadata::downloadable), and what a credential may do is answered by
/// the provider when the call is made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileCapabilities {
    /// The operations the adapter implements.
    pub operations: std::collections::BTreeSet<FileOperation>,
    /// The transfer modes it can drive.
    pub upload_modes: std::collections::BTreeSet<UploadMode>,
    /// The largest file it will accept, where the wire states one.
    pub max_file_bytes: Option<u64>,
    /// The largest single-request upload.
    pub max_single_upload_bytes: Option<u64>,
    /// The largest part of a multipart upload.
    pub max_part_bytes: Option<u64>,
    /// Whether it reports an expiration.
    pub supports_expiration: bool,
    /// Whether the wire takes a purpose on upload.
    pub supports_purpose: bool,
    /// Whether it can register an external object.
    pub supports_external_registration: bool,
}

impl FileCapabilities {
    /// Empty capabilities.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares a whole capability set at once, for an adapter that knows its
    /// wire's shape when it is built.
    #[must_use]
    pub fn with_operations(mut self, operations: impl IntoIterator<Item = FileOperation>) -> Self {
        self.operations.extend(operations);
        self
    }

    /// Declares the transfer modes at once.
    #[must_use]
    pub fn with_upload_modes(mut self, modes: impl IntoIterator<Item = UploadMode>) -> Self {
        self.upload_modes.extend(modes);
        self
    }

    /// States the largest file, single upload and part, where the wire does.
    #[must_use]
    pub fn with_limits(
        mut self,
        max_file_bytes: Option<u64>,
        max_single_upload_bytes: Option<u64>,
        max_part_bytes: Option<u64>,
    ) -> Self {
        self.max_file_bytes = max_file_bytes;
        self.max_single_upload_bytes = max_single_upload_bytes;
        self.max_part_bytes = max_part_bytes;
        self
    }

    /// Declares the optional features the wire has.
    #[must_use]
    pub fn with_features(
        mut self,
        supports_expiration: bool,
        supports_purpose: bool,
        supports_external_registration: bool,
    ) -> Self {
        self.supports_expiration = supports_expiration;
        self.supports_purpose = supports_purpose;
        self.supports_external_registration = supports_external_registration;
        self
    }

    /// Whether `operation` is offered.
    #[must_use]
    pub fn supports(&self, operation: FileOperation) -> bool {
        self.operations.contains(&operation)
    }

    /// Declares `operation`.
    #[must_use]
    pub fn with_operation(mut self, operation: FileOperation) -> Self {
        self.operations.insert(operation);
        self
    }

    /// Declares `mode`.
    #[must_use]
    pub fn with_upload_mode(mut self, mode: UploadMode) -> Self {
        self.upload_modes.insert(mode);
        self
    }

    /// Fails unless `operation` is declared.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unsupported`] naming the operation and the provider.
    pub fn check(&self, operation: FileOperation, provider: &ProviderId) -> Result<()> {
        if self.supports(operation) {
            Ok(())
        } else {
            Err(Error::Unsupported {
                what: format!("file operation {operation:?}"),
                provider: provider.clone(),
            })
        }
    }
}
