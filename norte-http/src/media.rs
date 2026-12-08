use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use norte_core::sync::lock_or_recover;
use norte_core::{
    BlobStore, Error, MediaAdapter, MediaKind, MediaPart, MediaSource, MimeType, ProviderError,
    ProviderErrorKind, ProviderFileRef, ProviderFiles, Result,
};

use crate::client::HttpClient;
use crate::limit::MAX_RESPONSE_BYTES;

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
    client: reqwest::Client,
    files: Option<Arc<dyn ProviderFiles>>,
    restored: Arc<Mutex<BTreeMap<(String, String), ProviderFileRef>>>,
}

impl Clone for HttpMedia {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            files: self.files.clone(),
            restored: Arc::clone(&self.restored),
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
    /// A media port that shares `client` and uploads no provider files.
    #[must_use]
    pub fn new(client: &HttpClient) -> Self {
        Self {
            client: client.raw().clone(),
            files: None,
            restored: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// Attaches the vendor port that downloads and re-uploads provider files
    /// (FR-PART-4, FR-PART-5).
    #[must_use]
    pub fn with_provider_files(mut self, files: Arc<dyn ProviderFiles>) -> Self {
        self.files = Some(files);
        self
    }

    async fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|error| transport(&error))?;
        if !response.status().is_success() {
            return Err(Error::provider(ProviderError::new(
                ProviderErrorKind::Transport,
                format!(
                    "media fetch failed with status {}",
                    response.status().as_u16()
                ),
            )));
        }
        let bytes = response.bytes().await.map_err(|error| transport(&error))?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(Error::LimitExceeded {
                what: "media download".to_owned(),
                limit: MAX_RESPONSE_BYTES,
            });
        }
        Ok(bytes.to_vec())
    }

    async fn download(&self, reference: &ProviderFileRef) -> Result<Vec<u8>> {
        let files = self
            .files
            .as_deref()
            .ok_or_else(|| unavailable(reference, "no provider-file port is configured"))?;
        files.download(reference).await
    }

    /// Revives an expired reference from its fallback blob, memoizing the fresh
    /// reference so repeated reconstruction stays byte-stable (FR-RECON-3).
    async fn revive(
        &self,
        reference: &ProviderFileRef,
        kind: MediaKind,
        mime: &MimeType,
        blobs: &dyn BlobStore,
    ) -> Result<ProviderFileRef> {
        let key = (
            reference.provider.as_str().to_owned(),
            reference.file_id.clone(),
        );
        if let Some(cached) = self.cached(&key) {
            return Ok(cached);
        }
        let Some(blob) = reference.blob else {
            return Err(unavailable(
                reference,
                "the reference carries no fallback blob",
            ));
        };
        if !blobs.contains(blob).await? {
            return Err(unavailable(reference, "the fallback blob is gone"));
        }
        let files = self
            .files
            .as_deref()
            .ok_or_else(|| unavailable(reference, "no provider-file port is configured"))?;
        let bytes = blobs.get(blob).await?;
        let fresh = files.upload(kind, mime, &bytes).await?;
        self.remember(key, fresh.clone());
        Ok(fresh)
    }

    fn cached(&self, key: &(String, String)) -> Option<ProviderFileRef> {
        lock_or_recover(&self.restored).get(key).cloned()
    }

    fn remember(&self, key: (String, String), reference: ProviderFileRef) {
        lock_or_recover(&self.restored).insert(key, reference);
    }
}

#[async_trait::async_trait]
impl MediaAdapter for HttpMedia {
    async fn ingest(&self, mut part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart> {
        let bytes = match &part.source {
            MediaSource::Url(url) => self.fetch(url).await?,
            MediaSource::ProviderFile(reference) => self.download(reference).await?,
            _ => return Ok(part),
        };
        let id = blobs.put(&bytes).await?;
        part.source = MediaSource::Blob(id);
        Ok(part)
    }

    async fn resolve(&self, mut part: MediaPart, blobs: &dyn BlobStore) -> Result<MediaPart> {
        let resolved = match &part.source {
            MediaSource::Blob(id) => Some(MediaSource::Inline(blobs.get(*id).await?)),
            MediaSource::ProviderFile(reference) if reference.is_expired(Utc::now()) => {
                let fresh = self.revive(reference, part.kind, &part.mime, blobs).await?;
                Some(MediaSource::ProviderFile(fresh))
            }
            _ => None,
        };
        if let Some(source) = resolved {
            part.source = source;
        }
        Ok(part)
    }
}

fn unavailable(reference: &ProviderFileRef, reason: &str) -> Error {
    Error::ProviderFileUnavailable {
        provider: reference.provider.clone(),
        file_id: reference.file_id.clone(),
        reason: reason.to_owned(),
    }
}

fn transport(error: &reqwest::Error) -> Error {
    Error::provider(ProviderError::new(
        ProviderErrorKind::Transport,
        error.to_string(),
    ))
}

#[cfg(test)]
#[path = "../tests/unit/media_tests.rs"]
mod tests;
