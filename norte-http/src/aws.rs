//! AWS authentication for a profile: the credentials, the signing scope and
//! the request-time signing they imply.
//!
//! It is an [`AuthScheme`] because that is where a vendor's authentication
//! lives, but it is not a header the transport can set once: `SigV4` covers the
//! method, the path, the query, the headers and the body's hash, so it is
//! computed per request, after everything else is final. The transports call
//! [`AuthScheme::sign`] for that, and the adapter never signs anything itself.

use std::fmt::{Debug, Formatter};

use chrono::{DateTime, Utc};
use norte_core::{Error, Result};

use crate::auth::AuthScheme;
use crate::vendor::VendorProfile;

mod credentials;
mod sigv4;

pub use credentials::AwsCredentials;
pub use sigv4::{
    AwsSigningConfig, SignedHeaders, SigningRequest, UriCanonicalization, sign, uri_encode,
};

/// The `SigV4` scheme of a profile: credentials, and the region and service
/// they sign for.
#[derive(Clone)]
pub struct AwsSigV4 {
    credentials: AwsCredentials,
    config: AwsSigningConfig,
}

impl AwsSigV4 {
    /// `SigV4` over `credentials` for `config`.
    #[must_use]
    pub fn new(credentials: AwsCredentials, config: AwsSigningConfig) -> Self {
        Self {
            credentials,
            config,
        }
    }

    /// The credentials this scheme signs with.
    #[must_use]
    pub fn credentials(&self) -> &AwsCredentials {
        &self.credentials
    }

    /// The region and service it signs for.
    #[must_use]
    pub fn config(&self) -> &AwsSigningConfig {
        &self.config
    }

    /// The signature of `request` at `now`.
    #[must_use]
    pub fn sign(&self, request: &SigningRequest<'_>, now: DateTime<Utc>) -> SignedHeaders {
        sign(request, &self.credentials, &self.config, now)
    }
}

/// Reports the scope and the redacted credentials, never the secret.
impl Debug for AwsSigV4 {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AwsSigV4")
            .field("credentials", &self.credentials)
            .field("config", &self.config)
            .finish()
    }
}

impl AuthScheme {
    /// Signs `request` when this scheme is [`AwsSigV4`], at `now`.
    ///
    /// It is the one hook a transport needs: a scheme that sets a header is
    /// applied as data, and a scheme that covers the whole request is applied
    /// here, once everything else is final.
    ///
    /// # Errors
    ///
    /// Returns an input error when the scheme is `SigV4` and a header it adds
    /// is not valid for `HTTP`.
    pub fn sign(
        &self,
        request: &SigningRequest<'_>,
        now: DateTime<Utc>,
    ) -> Result<Option<SignedHeaders>> {
        match self {
            AuthScheme::AwsSigV4(scheme) => Ok(Some(scheme.sign(request, now))),
            _ => Ok(None),
        }
    }
}

/// The signing scope a request implies, when it signs with `SigV4`.
impl AuthScheme {
    /// The `SigV4` scheme of this credential, if it authenticates with one.
    #[must_use]
    pub fn sigv4(&self) -> Option<&AwsSigV4> {
        match self {
            AuthScheme::AwsSigV4(scheme) => Some(scheme),
            _ => None,
        }
    }
}

/// The signing scope a profile implies, when it signs with `SigV4`.
impl VendorProfile {
    /// The `SigV4` scheme of this profile, if it authenticates with one.
    #[must_use]
    pub fn sigv4(&self) -> Option<&AwsSigV4> {
        self.auth.sigv4()
    }
}

/// One request as it is about to be sent: where it goes, how, and what it
/// carries.
///
/// A transport resolves the `URL`, sets the headers and then asks
/// [`apply_auth`] for whatever authentication needs all of that final. It
/// borrows the pieces rather than owning them, so signing never copies a body.
/// `headers` is the complete list the transport will send, once: the signer
/// covers exactly it and takes no second source of headers.
pub struct Outgoing<'a> {
    /// The method, uppercase, as the signature spells it.
    pub method: &'a str,
    /// The final `URL`.
    pub url: &'a url::Url,
    /// The headers the transport will send, by their lowercase name, in the
    /// spelling the wire uses.
    pub headers: Vec<(String, String)>,
    /// The body, exactly as it will be sent, when it is available up front.
    pub body: &'a [u8],
    /// What the body is, so the signer can refuse what it cannot hash instead
    /// of signing a digest of bytes that are not the ones sent.
    pub body_kind: SignedBody,
}

/// What the signer knows about the body of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedBody {
    /// No body.
    Empty,
    /// Bytes available in [`Outgoing::body`].
    Bytes,
    /// A body the signer cannot see, with the reason it is refused.
    Unavailable {
        /// Why the body cannot be hashed before it is sent.
        reason: &'static str,
    },
}

/// Applies a request's authentication to a request that is otherwise final.
///
/// A header scheme is returned as the headers it sets; `SigV4` is computed over
/// the whole request and returned with the headers it adds. The caller sends
/// exactly this, so the signature covers what the transport sends and not
/// what it meant to send.
///
/// # Errors
///
/// Returns an input error when a header is not valid for `HTTP`, and when a
/// signature is asked for a body it cannot hash.
pub fn apply_auth(
    auth: &AuthScheme,
    outgoing: &Outgoing<'_>,
    now: DateTime<Utc>,
) -> Result<Vec<(String, String)>> {
    let mut headers = Vec::new();
    for (name, value) in auth.headers()? {
        headers.push((
            name.as_str().to_owned(),
            value.to_str().unwrap_or_default().to_owned(),
        ));
    }
    if let Some(reason) = match outgoing.body_kind {
        SignedBody::Unavailable { reason } => Some(reason),
        SignedBody::Empty | SignedBody::Bytes => None,
    } {
        // Signing the empty hash and then sending other bytes produces a request
        // the provider rejects, or worse, one it accepts as something else.
        if matches!(auth, AuthScheme::AwsSigV4(_)) {
            return Err(Error::InvalidInput(format!(
                "a SigV4 signature cannot cover this body: {reason}"
            )));
        }
    }
    let mut signed = outgoing.headers.clone();
    signed.extend(headers.iter().cloned());
    let request = SigningRequest {
        method: outgoing.method,
        path: outgoing.url.path(),
        query: outgoing.url.query().unwrap_or_default(),
        headers: signed
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect(),
        body: outgoing.body,
    };
    if let Some(signature) = auth.sign(&request, now)? {
        headers.push(("x-amz-date".to_owned(), signature.amz_date));
        if let Some(token) = signature.security_token {
            headers.push(("x-amz-security-token".to_owned(), token));
        }
        headers.push(("authorization".to_owned(), signature.authorization));
    }
    Ok(headers)
}
