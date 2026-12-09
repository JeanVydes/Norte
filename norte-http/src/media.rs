//! The default media port: resolving stored media into wire form, and
//! durable-izing what a model returned.
//!
//! It is one consumer of the provider-file capability ([`norte_core::ProviderFiles`]),
//! which it reaches through the shared transport: a URL is fetched with a
//! plain `GET`, and a provider file is downloaded or re-uploaded through the
//! attached file port. It owns no HTTP client of its own.
use std::sync::Arc;

use crate::limit::MAX_RESPONSE_BYTES;
use crate::port::{BodyStream, HttpMethod, HttpRequest, HttpTransport};
use jiff::Timestamp;
use norte_core::{
    BlobStore, Error, FileSource, FileUploadRequest, MediaAdapter, MediaFile, MediaPart,
    MediaSource, ProviderFileRef, ProviderFiles, Result,
};

mod revival;

use revival::{Gates, Reservation, Restored, RestoredCache, revival_key};

/// The default media port, shared by the `HTTP` adapters.
///
/// On output it durable-izes any `URL` or provider file the vendor returned, so
/// the graph never depends on an expiring link or a vendor-side file (FR-PART-5,
/// FR-PART-4). On input it reads a stored blob back into an inline payload the
/// request mapper encodes for its wire. Reading the same blob always yields the
/// same bytes, so the cached prefix stays stable (FR-RECON-4).
///
/// A provider file that has expired is re-uploaded from its fallback blob
/// through the attached [`ProviderFiles`] port. The fresh reference is memoized
/// so repeated reconstruction is byte-stable instead of minting a new vendor id
/// on every turn (FR-RECON-3).
pub struct HttpMedia {
    transport: Arc<dyn HttpTransport>,
    files: Option<Arc<dyn ProviderFiles>>,
    restored: RestoredCache,
    /// The gates of the revivals in flight, one per file.
    revival: Gates,
}

impl Clone for HttpMedia {
    fn clone(&self) -> Self {
        Self {
            transport: Arc::clone(&self.transport),
            files: self.files.clone(),
            restored: self.restored.clone(),
            revival: self.revival.clone(),
        }
    }
}

impl std::fmt::Debug for HttpMedia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpMedia")
            .field("provider_files", &self.files.is_some())
            .finish_non_exhaustive()
    }
}

