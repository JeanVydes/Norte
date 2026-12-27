//! The blob port: content-addressed bytes, for media and for anything else too
//! large to travel inline.
//!
//! This stays in the core because [`crate::media_adapter::MediaAdapter`]
//! names it and `norte-http::HttpMedia` implements that port: moving the blob
//! store out would make the adapter depend on a host-specific persistence layer.
//!
//! Session and conversation storage are intentionally host-owned; this crate
//! defines no session-store port.

#[cfg(feature = "runtime")]
use std::collections::HashMap;

#[cfg(feature = "runtime")]
use tokio::sync::RwLock;

#[cfg(feature = "runtime")]
use crate::error::Error;
use crate::error::Result;
use crate::id::BlobId;

/// Content-addressed byte storage.
#[async_trait::async_trait]
pub trait BlobStore: Send + Sync {
    /// Idempotent: the same bytes always produce the same id.
    async fn put(&self, bytes: &[u8]) -> Result<BlobId>;

    /// The bytes stored under `id`, or a typed error when it is absent.
    async fn get(&self, id: BlobId) -> Result<Vec<u8>>;

    /// Whether `id` is present, without reading its bytes.
    async fn contains(&self, id: BlobId) -> Result<bool>;
}

/// A content-addressed in-memory [`BlobStore`]; puts are idempotent.
#[cfg(feature = "runtime")]
#[derive(Default)]
pub struct InMemoryBlobStore {
    blobs: RwLock<HashMap<BlobId, Vec<u8>>>,
}

#[cfg(feature = "runtime")]
impl InMemoryBlobStore {
    /// Creates an empty blob store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of distinct blobs held.
    pub async fn len(&self) -> usize {
        self.blobs.read().await.len()
    }

    /// Whether no blob is held.
    pub async fn is_empty(&self) -> bool {
        self.blobs.read().await.is_empty()
    }
}

#[cfg(feature = "runtime")]
#[async_trait::async_trait]
impl BlobStore for InMemoryBlobStore {
    async fn put(&self, bytes: &[u8]) -> Result<BlobId> {
        let id = BlobId::of(bytes);
        self.blobs
            .write()
            .await
            .entry(id)
            .or_insert_with(|| bytes.to_vec());
        Ok(id)
    }

    async fn get(&self, id: BlobId) -> Result<Vec<u8>> {
        self.blobs
            .read()
            .await
            .get(&id)
            .cloned()
            .ok_or(Error::BlobNotFound(id))
    }

    async fn contains(&self, id: BlobId) -> Result<bool> {
        Ok(self.blobs.read().await.contains_key(&id))
    }
}

#[cfg(all(test, feature = "runtime"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn blobs_are_content_addressed() {
        let blobs = InMemoryBlobStore::new();
        let first = blobs.put(b"hello").await.expect("put");
        let second = blobs.put(b"hello").await.expect("put");
        assert_eq!(first, second);
        assert_eq!(blobs.get(first).await.expect("get"), b"hello");
        assert!(blobs.contains(first).await.expect("contains"));
        assert_eq!(blobs.len().await, 1);
        assert!(matches!(
            blobs.get(BlobId::of(b"absent")).await,
            Err(Error::BlobNotFound(_))
        ));
    }
}
