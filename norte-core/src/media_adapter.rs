//! The media seam, and the part of the file lifecycle media needs.
//!
//! [`MediaAdapter`] is the only contract here. The provider-file capability it
//! used to share this module with now lives in [`crate::files`], so a consumer
//! that has nothing to do with media can use it.

use crate::blob::BlobStore;
use crate::domain::media::MediaPart;
use crate::error::Result;

/// The seam where media meets a vendor wire format.
///
/// Core owns the graph and calls this during reconstruction and on model output;
/// adapters own HTTP access and vendor knowledge, so they implement it. Both
/// directions must be deterministic so the provider prompt cache keeps hitting
/// (FR-RECON-4): resolving the same stored part must produce the same wire form.
#[async_trait::async_trait]
pub trait MediaAdapter: Send + Sync {
    /// Durable-izes model output before it is committed: fetch a URL or vendor
    /// file into the blob store so the graph never depends on an ephemeral,
    /// expiring URL (FR-PART-5).
    ///
    /// # Errors
    ///
    /// Returns an error when the media cannot be persisted.
    async fn ingest(&self, part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart>;

    /// Produces the wire form of a stored media part for a request (FR-RECON-4).
    ///
    /// # Errors
    ///
    /// Returns an error when a part cannot be rebuilt, for example an expired
    /// vendor reference whose blob is gone (FR-PART-4).
    async fn resolve(&self, part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart>;
}
