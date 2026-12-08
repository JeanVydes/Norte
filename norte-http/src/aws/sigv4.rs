//! The signer: a request's canonical form, hashed and signed.
//!
//! Reference: the AWS Signature Version 4 process. It signs what is actually
//! sent, so it runs after the URL is resolved, the body serialized and every
//! header set, immediately before each attempt. A retry signs again, because
//! `X-Amz-Date` is part of the string to sign.

use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use super::AwsCredentials;

/// The region and service a request is signed for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwsSigningConfig {
    region: String,
    service: String,
}

impl AwsSigningConfig {
    /// A signing scope for `service` in `region`, such as `bedrock` in
    /// `us-east-1`.
    #[must_use]
    pub fn new(region: impl Into<String>, service: impl Into<String>) -> Self {
        Self {
            region: region.into(),
            service: service.into(),
        }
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
}

/// Everything a signature covers: what is sent, to where, and for whom.
#[derive(Clone, Debug)]
pub struct SigningRequest<'a> {
    /// The `HTTP` method, uppercase.
    pub method: &'a str,
    /// The canonical `URI` path, already encoded once.
    pub path: &'a str,
    /// The canonical query string, sorted and encoded, or empty.
    pub query: &'a str,
    /// The headers that are sent, by their lowercase name.
    pub headers: Vec<(&'a str, &'a str)>,
    /// The bytes of the body, exactly as they will be sent.
    pub body: &'a [u8],
}

/// The headers a signature adds to a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedHeaders {
    /// `Authorization`, with the signature.
    pub authorization: String,
    /// `X-Amz-Date`, the timestamp the signature covers.
    pub amz_date: String,
    /// `X-Amz-Security-Token`, when the credentials are temporary.
    pub security_token: Option<String>,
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

    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    headers.push(("x-amz-date".to_owned(), amz_date.clone()));
    if let Some(token) = credentials.session_token() {
        headers.push(("x-amz-security-token".to_owned(), token.to_owned()));
    }
    headers.sort_by(|left, right| left.0.cmp(&right.0));

    let canonical_headers = headers
        .iter()
        .fold(String::new(), |mut text, (name, value)| {
            let _ = writeln!(text, "{name}:{}", value.trim());
            text
        });
    let signed_headers: String = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let payload_hash = hex(Sha256::digest(request.body).as_slice());
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        request.method,
        canonical_uri(request.path),
        request.query,
        canonical_headers,
        signed_headers,
        payload_hash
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

/// The canonical `URI` of a path as the transport will send it.
///
/// The path a `URL` carries is already percent-encoded once, and AWS signs the
/// encoding of the path it *means*: the resource path with every segment in its
/// own encoding. So each escape is kept as it is (it decodes to a byte AWS would
/// encode exactly the same way) and every literal character is encoded. Slashes
/// stay, because they separate segments.
///
/// This is what makes an ARN model id signable: `:` and `@` travel literally on
/// the wire, and both the signature and the server's own canonicalization turn
/// them into `%3A` and `%40`.
fn canonical_uri(path: &str) -> String {
    if path.is_empty() {
        return "/".to_owned();
    }
    path.split('/')
        .map(canonical_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// One path segment, keeping the escapes it already carries.
///
/// A `%` followed by two hex digits is one escape of the transport's encoding,
/// so it is copied as it is; anything else is a literal character of the
/// segment and is encoded on its own. Working over `char_indices` means a
/// multi-byte character is never split between two steps.
fn canonical_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    let mut position = 0;
    for (start, character) in segment.char_indices() {
        if start < position {
            continue;
        }
        if character == '%' {
            if let Some(escape) = segment.get(start..start.saturating_add(3)) {
                let digits = escape.get(1..);
                if digits.is_some_and(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
                    && digits.is_some_and(|digits| digits.len() == 2)
                {
                    out.push_str(escape);
                    position = start.saturating_add(3);
                    continue;
                }
            }
        }
        let mut buffer = [0; 4];
        out.push_str(&uri_encode(character.encode_utf8(&mut buffer)));
        position = start.saturating_add(character.len_utf8());
    }
    out
}

/// The AWS URI encoding: everything but the unreserved characters, uppercase
/// hex, and a slash only where the caller keeps it.
#[must_use]
pub fn uri_encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            let _ = write!(out, "{byte:02X}");
        }
    }
    out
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
