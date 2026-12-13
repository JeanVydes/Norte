//! The request as the transport receives it, and how an adapter builds one.
//!
//! The transport moves a request to an absolute address with a credential. It
//! knows nothing about providers, wires or quirks: an adapter resolves those
//! against a [`VendorProfile`] when it builds the request, which is what keeps
//! the transport usable for files, MCP and batching as well as inference.

use bytes::Bytes;
use norte_core::Result;
use norte_types::Headers;
use url::Url;

use crate::auth::AuthScheme;
use crate::port::{Body, HttpMethod};
use crate::vendor::VendorProfile;

/// A request as the transport receives it: where it goes, how it is
/// authenticated, and what it carries.
///
/// The destination is an absolute `URL` and the credential is the scheme alone.
/// Neither names a provider or a wire: a transport moves a request to an
/// address, and what the address means is the protocol's business. A profile is
/// what an adapter uses to *build* one ([`HttpRequest::on`]), not what the
/// transport sees.
pub struct HttpRequest {
    /// The absolute `URL` to reach.
    pub(crate) url: Url,
    /// How the request is authenticated, if at all.
    pub auth: AuthScheme,
    /// Headers the caller configured for this destination, applied before the
    /// operation's own.
    pub default_headers: Headers,
    /// The method.
    pub method: HttpMethod,
    /// What the request carries.
    pub body: Body,
    /// What the caller accepts back.
    pub accept: String,
    /// Headers that belong to this operation.
    ///
    /// They are how a transfer states what changes per request: a range, an
    /// offset, a command, a content length. They are applied after
    /// [`default_headers`](Self::default_headers) and before authentication, so
    /// they can shape the request but never replace the credential that signs
    /// it.
    pub headers: Headers,
    /// How long the caller is willing to wait for the response, when it said.
    ///
    /// Native bounds the response head, not subsequent body reads. WASI uses
    /// the host's first-byte timeout. Fetch rejects an explicit timeout: the
    /// host can cancel the pending future instead.
    pub timeout: Option<std::time::Duration>,
}

