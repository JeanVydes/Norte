//! The provider-file capability: remote files managed by a provider's API,
//! independent of inference, embeddings and media.
//!
//! A file can exist at a provider without being attached to any model,
//! message, session or modality: a document for generation, an image for
//! vision, a JSONL input for native batching, a fine-tuning dataset, a tool
//! artifact. The port therefore speaks about files, not about media, and
//! [`MediaAdapter`](crate::media_adapter::MediaAdapter) is one consumer of it.
//!
//! The pieces are split by question: [`reference`](mod@self::reference) is what addresses a file,
//! [`metadata`] is what a provider says about it, [`capability`] is what an
//! adapter can do, [`listing`] is how a collection is walked, [`transfer`] is
//! how bytes are sent and read, and [`port`] is the trait that joins them.

pub mod capability;
pub mod listing;
pub mod metadata;
pub mod port;
pub mod reference;
mod sized_stream;
pub mod transfer;
pub use sized_stream::SizedFileStream;

mod parts;

pub use capability::{FileCapabilities, FileOperation, UploadMode};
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
        assert!(!metadata.is_expired(chrono::Utc::now()));
    }

    #[test]
    fn capabilities_are_checked_before_a_call() {
        let capabilities = FileCapabilities::new()
            .with_operation(FileOperation::Upload)
            .with_upload_mode(UploadMode::SingleRequest);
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
    fn a_page_keeps_its_cursor_opaque() {
        let page = FilePage::new(Vec::new(), Some(FileCursor::new("opaque token")));
        assert_eq!(
            page.next_cursor.as_ref().map(FileCursor::as_str),
            Some("opaque token")
        );
    }
}
