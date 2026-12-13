//! What a files adapter can do.

use std::collections::BTreeSet;

use crate::error::{Error, Result};
use crate::id::ProviderId;
use serde::{Deserialize, Serialize};

/// One operation a files adapter may offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FileCapabilities {
    /// The operations the adapter implements.
    #[serde(default)]
    operations: std::collections::BTreeSet<FileOperation>,
    /// The transfer modes it can drive.
    #[serde(default)]
    upload_modes: std::collections::BTreeSet<UploadMode>,
    /// The largest file it will accept, where the wire states one.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_file_bytes: Option<u64>,
    /// The largest single-request upload.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_single_upload_bytes: Option<u64>,
    /// The largest part of a multipart upload.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_part_bytes: Option<u64>,
    /// Whether it reports an expiration.
    #[serde(default)]
    supports_expiration: bool,
    /// Whether the wire takes a purpose on upload.
    #[serde(default)]
    supports_purpose: bool,
    /// Whether it can register an external object.
    #[serde(default)]
    supports_external_registration: bool,
}

impl<'de> Deserialize<'de> for FileCapabilities {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Descriptor {
            #[serde(default)]
            operations: std::collections::BTreeSet<FileOperation>,
            #[serde(default)]
            upload_modes: std::collections::BTreeSet<UploadMode>,
            #[serde(default)]
            max_file_bytes: Option<u64>,
            #[serde(default)]
            max_single_upload_bytes: Option<u64>,
            #[serde(default)]
            max_part_bytes: Option<u64>,
            #[serde(default)]
            supports_expiration: bool,
            #[serde(default)]
            supports_purpose: bool,
            #[serde(default)]
            supports_external_registration: bool,
        }

        let value = Descriptor::deserialize(deserializer)?;
        let capabilities = Self {
            operations: value.operations,
            upload_modes: value.upload_modes,
            max_file_bytes: value.max_file_bytes,
            max_single_upload_bytes: value.max_single_upload_bytes,
            max_part_bytes: value.max_part_bytes,
            supports_expiration: value.supports_expiration,
            supports_purpose: value.supports_purpose,
            supports_external_registration: value.supports_external_registration,
        };
        capabilities.validate().map_err(serde::de::Error::custom)?;
        Ok(capabilities)
    }
}

impl FileCapabilities {
    /// Starts a builder for one file adapter's declared wire capabilities.
    #[must_use]
    pub fn builder() -> FileCapabilitiesBuilder {
        FileCapabilitiesBuilder::default()
    }

    /// Operations implemented by this adapter.
    #[must_use]
    pub fn operations(&self) -> &std::collections::BTreeSet<FileOperation> {
        &self.operations
    }

    /// Upload transfer modes implemented by this adapter.
    #[must_use]
    pub fn upload_modes(&self) -> &std::collections::BTreeSet<UploadMode> {
        &self.upload_modes
    }

    /// Maximum file size, where the protocol defines one.
    #[must_use]
    pub fn max_file_bytes(&self) -> Option<u64> {
        self.max_file_bytes
    }

    /// Maximum bytes in one non-multipart upload.
    #[must_use]
    pub fn max_single_upload_bytes(&self) -> Option<u64> {
        self.max_single_upload_bytes
    }

    /// Maximum bytes in one multipart part.
    #[must_use]
    pub fn max_part_bytes(&self) -> Option<u64> {
        self.max_part_bytes
    }

    /// Whether this adapter reports expiration values.
    #[must_use]
    pub fn supports_expiration(&self) -> bool {
        self.supports_expiration
    }

    /// Whether this adapter accepts an upload purpose.
    #[must_use]
    pub fn supports_purpose(&self) -> bool {
        self.supports_purpose
    }

    /// Whether this adapter can register existing external objects.
    #[must_use]
    pub fn supports_external_registration(&self) -> bool {
        self.supports_external_registration
    }

    /// Whether `operation` is offered.
    #[must_use]
    pub fn supports(&self, operation: FileOperation) -> bool {
        self.operations.contains(&operation)
    }

    fn validate(&self) -> Result<()> {
        for (name, value) in [
            ("max_file_bytes", self.max_file_bytes),
            ("max_single_upload_bytes", self.max_single_upload_bytes),
            ("max_part_bytes", self.max_part_bytes),
        ] {
            if value == Some(0) {
                return Err(Error::InvalidInput(format!(
                    "{name} must be greater than zero"
                )));
            }
        }

        let upload = self.operations.contains(&FileOperation::Upload);
        let register = self.operations.contains(&FileOperation::Register);
        if upload == self.upload_modes.is_empty() {
            return Err(Error::InvalidInput(
                "upload operation and upload modes must be declared together".into(),
            ));
        }
        if register != self.supports_external_registration {
            return Err(Error::InvalidInput(
                "register operation and external-registration support must agree".into(),
            ));
        }
        if (self.supports_expiration || self.supports_purpose) && !upload {
            return Err(Error::InvalidInput(
                "expiration and purpose support require the upload operation".into(),
            ));
        }
        if (self.max_file_bytes.is_some()
            || self.max_single_upload_bytes.is_some()
            || self.max_part_bytes.is_some())
            && !upload
        {
            return Err(Error::InvalidInput(
                "upload size limits require the upload operation".into(),
            ));
        }
        if self.max_single_upload_bytes.is_some()
            && !self.upload_modes.contains(&UploadMode::SingleRequest)
        {
            return Err(Error::InvalidInput(
                "max_single_upload_bytes requires single_request upload mode".into(),
            ));
        }
        if self.max_part_bytes.is_some()
            && !self.upload_modes.contains(&UploadMode::MultipartSession)
        {
            return Err(Error::InvalidInput(
                "max_part_bytes requires multipart_session upload mode".into(),
            ));
        }
        if let (Some(single), Some(file)) = (self.max_single_upload_bytes, self.max_file_bytes) {
            if single > file {
                return Err(Error::InvalidInput(
                    "max_single_upload_bytes cannot exceed max_file_bytes".into(),
                ));
            }
        }
        if let (Some(part), Some(file)) = (self.max_part_bytes, self.max_file_bytes) {
            if part > file {
                return Err(Error::InvalidInput(
                    "max_part_bytes cannot exceed max_file_bytes".into(),
                ));
            }
        }
        Ok(())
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