impl HttpRequest {
    /// A request with no body and no operation headers, addressed by `path` on
    /// `profile`, for an adapter that fills in only what its operation needs.
    ///
    /// The profile is resolved here and not kept: its base `URL` becomes the
    /// request's, its auth scheme the request's credential, and its headers
    /// the request's defaults.
    ///
    /// A path is a resource on the profile's own origin. An absolute `URL` is
    /// refused: a credential belongs to the origin it was configured for, and
    /// resolving one onto another host would hand it over. A location on
    /// another host is reached with [`HttpRequest::to`], which carries no
    /// credential.
    ///
    /// # Errors
    ///
    /// Returns [`norte_core::Error::InvalidInput`] when `path` cannot be joined
    /// onto the profile's base `URL`, or when it is an absolute `URL`.
    pub fn on(profile: &VendorProfile, method: HttpMethod, path: &str) -> Result<Self> {
        if url::Url::parse(path).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
            return Err(norte_core::Error::InvalidInput(
                "a request on a profile takes a resource path, not an absolute URL: use \
                 HttpRequest::to for another origin"
                    .to_owned(),
            ));
        }
        let mut default_headers = Headers::new();
        for (name, value) in profile.headers() {
            default_headers
                .append(name.clone(), value.clone())
                .map_err(norte_core::Error::from)?;
        }
        let url = profile.endpoint(path)?;
        Ok(Self {
            url,
            auth: profile.auth().clone(),
            default_headers,
            method,
            body: Body::Empty,
            accept: "application/json".to_owned(),
            headers: Headers::new(),
            timeout: None,
        })
    }

    /// A request already addressed, with no credential and no default headers.
    ///
    /// It is what a transfer URL needs: the location is the authorization, and
    /// repeating the configured credential to whatever host it names would
    /// leak it.
    #[must_use]
    pub fn to(url: Url, method: HttpMethod) -> Self {
        Self {
            url,
            auth: AuthScheme::None,
            default_headers: Headers::new(),
            method,
            body: Body::Empty,
            accept: "application/json".to_owned(),
            headers: Headers::new(),
            timeout: None,
        }
    }

    /// The resolved destination. Use [`Self::with_url`] for same-origin moves.
    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Sets the request body without changing its destination or credentials.
    #[must_use]
    pub fn with_body(mut self, body: Body) -> Self {
        self.body = body;
        self
    }

    /// The same request, with `auth` instead of the profile's scheme, or with
    /// none.
    #[must_use]
    pub fn with_auth(mut self, auth: AuthScheme) -> Self {
        self.auth = auth;
        self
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

    /// The same request, addressed to `url` instead of the one it has.
    ///
    /// It is for a location the provider itself named, on its own origin,
    /// that a relative path cannot express: an upload collection beside the
    /// API root, say. The credential is kept, so the origin must be the one it
    /// belongs to. For a location on another host, build the request with
    /// [`HttpRequest::to`], which carries no credential.
    ///
    /// # Errors
    ///
    /// Returns [`norte_core::Error::InvalidInput`] when `url` is not an
    /// absolute `http` or `https` URL, or when its origin differs from the
    /// request's.
    pub fn with_url(mut self, url: impl AsRef<str>) -> Result<Self> {
        let parsed = url::Url::parse(url.as_ref())
            .map_err(|error| norte_core::Error::InvalidInput(format!("request url: {error}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(norte_core::Error::InvalidInput(format!(
                "request url: only http and https, not {}",
                parsed.scheme()
            )));
        }
        if parsed.origin() != self.url.origin() {
            return Err(norte_core::Error::InvalidInput(
                "request url: another origin would receive the credential".to_owned(),
            ));
        }
        self.url = parsed;
        Ok(self)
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

    /// A `JSON` `POST` of `body` to `path` on `profile`.
    ///
    /// # Errors
    ///
    /// Returns an error when `path` cannot be joined onto the profile's base.
    pub fn post_json(
        profile: &VendorProfile,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Result<Self> {
        Ok(Self {
            body: Body::Bytes {
                content_type: "application/json".to_owned(),
                bytes: Bytes::from(serde_json::to_vec(body)?),
            },
            ..Self::on(profile, HttpMethod::Post, path)?
        })
    }

    /// Bounds how long the response may take.
    #[must_use]
    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            // The URL can carry a credential in its query or a signature in its
            // path, so only the origin is printed.
            .field("origin", &self.url.origin().ascii_serialization())
            .field("auth", &self.auth)
            .field("default_headers", &self.default_headers)
            .field("accept", &self.accept)
            .field("headers", &self.headers)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> VendorProfile {
        VendorProfile::builder()
            .provider("anonymous")
            .wire("test.wire")
            .base_url("https://api.example.test/v1")
            .build()
            .expect("profile")
    }

    #[test]
    fn a_transfer_url_prints_its_origin_only() {
        let request = HttpRequest::to(
            Url::parse("https://upload.example.com/session?token=secret").expect("url"),
            HttpMethod::Post,
        );
        let printed = format!("{request:?}");
        assert!(!printed.contains("secret"), "{printed}");
        assert!(!printed.contains("session"), "{printed}");
        assert!(printed.contains("https://upload.example.com"), "{printed}");
    }

    #[test]
    fn a_request_resolves_the_profile_it_is_built_on() {
        let profile = profile();
        let request = HttpRequest::on(&profile, HttpMethod::Get, "files/abc").expect("request");
        assert_eq!(
            request.url.as_str(),
            "https://api.example.test/v1/files/abc"
        );
        assert!(matches!(request.auth, AuthScheme::None));
    }

    #[test]
    fn a_credential_is_never_printed() {
        let profile = profile()
            .into_builder()
            .auth(AuthScheme::bearer("sk-secret"))
            .build()
            .expect("profile with auth");
        let request = HttpRequest::on(&profile, HttpMethod::Get, "models").expect("request");
        let printed = format!("{request:?}");
        assert!(!printed.contains("sk-secret"), "{printed}");
    }
}
