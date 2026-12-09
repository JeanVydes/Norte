//! The resumable upload protocol of the Gemini Files API.
//!
//! Two requests, as the API documents them. The start request states the
//! length, the media type and the display name, and the answer carries the
//! session `URL` in the `x-goog-upload-url` header. The second request sends the
//! bytes to that `URL` with an offset and the `upload, finalize` command, and
//! the answer is the File resource.
//!
//! The `URL` is a location the API hands out, not the configured endpoint, so
//! the second request goes to it as given and carries no credential of the
//! profile: a signed location is its own authorization, and repeating the API
//! key to whatever host it names would leak it.

use norte_core::{Error, FileSource, FileUploadRequest, Result};
use norte_http::ported::{check_status, read_json};
use norte_http::{Body, HttpMethod, HttpRequest, HttpTransport, VendorProfile};

/// A started upload: where to send the bytes, and what was announced.
#[derive(Clone)]
pub struct UploadProtocol {
    /// The session `URL` the API answered with.
    pub url: String,
    /// The length announced at the start.
    pub content_length: u64,
    /// The media type announced at the start.
    pub content_type: String,
}

// The session URL may itself authorize an upload; omit the entire location.
impl std::fmt::Debug for UploadProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadProtocol")
            .field("content_length", &self.content_length)
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

impl UploadProtocol {
    /// Opens a resumable session for `request`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] for a source of unknown length, propagates
    /// transport or provider failures, and returns [`Error::Codec`] if a successful
    /// response does not contain a session `URL`.
    pub async fn start(
        profile: &VendorProfile,
        transport: &dyn HttpTransport,
        request: FileUploadRequest,
    ) -> Result<(Self, FileSource)> {
        if request.purpose.is_some() || request.expiration.is_some() {
            return Err(Error::Unsupported {
                what: "a custom purpose or expiration on a gemini file".to_owned(),
                provider: profile.provider.clone(),
            });
        }
        let content_length = request.source.len().ok_or_else(|| {
            Error::InvalidInput(
                "gemini files: a resumable upload needs the total length up front".to_owned(),
            )
        })?;
        let content_type = request.mime.as_str().to_owned();
        let body = serde_json::json!({ "file": { "displayName": request.filename } });
        let source = request.source;
        let request = HttpRequest::post_json(profile, "files", &body)?;
        // The upload collection is a sibling root of the API's (`.../upload/
        // v1beta/files`), which no relative path can express. It is still the
        // provider's own origin, so the profile's credential stays on it.
        let request = request.with_url(upload_root(profile))?;
        let request = request.with_headers([
            ("X-Goog-Upload-Protocol".to_owned(), "resumable".to_owned()),
            ("X-Goog-Upload-Command".to_owned(), "start".to_owned()),
            (
                "X-Goog-Upload-Header-Content-Length".to_owned(),
                content_length.to_string(),
            ),
            (
                "X-Goog-Upload-Header-Content-Type".to_owned(),
                content_type.clone(),
            ),
        ])?;
        let response = check_status(transport.send(request).await?).await?;
        let url = response
            .head
            .header("x-goog-upload-url")
            .ok_or_else(|| {
                Error::Codec("gemini files: the start answer carries no upload url".to_owned())
            })?
            .to_owned();
        Ok((
            Self {
                url,
                content_length,
                content_type,
            },
            source,
        ))
    }

    /// Sends the bytes and finalizes the upload, returning the File resource.
    ///
    /// A source that is already bytes is sent as bytes: the `WASI` and browser
    /// transports cannot stream a request body, and there is nothing to gain
    /// from streaming what is already in memory. A stream is sent chunk by
    /// chunk, so memory depends on the chunks the source produces and never on
    /// the file's size.
    ///
    /// # Errors
    ///
    /// Returns the source's error when a chunk cannot be read, and the
    /// transport's error when the upload request fails.
    pub async fn send(
        self,
        transport: &dyn HttpTransport,
        source: FileSource,
    ) -> Result<serde_json::Value> {
        // The session URL is a location the API handed out, not the configured
        // origin: it is addressed as given, with no credential of the profile.
        if source.len() != Some(self.content_length) {
            return Err(Error::InvalidInput(
                "gemini files: source length does not match the started session".to_owned(),
            ));
        }
        let session_url = url::Url::parse(&self.url)
            .map_err(|error| Error::InvalidInput(format!("gemini files: upload url: {error}")))?;
        let request = HttpRequest::to(session_url, HttpMethod::Post).with_body(match source {
            FileSource::Bytes(bytes) => Body::Bytes {
                content_type: self.content_type,
                bytes,
            },
            FileSource::SizedStream(stream) => Body::Stream {
                content_type: self.content_type,
                bytes: Box::pin(stream),
                content_length: Some(self.content_length),
            },
            other => {
                return Err(Error::InvalidInput(format!(
                    "gemini files: a source this upload cannot send: {other:?}"
                )));
            }
        });
        let request = request.with_headers([
            ("X-Goog-Upload-Offset".to_owned(), "0".to_owned()),
            (
                "X-Goog-Upload-Command".to_owned(),
                "upload, finalize".to_owned(),
            ),
        ])?;
        let response = transport.send(request).await?;
        let response = check_status(response).await?;
        read_json(response).await
    }
}

/// The upload collection: the API root with its version segment kept and
/// `upload` inserted before it.
fn upload_root(profile: &VendorProfile) -> String {
    let path = profile.base_url.path().trim_end_matches('/');
    let (parent, version) = path.rsplit_once('/').unwrap_or(("", path));
    let mut root = profile.base_url.clone();
    root.set_path(&format!("{parent}/upload/{version}/files"));
    root.set_query(None);
    root.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use norte_core::ProviderId;
    use norte_core::WireFamily;

    fn profile() -> VendorProfile {
        VendorProfile::new(
            ProviderId::new("google").expect("provider"),
            WireFamily::new("google.gemini").expect("wire"),
            "https://generativelanguage.googleapis.com/v1beta",
        )
        .expect("profile")
    }

    #[test]
    fn the_upload_root_is_a_sibling_of_the_api_root() {
        assert_eq!(
            upload_root(&profile()),
            "https://generativelanguage.googleapis.com/upload/v1beta/files"
        );
    }
}
