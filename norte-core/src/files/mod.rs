//! The provider-file capability: remote files managed by a provider's API,
//! independent of inference, embeddings and media.
//!
//! A file can exist at a provider without being attached to any model,
//! message, session or modality: a document for generation, an image for
//! vision, a JSONL input for native batching, a fine-tuning dataset, a tool
//! artifact. The port therefore speaks about files, not about media, and
//! [`crate::media_adapter::MediaAdapter`] is one consumer of it.
//!
//! References identify remote objects; metadata describes them. FileCapabilities
//! describe supported file operations, and the provider port performs listing and
//! byte transfers. See [`crate::files::ProviderFiles`].

pub mod capability;
pub mod listing;
pub mod metadata;
pub mod port;
pub mod reference;
mod sized_stream;
pub mod transfer;
pub use sized_stream::SizedFileStream;

mod parts;

pub use capability::{FileCapabilities, FileCapabilitiesBuilder, FileOperation, UploadMode};
pub use listing::{FileCursor, FileListRequest, FilePage};
pub use metadata::{
    ChecksumAlgorithm, FileChecksum, FileMetadata, FileOrigin, FileState, reported_digest,
};
pub use parts::PartReader;
pub use port::ProviderFiles;
pub use reference::ProviderFileRef;
pub use transfer::{FileDeleteResult, FileDownload, FileExpiration, FileSource, FileUploadRequest};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::ProviderId;

    fn provider() -> ProviderId {
        ProviderId::new("openai").expect("provider")
    }

    #[test]
    fn a_reference_round_trips_with_and_without_a_scope() {
        let plain = ProviderFileRef::new(provider(), "file-1");
        let scoped = plain.clone().with_scope("production-europe");
        for reference in [plain, scoped] {
            let json = serde_json::to_string(&reference).expect("serializes");
            let back: ProviderFileRef = serde_json::from_str(&json).expect("reads back");
            assert_eq!(back, reference);
        }
    }

    #[test]
    fn an_absent_field_is_not_a_default_value() {
        let metadata = FileMetadata::new(ProviderFileRef::new(provider(), "file-1"));
        assert_eq!(metadata.size_bytes, None);
        assert_eq!(metadata.downloadable, None);
        assert_eq!(metadata.expires_at, None);
        assert!(!metadata.is_expired(jiff::Timestamp::now()));
    }

    #[test]
    fn persisted_rfc3339_expiry_keeps_its_instant_and_fraction() {
        let json = serde_json::json!({
            "reference": ProviderFileRef::new(provider(), "fixture"),
            "expires_at": "2025-06-18T14:34:56.123456789+02:00"
        });
        let metadata: crate::MediaFile =
            serde_json::from_value(json).expect("old RFC 3339 wire shape");
        let boundary: jiff::Timestamp = "2025-06-18T12:34:56.123456789Z".parse().expect("instant");
        assert_eq!(metadata.expires_at, Some(boundary));
        assert!(metadata.is_expired(boundary));
        assert_eq!(
            serde_json::to_value(metadata).expect("wire")["expires_at"],
            "2025-06-18T12:34:56.123456789Z"
        );
    }

    #[test]
    fn capabilities_are_checked_before_a_call() {
        let capabilities = FileCapabilities::builder()
            .operation(FileOperation::Upload)
            .upload_mode(UploadMode::SingleRequest)
            .build()
            .expect("consistent upload capability");
        assert!(
            capabilities
                .check(FileOperation::Upload, &provider())
                .is_ok()
        );
        let error = capabilities
            .check(FileOperation::List, &provider())
            .expect_err("not declared");
        assert!(matches!(error, crate::Error::Unsupported { .. }));
    }

    #[test]
    fn file_capability_builder_and_deserializer_share_validation() {
        for capabilities in [
            FileCapabilities::builder()
                .operation(FileOperation::Upload)
                .upload_mode(UploadMode::SingleRequest)
                .max_file_bytes(0)
                .build(),
            FileCapabilities::builder()
                .operation(FileOperation::Upload)
                .upload_mode(UploadMode::SingleRequest)
                .max_file_bytes(10)
                .max_single_upload_bytes(11)
                .build(),
            FileCapabilities::builder()
                .operation(FileOperation::Upload)
                .max_file_bytes(10)
                .build(),
            FileCapabilities::builder()
                .operation(FileOperation::Register)
                .upload_mode(UploadMode::SingleRequest)
                .build(),
        ] {
            assert!(matches!(capabilities, Err(crate::Error::InvalidInput(_))));
        }

        for value in [
            serde_json::json!({"max_file_bytes": 0}),
            serde_json::json!({"operations": ["upload"]}),
            serde_json::json!({"upload_modes": ["single_request"]}),
            serde_json::json!({"operations": ["register"]}),
            serde_json::json!({"supports_external_registration": true}),
            serde_json::json!({
                "operations": ["upload"],
                "upload_modes": ["single_request"],
                "max_file_bytes": 10,
                "max_single_upload_bytes": 11
            }),
        ] {
            assert!(serde_json::from_value::<FileCapabilities>(value).is_err());
        }

        let capabilities = FileCapabilities::builder()
            .operation(FileOperation::Upload)
            .upload_mode(UploadMode::SingleRequest)
            .max_file_bytes(10)
            .max_single_upload_bytes(10)
            .external_registration()
            .build()
            .expect("consistent file contract");
        assert!(capabilities.supports(FileOperation::Register));
        assert!(capabilities.supports_external_registration());
        let encoded = serde_json::to_value(&capabilities).expect("serialized descriptor");
        let decoded: FileCapabilities =
            serde_json::from_value(encoded).expect("validated descriptor");
        assert_eq!(decoded, capabilities);
    }

    #[test]
    fn a_page_keeps_its_cursor_opaque() {
        let page = FilePage::new(Vec::new(), Some(FileCursor::new("opaque token")));
        assert_eq!(
            page.next_cursor.as_ref().map(FileCursor::as_str),
            Some("opaque token")
        );
    }
}
