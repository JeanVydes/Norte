use chrono::{DateTime, Utc};
use norte_core::{BlobId, ProviderId};

use super::*;

#[derive(Default)]
struct MemoryBlobs {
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

struct FakeFiles {
    bytes: Vec<u8>,
    uploads: Mutex<u32>,
}

impl FakeFiles {
    fn new(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
            uploads: Mutex::new(0),
        }
    }

    fn uploads(&self) -> u32 {
        *self.uploads.lock().expect("lock")
    }
}

#[async_trait::async_trait]
impl ProviderFiles for FakeFiles {
    async fn download(&self, _reference: &ProviderFileRef) -> Result<Vec<u8>> {
        Ok(self.bytes.clone())
    }

    async fn upload(
        &self,
        _kind: MediaKind,
        _mime: &MimeType,
        bytes: &[u8],
    ) -> Result<ProviderFileRef> {
        let mut uploads = self.uploads.lock().expect("lock");
        *uploads = uploads.saturating_add(1);
        Ok(ProviderFileRef {
            provider: ProviderId::new("test").expect("provider"),
            file_id: format!("uploaded-{}", *uploads),
            expires_at: None,
            blob: Some(BlobId::of(bytes)),
        })
    }
}

fn client() -> HttpClient {
    HttpClient::new().expect("client")
}

fn mime() -> MimeType {
    MimeType::new("application/pdf").expect("mime")
}

fn reference(
    file_id: &str,
    expires_at: Option<DateTime<Utc>>,
    blob: Option<BlobId>,
) -> ProviderFileRef {
    ProviderFileRef {
        provider: ProviderId::new("test").expect("provider"),
        file_id: file_id.to_owned(),
        expires_at,
        blob,
    }
}

fn expired() -> DateTime<Utc> {
    DateTime::from_timestamp(0, 0).expect("timestamp")
}

fn provider_file(
    file_id: &str,
    expires_at: Option<DateTime<Utc>>,
    blob: Option<BlobId>,
) -> MediaPart {
    MediaPart::new(
        MediaKind::Document,
        MediaSource::ProviderFile(reference(file_id, expires_at, blob)),
        mime(),
    )
}

#[tokio::test]
async fn a_provider_file_output_is_ingested_into_a_blob() {
    let blobs = MemoryBlobs::default();
    let media = HttpMedia::new(&client()).with_provider_files(Arc::new(FakeFiles::new(b"doc")));

    let ingested = media
        .ingest(provider_file("vendor-1", None, None), &blobs)
        .await
        .expect("ingest");

    assert_eq!(ingested.source, MediaSource::Blob(BlobId::of(b"doc")));
}

#[tokio::test]
async fn a_stored_blob_resolves_to_inline_bytes() {
    let blobs = MemoryBlobs::default();
    let id = blobs.put(b"abc").await.expect("put");
    let media = HttpMedia::new(&client());

    let part = MediaPart::new(MediaKind::Image, MediaSource::Blob(id), mime());
    let resolved = media.resolve(part, &blobs).await.expect("resolve");

    assert_eq!(resolved.source, MediaSource::Inline(b"abc".to_vec()));
}

#[tokio::test]
async fn a_fresh_provider_file_is_forwarded_untouched() {
    let blobs = MemoryBlobs::default();
    let media = HttpMedia::new(&client()).with_provider_files(Arc::new(FakeFiles::new(b"x")));

    let part = provider_file("fresh", None, None);
    let resolved = media.resolve(part.clone(), &blobs).await.expect("resolve");

    assert_eq!(resolved.source, part.source);
}

#[tokio::test]
async fn an_expired_provider_file_is_revived_from_its_blob_once() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    let files = Arc::new(FakeFiles::new(b"doc"));
    let media = HttpMedia::new(&client()).with_provider_files(files.clone());

    let part = provider_file("old", Some(expired()), Some(blob));
    let first = media.resolve(part.clone(), &blobs).await.expect("first");
    let second = media.resolve(part, &blobs).await.expect("second");

    assert_eq!(first.source, second.source);
    assert_eq!(files.uploads(), 1);
    let MediaSource::ProviderFile(fresh) = &first.source else {
        panic!("expected a provider file");
    };
    assert_ne!(fresh.file_id, "old");
}

#[tokio::test]
async fn an_expired_provider_file_without_a_blob_is_a_typed_error() {
    let blobs = MemoryBlobs::default();
    let media = HttpMedia::new(&client()).with_provider_files(Arc::new(FakeFiles::new(b"x")));

    let error = media
        .resolve(provider_file("gone", Some(expired()), None), &blobs)
        .await
        .expect_err("typed error");

    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
}

#[tokio::test]
async fn an_expired_provider_file_whose_blob_is_gone_is_a_typed_error() {
    let blobs = MemoryBlobs::default();
    let media = HttpMedia::new(&client()).with_provider_files(Arc::new(FakeFiles::new(b"x")));

    let error = media
        .resolve(
            provider_file("gone", Some(expired()), Some(BlobId::of(b"never stored"))),
            &blobs,
        )
        .await
        .expect_err("typed error");

    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
}

#[tokio::test]
async fn an_expired_provider_file_without_a_port_is_a_typed_error() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    // A vendor with no file API: the host wires no port at all.
    let media = HttpMedia::new(&client());

    let error = media
        .resolve(provider_file("old", Some(expired()), Some(blob)), &blobs)
        .await
        .expect_err("typed error");

    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
}
