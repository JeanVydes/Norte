//! The signer against AWS's published vectors.
//!
//! The values are AWS's own example, from its Signature Version 4 test suite
//! (`get-vanilla`): a fixed time, a fixed key and a fixed request. A signer
//! that agrees with one of them for the wrong reason is still wrong, so the
//! request, the scope and the expected signature all come from the published
//! example rather than from this code.

use chrono::{TimeZone, Utc};

use super::*;
use crate::aws::AwsSigV4;

fn time() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2015, 8, 30, 12, 36, 0)
        .single()
        .expect("time")
}

fn credentials() -> AwsCredentials {
    AwsCredentials::new("AKIDEXAMPLE", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY")
}

fn vanilla() -> SigningRequest<'static> {
    SigningRequest {
        method: "GET",
        path: "/",
        query: "",
        headers: vec![("host", "example.amazonaws.com")],
        body: b"",
    }
}

#[test]
fn the_get_vanilla_vector_signs() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let signed = sign(&vanilla(), &credentials(), &config, time());
    assert_eq!(signed.amz_date, "20150830T123600Z");
    assert_eq!(
        signed.authorization,
        "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
         SignedHeaders=host;x-amz-date, \
         Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
    );
}

#[test]
fn a_session_token_is_signed_and_reported() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let temporary = credentials().with_session_token("token");
    let signed = sign(&vanilla(), &temporary, &config, time());
    assert_eq!(signed.security_token.as_deref(), Some("token"));
    assert!(
        signed
            .authorization
            .contains("SignedHeaders=host;x-amz-date;x-amz-security-token"),
        "{}",
        signed.authorization
    );
}

#[test]
fn another_timestamp_is_another_signature() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let later = time() + chrono::Duration::seconds(1);
    assert_ne!(
        sign(&vanilla(), &credentials(), &config, time()).authorization,
        sign(&vanilla(), &credentials(), &config, later).authorization
    );
}

#[test]
fn the_body_is_part_of_the_signature() {
    let request = |body: &'static [u8]| SigningRequest {
        method: "POST",
        path: "/model/x/converse",
        query: "",
        headers: vec![("host", "bedrock-runtime.us-east-1.amazonaws.com")],
        body,
    };
    let config = AwsSigningConfig::new("us-east-1", "bedrock");
    let first = sign(&request(b"{\"a\":1}"), &credentials(), &config, time());
    let second = sign(&request(b"{\"a\":2}"), &credentials(), &config, time());
    assert_ne!(first.authorization, second.authorization);
}

#[test]
fn an_arn_path_is_encoded_once_per_segment() {
    // The slashes stay, every other reserved character is encoded once.
    assert_eq!(
        uri_encode("arn:aws:bedrock:us-east-1:123:inference-profile/us.anthropic.claude"),
        "arn%3Aaws%3Abedrock%3Aus-east-1%3A123%3Ainference-profile%2Fus.anthropic.claude"
    );
    assert_eq!(
        uri_encode("us.anthropic.claude-sonnet-4-5-v1:0"),
        "us.anthropic.claude-sonnet-4-5-v1%3A0"
    );
}

#[test]
fn an_arn_signs_with_its_escapes_encoded_again() {
    // The path the transport sends for an ARN model id is encoded once already;
    // the general rule signs the encoding of that, which is what the AWS SDK
    // for Rust configures for ConverseStream (`double_uri_encode = true`).
    let request = SigningRequest {
        method: "POST",
        path: "/model/arn%3Aaws%3Abedrock%3Aus-east-1%3A123%3Ainference-profile%2Fus.anthropic.claude/converse-stream",
        query: "",
        headers: vec![("host", "bedrock-runtime.us-east-1.amazonaws.com")],
        body: b"{}",
    };
    let config = AwsSigningConfig::new("us-east-1", "bedrock");
    let doubled = sign(&request, &credentials(), &config, time());
    let kept = sign(
        &request,
        &credentials(),
        &config
            .clone()
            .with_uri_canonicalization(UriCanonicalization {
                double_encode: false,
                ..UriCanonicalization::default()
            }),
        time(),
    );
    assert_ne!(
        doubled.authorization, kept.authorization,
        "the escapes are signed as `%253A` under the general rule"
    );
    // The general rule is the policy of the default configuration.
    assert_eq!(
        doubled.authorization,
        sign(
            &request,
            &credentials(),
            &AwsSigningConfig::new("us-east-1", "bedrock"),
            time()
        )
        .authorization
    );
}

