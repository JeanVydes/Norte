//! The provider-file port and what it moves.

use crate::error::Result;
use crate::files::{
    FileCapabilities, FileDeleteResult, FileDownload, FileListRequest, FileMetadata, FilePage,
    FileUploadRequest, ProviderFileRef,
};

/// Remote files managed by a provider's API.
///
/// It is a capability of the provider, not of a model: one adapter serves
/// generation, embeddings, native batching and media without knowing any of
/// their contracts. Implementations must declare in
/// [`capabilities`](Self::capabilities) what they actually do, and refuse the
/// rest with [`Error::Unsupported`](crate::Error::Unsupported) rather than
/// pretending.
#[async_trait::async_trait]
pub trait ProviderFiles: Send + Sync {
    /// What this adapter can do.
    fn capabilities(&self) -> &FileCapabilities;

    /// Verifies the port can address the provider and scope of a stored file.
    /// Ports that own a concrete namespace should override this; the default
    /// leaves validation to custom ports that select a namespace per request.
    ///
    /// # Errors
    ///
    /// Returns an error for references outside the port's configured namespace.
    fn validate_reference(&self, _reference: &ProviderFileRef) -> Result<()> {
        Ok(())
    }

    /// Sends a file and returns the reference the provider assigned.
    ///
    /// This operation has an external effect: a transport failure does not
    /// mean no file was created, so an implementation must not retry it
    /// blindly.
    ///
    /// # Errors
    ///
    /// Returns an error when the operation is unsupported, the bytes cannot be
    /// read, or the provider refuses the upload.
    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata>;

    /// Reads a file's content.
    ///
    /// # Errors
    ///
    /// Returns an error when the operation is unsupported, the file is absent,
    /// expired or not downloadable.
    async fn download(&self, reference: &ProviderFileRef) -> Result<FileDownload>;

    /// Reads a file's metadata.
    ///
    /// # Errors
    ///
    /// Returns an error when the operation is unsupported or the file is
    /// absent.
    async fn retrieve(&self, reference: &ProviderFileRef) -> Result<FileMetadata>;

    /// Enumerates files, one page at a time.
    ///
    /// # Errors
    ///
    /// Returns an error when the operation is unsupported or the provider
    /// refuses the filter.
    async fn list(&self, request: FileListRequest) -> Result<FilePage>;

    /// Removes a file.
    ///
    /// # Errors
    ///
    /// Returns an error when the operation is unsupported or the file is
    /// absent.
    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult>;
}
