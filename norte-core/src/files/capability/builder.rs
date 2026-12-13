//! Builder for host-declared file protocol capabilities.
use std::collections::BTreeSet;

use super::{FileCapabilities, FileOperation, Result, UploadMode};

/// Builder for the capabilities of a file adapter's protocol surface.
#[derive(Clone, Debug)]
pub struct FileCapabilitiesBuilder {
    capabilities: FileCapabilities,
}

impl Default for FileCapabilitiesBuilder {
    fn default() -> Self {
        Self {
            capabilities: FileCapabilities {
                operations: BTreeSet::default(),
                upload_modes: BTreeSet::default(),
                max_file_bytes: None,
                max_single_upload_bytes: None,
                max_part_bytes: None,
                supports_expiration: false,
                supports_purpose: false,
                supports_external_registration: false,
            },
        }
    }
}

impl FileCapabilitiesBuilder {
    /// Adds one implemented file operation.
    #[must_use]
    pub fn operation(mut self, operation: FileOperation) -> Self {
        self.capabilities.operations.insert(operation);
        if operation == FileOperation::Register {
            self.capabilities.supports_external_registration = true;
        }
        self
    }

    /// Adds each implemented file operation.
    #[must_use]
    pub fn operations(mut self, operations: impl IntoIterator<Item = FileOperation>) -> Self {
        for operation in operations {
            self = self.operation(operation);
        }
        self
    }

    /// Adds one implemented upload mode.
    #[must_use]
    pub fn upload_mode(mut self, mode: UploadMode) -> Self {
        self.capabilities.upload_modes.insert(mode);
        self
    }

    /// Adds each implemented upload mode.
    #[must_use]
    pub fn upload_modes(mut self, modes: impl IntoIterator<Item = UploadMode>) -> Self {
        self.capabilities.upload_modes.extend(modes);
        self
    }

    /// Sets the protocol's maximum whole-file size, when known.
    #[must_use]
    pub fn max_file_bytes(mut self, bytes: u64) -> Self {
        self.capabilities.max_file_bytes = Some(bytes);
        self
    }

    /// Sets the protocol's maximum size for one upload request.
    #[must_use]
    pub fn max_single_upload_bytes(mut self, bytes: u64) -> Self {
        self.capabilities.max_single_upload_bytes = Some(bytes);
        self
    }

    /// Sets the protocol's maximum size for one multipart upload part.
    #[must_use]
    pub fn max_part_bytes(mut self, bytes: u64) -> Self {
        self.capabilities.max_part_bytes = Some(bytes);
        self
    }

    /// Declares that upload responses report expiration values.
    #[must_use]
    pub fn expiration(mut self) -> Self {
        self.capabilities.supports_expiration = true;
        self
    }

    /// Declares that upload requests accept a purpose.
    #[must_use]
    pub fn purpose(mut self) -> Self {
        self.capabilities.supports_purpose = true;
        self
    }

    /// Declares that external object registration is implemented.
    #[must_use]
    pub fn external_registration(mut self) -> Self {
        self.capabilities.supports_external_registration = true;
        self.capabilities.operations.insert(FileOperation::Register);
        self
    }

    /// Validates and finishes the capability declaration.
    ///
    /// # Errors
    ///
    /// Returns an error when operations conflict with upload modes or
    /// provider-declared upload options.
    pub fn build(self) -> Result<FileCapabilities> {
        self.capabilities.validate()?;
        Ok(self.capabilities)
    }
}
