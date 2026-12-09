//! The request as the transport receives it, and how it is addressed.

use bytes::Bytes;
use norte_core::Result;
use norte_types::Headers;

use crate::port::{Body, HttpMethod};
use crate::vendor::VendorProfile;

/// A request as the transport receives it: where it goes, how it is
/// authenticated, and what it carries.
///
/// The profile travels with the request because authentication is the vendor's,
/// not the adapter's: the transport applies the scheme and the extra headers.
pub struct HttpRequest {
    /// The vendor to reach.
    pub profile: VendorProfile,
    /// The method.
    pub method: HttpMethod,
    /// The path, joined onto the profile's base `URL`.
    ///
    /// A path that already parses as an absolute `http` or `https` `URL` is
    /// sent as it is: a provider hands out transfer and download locations on
    /// hosts of its own, and joining those onto the API base would address the
    /// wrong place. Everything else is a resource path on the profile.
    pub path: String,
    /// What the request carries.
    pub body: Body,
    /// What the caller accepts back.
    pub accept: String,
    /// Headers that belong to this operation, not to the profile.
    ///
    /// They are how a transfer states what changes per request: a range, an
    /// offset, a command, a content length. They are applied after the
    /// profile's headers and before authentication, so they can shape the
    /// request but never replace the credential that signs it.
    pub headers: Headers,
    /// How long the caller is willing to wait for the response, when it said.
    ///
    /// A transport that can bound the wait uses it (a `WASI` host's own
    /// timeout options, say); one that cannot leaves it to its runtime.
    pub timeout: Option<std::time::Duration>,
}

impl HttpRequest {
    /// A request with no body and no operation headers, for an adapter that
    /// fills in only what its operation needs.
    #[must_use]
    pub fn empty(profile: &VendorProfile, method: HttpMethod, path: impl Into<String>) -> Self {
        Self {
            profile: profile.clone(),
            method,
            path: path.into(),
            body: Body::Empty,
            accept: "application/json".to_owned(),
            headers: Headers::new(),
            timeout: None,
        }
    }

    /// Adds the headers of one operation, for an adapter that builds them as
    /// `(name, value)` pairs.
    ///
    /// # Errors
    ///
    /// Returns an error when a name or a value is not a valid header.
    pub fn with_headers(
        mut self,
        headers: impl IntoIterator<Item = (String, String)>,
    ) -> Result<Self> {
        for (name, value) in headers {
            self.headers
                .append(name, value)
                .map_err(norte_core::Error::from)?;
        }
        Ok(self)
    }
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpRequest")
            .field("profile", &self.profile)
            .field("method", &self.method)
            .field("path", &self.path)
            .field("accept", &self.accept)
            .field("headers", &self.headers)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl HttpRequest {
    /// A `JSON` `POST` of `body` to `path`.
    #[must_use]
    pub fn post_json(profile: &VendorProfile, path: &str, body: &serde_json::Value) -> Self {
        Self {
            profile: profile.clone(),
            method: HttpMethod::Post,
            path: path.to_owned(),
            body: Body::Bytes {
                content_type: "application/json".to_owned(),
                bytes: Bytes::from(body.to_string()),
            },
            accept: "application/json".to_owned(),
            headers: Headers::new(),
            timeout: None,
        }
    }

    /// Adds a header that belongs to this operation.
    ///
    /// # Errors
    ///
    /// Returns [`norte_types::Error::InvalidInput`](norte_types::Error) when
    /// the name or the value is not a valid header.
    pub fn with_header(mut self, name: &str, value: &str) -> Result<Self> {
        self.headers
            .append(name, value)
            .map_err(norte_core::Error::from)?;
        Ok(self)
    }

    /// The `URL` this request addresses: the path itself when it is absolute,
    /// otherwise the path joined onto the profile's base.
    ///
    /// # Errors
    ///
    /// Returns [`norte_core::Error::InvalidInput`] when the joined `URL` is
    /// invalid.
    pub fn url(&self) -> Result<url::Url> {
        match url::Url::parse(&self.path) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => Ok(url),
            _ => self.profile.endpoint(&self.path),
        }
    }

    /// Bounds how long the response may take.
    #[must_use]
    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}
