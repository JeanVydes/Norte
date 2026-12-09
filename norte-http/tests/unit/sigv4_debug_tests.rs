//! What a `Debug` of the signing types may reveal.
//!
//! The values are fictitious but shaped like the real ones, and each is checked
//! against every representation a log could hold: the request (whose body is a
//! prompt and whose headers carry an authorization), the signed headers (whose
//! authorization is the signature and whose session token is a credential), and
//! the credentials themselves.

use chrono::{TimeZone, Utc};

use super::*;
use crate::aws::AwsSigV4;

const SECRET: &str = "wJalrXUtnFEMI-secret";
const TOKEN: &str = "session-token-value";
const PROMPT: &str = "the user's private prompt";

fn request<'a>(headers: &'a [(&'a str, &'a str)], body: &'a [u8]) -> SigningRequest<'a> {
    SigningRequest {
        method: "POST",
        path: "/model/x/converse",
        query: "",
        headers: headers.to_vec(),
        body,
    }
}

#[test]
fn the_request_debug_shows_no_body_and_no_header_value() {
    let headers = [("authorization", "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE")];
    let debug = format!("{:?}", request(&headers, PROMPT.as_bytes()));
    assert!(!debug.contains(PROMPT), "{debug}");
    assert!(!debug.contains("AKIDEXAMPLE"), "{debug}");
    assert!(debug.contains("body_len"), "{debug}");
}

#[test]
fn the_signed_headers_debug_hides_the_signature_and_the_token() {
    let time = Utc
        .with_ymd_and_hms(2015, 8, 30, 12, 36, 0)
        .single()
        .expect("time");
    let credentials = AwsCredentials::new("AKIDEXAMPLE", SECRET).with_session_token(TOKEN);
    let signed = sign(
        &request(&[("host", "example.amazonaws.com")], b""),
        &credentials,
        &AwsSigningConfig::new("us-east-1", "bedrock"),
        time,
    );
    assert!(!signed.authorization.is_empty(), "the value is there");
    let debug = format!("{signed:?}");
    assert!(!debug.contains(&signed.authorization), "{debug}");
    assert!(!debug.contains(TOKEN), "{debug}");
    assert!(debug.contains("20150830T123600Z"), "{debug}");
}

#[test]
fn the_credentials_debug_hides_the_secret_and_the_token() {
    let credentials = AwsCredentials::new("AKIDEXAMPLE", SECRET).with_session_token(TOKEN);
    let debug = format!("{credentials:?}");
    assert!(debug.contains("AKIDEXAMPLE"), "the key id is not a secret");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(!debug.contains(TOKEN), "{debug}");
}

#[test]
fn the_scheme_debug_hides_what_its_credentials_hide() {
    let scheme = AwsSigV4::new(
        AwsCredentials::new("AKIDEXAMPLE", SECRET).with_session_token(TOKEN),
        AwsSigningConfig::new("us-east-1", "bedrock"),
    );
    let debug = format!("{scheme:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(!debug.contains(TOKEN), "{debug}");
}

#[test]
fn an_auth_scheme_debug_hides_a_bearer_token() {
    let scheme = crate::AuthScheme::bearer("sk-live-123");
    let debug = format!("{scheme:?}");
    assert!(!debug.contains("sk-live-123"), "{debug}");
}
