//! The default media port: resolving stored media into wire form, and
//! durable-izing what a model returned.
//!
//! It is one consumer of the provider-file capability ([`ProviderFiles`]),
//! which it reaches through the shared transport: a URL is fetched with a
//! plain `GET`, and a provider file is downloaded or re-uploaded through the
//! attached file port. It owns no HTTP client of its own.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use norte_core::sync::lock_or_recover;
use norte_core::{
    BlobStore, Error, FileSource, FileUploadRequest, MediaAdapter, MediaFile, MediaPart,
    MediaSource, ProviderFileRef, ProviderFiles, Result,
};
use norte_types::Headers;

use crate::limit::MAX_RESPONSE_BYTES;
use crate::port::{Body, BodyStream, HttpMethod, HttpRequest, HttpTransport};
use crate::vendor::VendorProfile;

/// How many revived references the cache keeps before the oldest is dropped.
///
/// The cache exists so repeated reconstruction of the same media is
/// byte-stable, not to remember every file a long process ever saw: a bound
/// keeps a long-lived host from growing without end.
const RESTORED_CAPACITY: usize = 256;

/// One entry of the revival cache: the fresh reference and when it expires.
#[derive(Clone, Debug)]
struct Restored {
    reference: ProviderFileRef,
    expires_at: Option<chrono::DateTime<Utc>>,
}

impl Restored {
    fn is_expired(&self, now: chrono::DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at <= now)
    }
}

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
    restored: Arc<Mutex<BTreeMap<(String, String), Restored>>>,
    /// Serializes revivals, so two resolutions of the same expired file cannot
    /// both miss the cache and mint two remote files. It is an async mutex on
    /// purpose: it is held across the upload, which a synchronous one must not
    /// be.
    revival: Arc<tokio::sync::Mutex<()>>,
    /// The profile a model-supplied `URL` is fetched with: no credential, so a
    /// host named by an answer never receives the configured provider's key.
    anonymous: VendorProfile,
}

impl Clone for HttpMedia {
    fn clone(&self) -> Self {
        Self {
            transport: Arc::clone(&self.transport),
            files: self.files.clone(),
            restored: Arc::clone(&self.restored),
            revival: Arc::clone(&self.revival),
            anonymous: self.anonymous.clone(),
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
    ///
    /// `profile` names the wire a model-supplied `URL` is fetched with. Its
    /// credential is deliberately not used for those: the `URL` came from an
    /// answer, not from the host's configuration, so only the wire family
    /// travels with the request.
    ///
    /// # Errors
    ///
    /// Returns an error when the anonymous profile cannot be built.
    pub fn new(transport: Arc<dyn HttpTransport>, profile: &VendorProfile) -> Result<Self> {
        let anonymous = VendorProfile::unauthenticated(profile.wire.clone(), &profile.base_url)?;
        Ok(Self {
            transport,
            files: None,
            restored: Arc::new(Mutex::new(BTreeMap::new())),
            revival: Arc::new(tokio::sync::Mutex::new(())),
            anonymous,
        })
    }

    /// Attaches the vendor port that downloads and re-uploads provider files
    /// (FR-PART-4, FR-PART-5).
    #[must_use]
    pub fn with_provider_files(mut self, files: Arc<dyn ProviderFiles>) -> Self {
        self.files = Some(files);
        self
    }

    /// Fetches `url` through the transport.
    ///
    /// The URL is the vendor's, so the request goes to it as given, with the
    /// profile that names who is asking. Only the content is kept: the body is
    /// read under the shared cap.
    async fn fetch(&self, url: &str, profile: &VendorProfile) -> Result<Vec<u8>> {
        let request = HttpRequest {
            profile: profile.clone(),
            method: HttpMethod::Get,
            path: url.to_owned(),
            body: Body::Empty,
            accept: "application/octet-stream".to_owned(),
            headers: Headers::new(),
            timeout: None,
        };
        let response = self.transport.send(request).await?;
        let bytes = collect_bounded(response.body).await?;
        Ok(bytes)
    }

    async fn download(&self, reference: &ProviderFileRef) -> Result<Vec<u8>> {
        let files = self
            .files
            .as_deref()
            .ok_or_else(|| unavailable(reference, "no provider-file port is configured"))?;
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
    ) -> Result<ProviderFileRef> {
        let key = (
            file.reference.provider.as_str().to_owned(),
            file.reference.id.clone(),
        );
        // The gate is taken before the second look, so a resolution that waited
        // here sees the reference the first one uploaded instead of uploading
        // it again.
        let _gate = self.revival.lock().await;
        if let Some(cached) = self.cached(&key, Utc::now()) {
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
        let fresh = Restored {
            reference: metadata.reference.clone(),
            expires_at: metadata.expires_at,
        };
        self.remember(key, fresh.clone());
        Ok(fresh.reference)
    }

    fn cached(
        &self,
        key: &(String, String),
        now: chrono::DateTime<Utc>,
    ) -> Option<ProviderFileRef> {
        let mut restored = lock_or_recover(&self.restored);
        match restored.get(key) {
            Some(entry) if !entry.is_expired(now) => Some(entry.reference.clone()),
            Some(_) => {
                restored.remove(key);
                None
            }
            None => None,
        }
    }

    fn remember(&self, key: (String, String), entry: Restored) {
        let mut restored = lock_or_recover(&self.restored);
        if restored.len() >= RESTORED_CAPACITY {
            if let Some(oldest) = restored.keys().next().cloned() {
                restored.remove(&oldest);
            }
        }
        restored.insert(key, entry);
    }
}

#[async_trait::async_trait]
impl MediaAdapter for HttpMedia {
    async fn ingest(&self, mut part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart> {
        let bytes = match &part.source {
            MediaSource::Url(url) => self.fetch(url, &self.anonymous.clone()).await?,
            MediaSource::ProviderFile(file) => self.download(&file.reference).await?,
            _ => return Ok(part),
        };
        let id = blobs.put(&bytes).await?;
        part.source = MediaSource::Blob(id);
        Ok(part)
    }

    async fn resolve(&self, mut part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart> {
        let resolved = match &part.source {
            MediaSource::Blob(id) => Some(MediaSource::Inline(blobs.get(*id).await?)),
            MediaSource::ProviderFile(file) if file.is_expired(Utc::now()) => {
                let fresh = self
                    .revive(file, &part.mime, &default_filename(&part.mime), blobs)
                    .await?;
                Some(MediaSource::ProviderFile(MediaFile {
                    reference: fresh,
                    expires_at: None,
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
