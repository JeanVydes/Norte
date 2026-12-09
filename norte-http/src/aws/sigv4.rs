//! The signer: a request's canonical form, hashed and signed.
//!
//! Reference: the AWS Signature Version 4 process. It signs what is actually
//! sent, so it runs after the URL is resolved, the body serialized and every
//! header set, immediately before transmission. Native automatic retries skip signed requests;
//! a new request gets a fresh `X-Amz-Date` and signature.
//!
//! The canonicalization is the configuration's, not the service's: the general
//! AWS rule is the default ([`UriCanonicalization`]), and a service that
//! differs says so in its [`AwsSigningConfig`] instead of being recognized by
//! name.

use std::fmt::Write as _;
use std::fmt::{Debug, Formatter};

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use super::AwsCredentials;

mod canonical;
mod percent;
mod uri;

pub use percent::uri_encode;
pub use uri::UriCanonicalization;

use canonical::Canonical;

/// The region, service and canonicalization policy a request is signed for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwsSigningConfig {
    region: String,
    service: String,
    uri: UriCanonicalization,
}

impl AwsSigningConfig {
    /// A signing scope for `service` in `region`, such as `bedrock` in
    /// `us-east-1`, with the general AWS canonicalization rule.
    #[must_use]
    pub fn new(region: impl Into<String>, service: impl Into<String>) -> Self {
        Self {
            region: region.into(),
            service: service.into(),
            uri: UriCanonicalization::default(),
        }
    }

    /// The same scope, canonicalizing the URI as `uri` says.
    #[must_use]
    pub fn with_uri_canonicalization(mut self, uri: UriCanonicalization) -> Self {
        self.uri = uri;
        self
    }

    /// The region in the credential scope.
    #[must_use]
    pub fn region(&self) -> &str {
        &self.region
    }

    /// The service in the credential scope.
    #[must_use]
    pub fn service(&self) -> &str {
        &self.service
    }

    /// The URI canonicalization this configuration signs with.
    #[must_use]
    pub fn uri_canonicalization(&self) -> UriCanonicalization {
        self.uri
    }
}

/// Everything a signature covers: what is sent, to where, and for whom.
///
/// Its `Debug` reports the shape of the request and never its content: a body
/// of a signed request may be a prompt, and a header may be an authorization or
/// a session token.
#[derive(Clone)]
pub struct SigningRequest<'a> {
    /// The `HTTP` method, uppercase.
    pub method: &'a str,
    /// The path as the transport sends it, percent-encoded once.
    pub path: &'a str,
    /// The query string as the transport sends it, or empty.
    pub query: &'a str,
    /// The headers that are sent, by their lowercase name.
    pub headers: Vec<(&'a str, &'a str)>,
    /// The bytes of the body, exactly as they will be sent.
    pub body: &'a [u8],
}

impl Debug for SigningRequest<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SigningRequest")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("query_len", &self.query.len())
            .field("headers", &self.headers.len())
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// The headers a signature adds to a request.
///
/// The authorization and the session token are credentials in another spelling,
/// so `Debug` reports the date and whether they are there, never their values.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedHeaders {
    /// `Authorization`, with the signature.
    pub authorization: String,
    /// `X-Amz-Date`, the timestamp the signature covers.
    pub amz_date: String,
    /// `X-Amz-Security-Token`, when the credentials are temporary.
    pub security_token: Option<String>,
}

impl Debug for SignedHeaders {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignedHeaders")
            .field("authorization", &"<redacted>")
            .field("amz_date", &self.amz_date)
            .field(
                "security_token",
                &self.security_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

type HmacSha256 = Hmac<Sha256>;

/// Signs one request for `config` with `credentials` at `now`.
///
/// The caller sends exactly the headers it passed in [`SigningRequest`]; a
/// header added or changed afterwards invalidates the signature.
#[must_use]
pub fn sign(
    request: &SigningRequest<'_>,
    credentials: &AwsCredentials,
    config: &AwsSigningConfig,
    now: DateTime<Utc>,
) -> SignedHeaders {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date = now.format("%Y%m%d").to_string();

    let mut headers: Vec<(&str, String)> = request
        .headers
        .iter()
        .map(|(name, value)| (*name, (*value).to_owned()))
        .collect();
    headers.push(("x-amz-date", amz_date.clone()));
    if let Some(token) = credentials.session_token() {
        headers.push(("x-amz-security-token", token.to_owned()));
    }
    let header_refs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let (canonical_request, signed_headers) = canonical::build(
        &Canonical {
            method: request.method,
            path: request.path,
            query: request.query,
            headers: header_refs,
            body: request.body,
        },
        config.uri,
    );

    let scope = format!("{date}/{}/{}/aws4_request", config.region, config.service);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(Sha256::digest(canonical_request.as_bytes()).as_slice())
    );

    let key = signing_key(
        credentials.secret_access_key(),
        &date,
        &config.region,
        &config.service,
    );
    let signature = hmac(&key, string_to_sign.as_bytes()).map(|mac| hex(&mac));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={}",
        credentials.access_key_id(),
        signature.unwrap_or_default()
    );
    SignedHeaders {
        authorization,
        amz_date,
        security_token: credentials.session_token().map(ToOwned::to_owned),
    }
}

fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> Vec<u8> {
    let date_key = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes()).unwrap_or_default();
    let region_key = hmac(&date_key, region.as_bytes()).unwrap_or_default();
    let service_key = hmac(&region_key, service.as_bytes()).unwrap_or_default();
    hmac(&service_key, b"aws4_request").unwrap_or_default()
}

fn hmac(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let mut mac = HmacSha256::new_from_slice(key).ok()?;
    mac.update(data);
    Some(mac.finalize().into_bytes().to_vec())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
#[path = "../../tests/unit/sigv4_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/sigv4_debug_tests.rs"]
mod debug_tests;
