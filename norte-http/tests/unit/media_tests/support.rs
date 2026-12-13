//! Fakes and builders shared by the media tests.
//!
//! A blob store in memory, a provider-file port that counts its uploads, a
//! transport that never reaches the network, and the media parts the tests
//! build from them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::HttpMedia;
use crate::port::{HttpRequest, HttpTransport, TransportFuture};
use jiff::Timestamp;
use norte_core::{
    BlobId, BlobStore, Error, FileCapabilities, FileDeleteResult, FileDownload, FileListRequest,
    FileMetadata, FileOperation, FilePage, FileUploadRequest, MediaFile, MediaKind, MediaPart,
    MediaSource, MimeType, ProviderFileRef, ProviderFiles, Result, UploadMode,
};

#[derive(Default)]
pub struct MemoryBlobs {
    inner: Mutex<BTreeMap<BlobId, Vec<u8>>>,
}

#[async_trait::async_trait]
impl BlobStore for MemoryBlobs {
    async fn put(&self, bytes: &[u8]) -> Result<BlobId> {
        let id = BlobId::of(bytes);
        self.inner.lock().expect("lock").insert(id, bytes.to_vec());
        Ok(id)
    }

    async fn get(&self, id: BlobId) -> Result<Vec<u8>> {
        self.inner
            .lock()
            .expect("lock")
            .get(&id)
            .cloned()
            .ok_or(Error::BlobNotFound(id))
    }

    async fn contains(&self, id: BlobId) -> Result<bool> {
        Ok(self.inner.lock().expect("lock").contains_key(&id))
    }
}

pub fn provider() -> norte_core::ProviderId {
    norte_core::ProviderId::new("test").expect("provider")
}

/// A port that counts its uploads and hands out a new id for each.
pub struct FakeFiles {
    bytes: Vec<u8>,
    uploads: Mutex<u32>,
    pause: Option<Arc<tokio::sync::Notify>>,
    capabilities: FileCapabilities,
}

impl FakeFiles {
    pub fn new(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
            uploads: Mutex::new(0),
            pause: None,
            capabilities: FileCapabilities::builder()
                .operation(FileOperation::Upload)
                .operation(FileOperation::Download)
                .upload_mode(UploadMode::SingleRequest)
                .build()
                .expect("consistent file fake"),
        }
    }

    pub fn paused(mut self, pause: Arc<tokio::sync::Notify>) -> Self {
        self.pause = Some(pause);
        self
    }

    pub fn uploads(&self) -> u32 {
        *self.uploads.lock().expect("lock")
    }
}

#[async_trait::async_trait]
impl ProviderFiles for FakeFiles {
    fn capabilities(&self) -> &FileCapabilities {
        &self.capabilities
    }

    async fn download(&self, _reference: &ProviderFileRef) -> Result<FileDownload> {
        Ok(FileDownload {
            body: Box::pin(futures_util::stream::iter(vec![Ok(bytes::Bytes::from(
                self.bytes.clone(),
            ))])),
            content_length: None,
            mime: None,
            headers: norte_types::Headers::new(),
        })
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        let number = {
            let mut uploads = self.uploads.lock().expect("lock");
            *uploads = uploads.saturating_add(1);
            *uploads
        };
        if let Some(pause) = &self.pause {
            pause.notified().await;
        }
        let reference = ProviderFileRef::new(provider(), format!("uploaded-{number}"));
        let mut metadata = FileMetadata::new(reference);
        metadata.size_bytes = request.source.len();
        Ok(metadata)
    }

    async fn retrieve(&self, reference: &ProviderFileRef) -> Result<FileMetadata> {
        Ok(FileMetadata::new(reference.clone()))
    }