#[test]
fn a_configuration_that_keeps_escapes_signs_differently() {
    let path = "/model/arn%3Aaws/converse";
    let request = SigningRequest {
        method: "POST",
        path,
        query: "",
        headers: vec![("host", "bedrock-runtime.us-east-1.amazonaws.com")],
        body: b"{}",
    };
    let general = AwsSigningConfig::new("us-east-1", "bedrock");
    let keep = general
        .clone()
        .with_uri_canonicalization(UriCanonicalization {
            double_encode: false,
            ..UriCanonicalization::default()
        });
    assert_ne!(
        sign(&request, &credentials(), &general, time()).authorization,
        sign(&request, &credentials(), &keep, time()).authorization,
        "the policy is part of what is signed"
    );
}

#[test]
fn the_secrets_never_reach_debug() {
    let signed = AwsSigV4::new(
        credentials().with_session_token("secret-token"),
        AwsSigningConfig::new("us-east-1", "bedrock"),
    );
    let rendered = format!("{signed:?}");
    assert!(rendered.contains("AKIDEXAMPLE"), "{rendered}");
    assert!(!rendered.contains("wJalrXUtnFEMI"), "{rendered}");
    assert!(!rendered.contains("secret-token"), "{rendered}");
}

#[test]
fn the_query_is_signed_as_its_values() {
    let request = SigningRequest {
        query: "Action=List&Version=1&prefix=a%2Fb&space=a+b",
        ..vanilla()
    };
    let config = AwsSigningConfig::new("us-east-1", "service");
    let signed = sign(&request, &credentials(), &config, time());
    // The canonical query is a%2Fb, a%20b, Action, Version sorted; the
    // signature must not depend on how the transport spelled the space.
    let same = SigningRequest {
        query: "Version=1&space=a%20b&prefix=a%2Fb&Action=List",
        ..vanilla()
    };
    assert_eq!(
        signed.authorization,
        sign(&same, &credentials(), &config, time()).authorization,
        "order and space spelling of the query do not change what is signed"
    );
}

#[test]
fn a_header_with_inner_whitespace_is_signed_folded() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let one = SigningRequest {
        headers: vec![("host", "example.amazonaws.com"), ("x-note", "a  b")],
        ..vanilla()
    };
    let two = SigningRequest {
        headers: vec![("host", "example.amazonaws.com"), ("x-note", "a b")],
        ..vanilla()
    };
    assert_eq!(
        sign(&one, &credentials(), &config, time()).authorization,
        sign(&two, &credentials(), &config, time()).authorization
    );
}

#[test]
fn a_repeated_header_is_one_name_with_both_values() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let repeated = SigningRequest {
        headers: vec![
            ("host", "example.amazonaws.com"),
            ("x-note", "a"),
            ("x-note", "b"),
        ],
        ..vanilla()
    };
    let joined = SigningRequest {
        headers: vec![("host", "example.amazonaws.com"), ("x-note", "a,b")],
        ..vanilla()
    };
    assert_eq!(
        sign(&repeated, &credentials(), &config, time()).authorization,
        sign(&joined, &credentials(), &config, time()).authorization
    );
}

#[test]
fn the_header_name_case_does_not_change_the_signature() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let lower = SigningRequest {
        headers: vec![("host", "example.amazonaws.com"), ("x-note", "v")],
        ..vanilla()
    };
    let upper = SigningRequest {
        headers: vec![("Host", "example.amazonaws.com"), ("X-Note", "v")],
        ..vanilla()
    };
    assert_eq!(
        sign(&lower, &credentials(), &config, time()).authorization,
        sign(&upper, &credentials(), &config, time()).authorization
    );
}

#[test]
fn a_host_with_a_port_is_signed_as_it_is() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let request = SigningRequest {
        headers: vec![("host", "127.0.0.1:8080")],
        ..vanilla()
    };
    // The request's Debug reports its shape, never a header value: a header may
    // be an authorization, so none is printed, host or not.
    let debug = format!("{request:?}");
    assert!(!debug.contains("127.0.0.1:8080"), "{debug}");
    let signed = sign(&request, &credentials(), &config, time());
    assert!(
        signed
            .authorization
            .contains("SignedHeaders=host;x-amz-date")
    );
}

#[test]
fn a_temporary_credential_signs_its_token_into_the_headers() {
    let config = AwsSigningConfig::new("us-east-1", "service");
    let temporary = credentials().with_session_token("token");
    let signed = sign(&vanilla(), &temporary, &config, time());
    // The token is part of the canonical headers, so the same request
    // without it signs differently.
    assert_ne!(
        signed.authorization,
        sign(&vanilla(), &credentials(), &config, time()).authorization
    );
}