impl HttpMedia {
    /// A media port over `transport`, uploading no provider files.
    #[must_use]
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            transport,
            files: None,
            restored: RestoredCache::default(),
            revival: Gates::default(),
        }
    }

    /// Attaches the vendor port that downloads and re-uploads provider files
    /// (FR-PART-4, FR-PART-5).
    #[must_use]
    pub fn with_provider_files(mut self, files: Arc<dyn ProviderFiles>) -> Self {
        // Plain clones share a port and its revived IDs. Rebinding a clone
        // creates a new owner: an unscoped ID is not portable across accounts.
        self.restored = RestoredCache::default();
        self.revival = Gates::default();
        self.files = Some(files);
        self
    }

    /// Fetches `url` through the transport.
    ///
    /// The URL came from a model answer, so the request carries no credential
    /// and no configured header: the location is not the provider's, and the
    /// API key must not travel to whatever host it names. Only the content is
    /// kept, read under the shared cap.
    async fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        let parsed = url::Url::parse(url)
            .map_err(|error| Error::InvalidInput(format!("media url: {error}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(Error::InvalidInput(format!(
                "media url: only http and https are fetched, not {}",
                parsed.scheme()
            )));
        }
        let mut request = HttpRequest::to(parsed, HttpMethod::Get);
        "application/octet-stream".clone_into(&mut request.accept);
        let response = crate::ported::check_status(self.transport.send(request).await?).await?;
        let bytes = collect_bounded(response.body).await?;
        Ok(bytes)
    }

    async fn download(&self, reference: &ProviderFileRef) -> Result<Vec<u8>> {
        let files = self
            .files
            .as_deref()
            .ok_or_else(|| unavailable(reference, "no provider-file port is configured"))?;
        files.validate_reference(reference)?;
        let download = files.download(reference).await?;
        download.collect_with_limit(MAX_RESPONSE_BYTES).await
    }

    /// Revives an expired file from its fallback blob, memoizing the fresh
    /// reference so repeated reconstruction stays byte-stable (FR-RECON-3).
    ///
    /// A cached entry is only reused while it has not expired itself: the
    /// provider's expiration is the only thing that says a reference still
    /// works, so a stale entry is dropped and a new upload happens instead of
    /// handing back a reference that is just as dead as the one being revived.
    async fn revive(
        &self,
        file: &MediaFile,
        mime: &norte_core::MimeType,
        filename: &str,
        blobs: &dyn BlobStore,
    ) -> Result<Restored> {
        let key = revival_key(&file.reference);
        let _owner = loop {
            if let Some(cached) = self.restored.get(&key, Timestamp::now()) {
                return Ok(cached);
            }
            match self.revival.reserve(&key) {
                Reservation::Owner(owner) => break owner,
                Reservation::Wait(mut finished) => {
                    // Closing the channel means the owner finished or was
                    // cancelled. Retry the lookup, not necessarily the upload.
                    let _ = finished.changed().await;
                }
            }
        };
        // A previous owner could have finished between lookup and reservation.
        if let Some(cached) = self.restored.get(&key, Timestamp::now()) {
            return Ok(cached);
        }
        let Some(blob) = file.blob else {
            return Err(unavailable(
                &file.reference,
                "the reference carries no fallback blob",
            ));
        };
        if !blobs.contains(blob).await? {
            return Err(unavailable(&file.reference, "the fallback blob is gone"));
        }
        let files = self
            .files
            .as_deref()
            .ok_or_else(|| unavailable(&file.reference, "no provider-file port is configured"))?;
        let bytes = blobs.get(blob).await?;
        let request = FileUploadRequest::new(
            filename,
            mime.clone(),
            FileSource::Bytes(bytes::Bytes::from(bytes)),
        );
        let metadata = files.upload(request).await?;
        if metadata.reference.provider != file.reference.provider
            || metadata.reference.scope != file.reference.scope
        {
            return Err(unavailable(
                &file.reference,
                "the upload returned a different provider or scope",
            ));
        }
        if metadata
            .expires_at
            .is_some_and(|expiration| expiration <= Timestamp::now())
        {
            return Err(unavailable(
                &file.reference,
                "the upload returned an expired reference",
            ));
        }
        let fresh = Restored {
            reference: metadata.reference,
            expires_at: metadata.expires_at,
        };
        self.restored.remember(key, fresh.clone());
        Ok(fresh)
    }
}

#[async_trait::async_trait]
impl MediaAdapter for HttpMedia {
    async fn ingest(&self, mut part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart> {
        let bytes = match &part.source {
            MediaSource::Url(url) => self.fetch(url).await?,
            MediaSource::ProviderFile(file) => self.download(&file.reference).await?,
            _ => return Ok(part),
        };
        let id = blobs.put(&bytes).await?;
        part.source = MediaSource::Blob(id);
        Ok(part)
    }

    async fn resolve(&self, mut part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart> {
        if let (Some(files), MediaSource::ProviderFile(file)) = (&self.files, &part.source) {
            files.validate_reference(&file.reference)?;
        }
        let resolved = match &part.source {
            MediaSource::Blob(id) => Some(MediaSource::Inline(blobs.get(*id).await?)),
            MediaSource::ProviderFile(file) if file.is_expired(Timestamp::now()) => {
                let fresh = self
                    .revive(file, &part.mime, &default_filename(&part.mime), blobs)
                    .await?;
                Some(MediaSource::ProviderFile(MediaFile {
                    reference: fresh.reference,
                    // The provider's own expiration is kept: it is the only
                    // thing that says when the fresh reference stops working.
                    expires_at: fresh.expires_at,
                    blob: file.blob,
                }))
            }
            _ => None,
        };
        if let Some(source) = resolved {
            part.source = source;
        }
        Ok(part)
    }
}

/// The filename an upload records when media has none of its own.
fn default_filename(mime: &norte_core::MimeType) -> String {
    let extension = mime
        .as_str()
        .split_once('/')
        .map_or("bin", |(_, subtype)| subtype);
    format!("media.{extension}")
}

/// Reads a response body to its end, under the shared cap.
async fn collect_bounded(mut body: BodyStream) -> Result<Vec<u8>> {
    use futures_util::StreamExt as _;

    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(Error::LimitExceeded {
                what: "media download".to_owned(),
                limit: MAX_RESPONSE_BYTES,
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn unavailable(reference: &ProviderFileRef, reason: &str) -> Error {
    Error::ProviderFileUnavailable {
        provider: reference.provider.clone(),
        file_id: reference.id.clone(),
        reason: reason.to_owned(),
    }
}

#[cfg(test)]
#[path = "../tests/unit/media_tests.rs"]
mod tests;