    async fn list(&self, _request: FileListRequest) -> Result<FilePage> {
        Ok(FilePage::default())
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}

/// Keeps the requests it received, to check what a revival sends.
#[derive(Default)]
pub struct RecordingFiles {
    pub requests: Mutex<Vec<FileUploadRequest>>,
}

#[async_trait::async_trait]
impl ProviderFiles for RecordingFiles {
    fn capabilities(&self) -> &FileCapabilities {
        static CAPABILITIES: std::sync::OnceLock<FileCapabilities> = std::sync::OnceLock::new();
        CAPABILITIES.get_or_init(|| {
            FileCapabilities::builder()
                .operation(FileOperation::Upload)
                .operation(FileOperation::Download)
                .upload_mode(UploadMode::SingleRequest)
                .build()
                .expect("consistent file fake")
        })
    }

    async fn download(&self, _reference: &ProviderFileRef) -> Result<FileDownload> {
        Err(Error::Unsupported {
            what: "download".to_owned(),
            provider: provider(),
        })
    }

    async fn upload(&self, request: FileUploadRequest) -> Result<FileMetadata> {
        let reference = ProviderFileRef::new(
            provider(),
            format!("uploaded-{}", self.requests.lock().expect("lock").len() + 1),
        );
        self.requests.lock().expect("lock").push(request);
        Ok(FileMetadata::new(reference))
    }

    async fn retrieve(&self, reference: &ProviderFileRef) -> Result<FileMetadata> {
        Ok(FileMetadata::new(reference.clone()))
    }

    async fn list(&self, _request: FileListRequest) -> Result<FilePage> {
        Ok(FilePage::default())
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}

/// A port whose uploads expire, to check that the expiration is kept.
pub struct ExpiringFiles {
    pub expires_at: Timestamp,
}

#[async_trait::async_trait]
impl ProviderFiles for ExpiringFiles {
    fn capabilities(&self) -> &FileCapabilities {
        static CAPABILITIES: std::sync::OnceLock<FileCapabilities> = std::sync::OnceLock::new();
        CAPABILITIES.get_or_init(|| {
            FileCapabilities::builder()
                .operation(FileOperation::Upload)
                .operation(FileOperation::Download)
                .upload_mode(UploadMode::SingleRequest)
                .build()
                .expect("consistent file fake")
        })
    }

    async fn download(&self, _reference: &ProviderFileRef) -> Result<FileDownload> {
        Err(Error::Unsupported {
            what: "download".to_owned(),
            provider: provider(),
        })
    }

    async fn upload(&self, _request: FileUploadRequest) -> Result<FileMetadata> {
        let mut metadata = FileMetadata::new(ProviderFileRef::new(provider(), "uploaded"));
        metadata.expires_at = Some(self.expires_at);
        Ok(metadata)
    }

    async fn retrieve(&self, reference: &ProviderFileRef) -> Result<FileMetadata> {
        Ok(FileMetadata::new(reference.clone()))
    }

    async fn list(&self, _request: FileListRequest) -> Result<FilePage> {
        Ok(FilePage::default())
    }

    async fn delete(&self, reference: &ProviderFileRef) -> Result<FileDeleteResult> {
        Ok(FileDeleteResult::new(reference.clone(), true))
    }
}

/// A transport that never reaches the network: every call is a failure the
/// test would see.
pub struct NoTransport;

impl HttpTransport for NoTransport {
    fn send(&self, _request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(async {
            Err(Error::provider(norte_core::ProviderError::new(
                norte_core::ProviderErrorKind::Transport,
                "no network in this test",
            )))
        })
    }
}

pub fn media() -> HttpMedia {
    HttpMedia::new(Arc::new(NoTransport))
}

pub fn mime() -> MimeType {
    MimeType::new("application/pdf").expect("mime")
}

pub fn media_file(id: &str, expires_at: Option<Timestamp>, blob: Option<BlobId>) -> MediaFile {
    MediaFile {
        reference: ProviderFileRef::new(provider(), id),
        expires_at,
        blob,
    }
}

pub fn provider_file(id: &str, expires_at: Option<Timestamp>, blob: Option<BlobId>) -> MediaPart {
    MediaPart::new(
        MediaKind::Document,
        MediaSource::ProviderFile(media_file(id, expires_at, blob)),
        mime(),
    )
}

pub fn expired() -> Timestamp {
    Timestamp::UNIX_EPOCH
}
