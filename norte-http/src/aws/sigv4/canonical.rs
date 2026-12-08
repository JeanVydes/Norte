//! The canonical request: the exact text `SigV4` hashes and signs.
//!
//! Every part follows the AWS specification: the method, the canonical URI, the
//! canonical query string, the canonical headers with the names they are signed
//! under, and the hash of the payload. It is built from what the transport will
//! send, so the signature covers the request and not the intention of one.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use super::UriCanonicalization;
use super::percent::{percent_decode, uri_encode};

/// The parts of one request, as the signature sees them.
pub(super) struct Canonical<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub headers: Vec<(&'a str, &'a str)>,
    pub body: &'a [u8],
}

/// The canonical request text, and the headers it was signed under.
pub(super) fn build(request: &Canonical<'_>, uri: UriCanonicalization) -> (String, String) {
    // Names are lowercase and sorted, and a repeated name is one header whose
    // values are comma-joined in the order they were sent.
    let mut headers: Vec<(String, String)> = Vec::new();
    for (name, value) in &request.headers {
        let name = name.to_ascii_lowercase();
        let value = normalize_value(value);
        match headers.iter_mut().find(|(held, _)| *held == name) {
            Some((_, held)) => {
                held.push(',');
                held.push_str(&value);
            }
            None => headers.push((name, value)),
        }
    }
    headers.sort_by(|left, right| left.0.cmp(&right.0));

    let mut canonical_headers = String::new();
    for (name, value) in &headers {
        let _ = writeln!(canonical_headers, "{name}:{value}");
    }
    let signed_headers = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let payload_hash = hex(Sha256::digest(request.body).as_slice());
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        request.method,
        canonical_uri(request.path, uri),
        canonical_query(request.query),
        canonical_headers,
        signed_headers,
        payload_hash
    );
    (canonical_request, signed_headers)
}

/// The canonical URI: normalized when the policy says so, then encoded, once or
/// twice.
///
/// The slashes between segments stay: they are separators, not data, and the
/// AWS rule encodes every other reserved character. With double encoding on,
/// the `%` of an escape is itself encoded (`%3A` becomes `%253A`), which is the
/// general rule; with it off, the escape is kept as it is.
fn canonical_uri(path: &str, uri: UriCanonicalization) -> String {
    let path = if path.is_empty() { "/" } else { path };
    let path = if uri.normalize_path {
        normalize(path)
    } else {
        path.to_owned()
    };
    path.split('/')
        .map(|segment| {
            let encoded = uri_encode(segment.as_bytes());
            if uri.double_encode {
                encoded
            } else {
                // The escapes the URL already carried are kept as one escape:
                // encoding again would be the double encoding this policy
                // turned off.
                let escape = uri_encode(b"%");
                encoded.replace(&escape, "%")
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The canonical query string: every pair decoded and encoded again, sorted by
/// name and then by value, repeated names kept, and an empty value written as
/// an empty one.
///
/// The transport sends the query already form-encoded (a space is `+` or `%20`,
/// a slash may be `%2F`), and `SigV4` signs the encoding of the *values*: so each
/// half is read back to its bytes first, then encoded the AWS way. Encoding the
/// text as it arrived would sign `%252F` for a value that is `%2F` on the wire.
fn canonical_query(query: &str) -> String {
    let mut pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (
                uri_encode(percent_decode(name)),
                uri_encode(percent_decode(value)),
            )
        })
        .collect();
    pairs.sort();
    pairs
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// One header value, as `SigV4` canonicalizes it: surrounding whitespace removed
/// and every run of inner whitespace folded to one space.
fn normalize_value(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Removes the dot segments of a path, as `RFC 3986` section 5.2.4 does, so two
/// spellings of one resource sign the same.
fn normalize(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').collect();
    for (position, segment) in segments.iter().enumerate() {
        let last = position.saturating_add(1) == segments.len();
        match *segment {
            "." => {
                if last {
                    out.push("");
                }
            }
            ".." => {
                out.pop();
                if last {
                    out.push("");
                }
            }
            other => out.push(other),
        }
    }
    let joined = out.join("/");
    if joined.starts_with('/') {
        joined
    } else {
        format!("/{joined}")
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(path: &str, uri: UriCanonicalization) -> String {
        canonical_uri(path, uri)
    }

    #[test]
    fn a_reserved_character_is_encoded() {
        let path = "/model/anthropic.claude-sonnet-4-5-v1:0/converse-stream";
        let expected = "/model/anthropic.claude-sonnet-4-5-v1%3A0/converse-stream";
        assert_eq!(canonical(path, UriCanonicalization::default()), expected);
        assert_eq!(
            canonical(
                path,
                UriCanonicalization {
                    double_encode: false,
                    ..UriCanonicalization::default()
                }
            ),
            expected,
            "a literal character has one encoding, whether or not escapes are kept"
        );
    }

    #[test]
    fn an_arn_keeps_its_separators_and_encodes_the_rest() {
        let path = "/model/arn:aws:bedrock:us-east-1:123456789:inference-profile/us.anthropic.claude/converse-stream";
        assert_eq!(
            canonical(path, UriCanonicalization::default()),
            "/model/arn%3Aaws%3Abedrock%3Aus-east-1%3A123456789%3Ainference-profile/us.anthropic.claude/converse-stream"
        );
    }

    #[test]
    fn an_escape_already_in_the_path_is_encoded_again_by_default() {
        assert_eq!(
            canonical("/model/arn%3Aaws/converse", UriCanonicalization::default()),
            "/model/arn%253Aaws/converse"
        );
    }

    #[test]
    fn a_dot_segment_is_normalized_away() {
        assert_eq!(
            canonical("/model/./x/../y/converse", UriCanonicalization::default()),
            "/model/y/converse"
        );
        assert_eq!(
            canonical(
                "/model/./x/../y/converse",
                UriCanonicalization {
                    normalize_path: false,
                    ..UriCanonicalization::default()
                }
            ),
            "/model/./x/../y/converse"
        );
    }

    #[test]
    fn an_empty_path_is_the_root() {
        assert_eq!(canonical("", UriCanonicalization::default()), "/");
    }

    #[test]
    fn the_query_is_sorted_and_each_half_encoded_once() {
        // A value the transport already encoded is signed as its value: the
        // slash is `%2F`, not `%252F`, and a space is `%20` however it travelled.
        assert_eq!(
            canonical_query("b=2&a=1&a=0&token=a%2Fb&empty=&space=a+b"),
            "a=0&a=1&b=2&empty=&space=a%20b&token=a%2Fb"
        );
    }

    #[test]
    fn a_repeated_parameter_keeps_every_value_in_order() {
        assert_eq!(canonical_query("x=2&x=1&x=1"), "x=1&x=1&x=2");
    }

    #[test]
    fn a_header_value_folds_its_whitespace() {
        assert_eq!(normalize_value("  a   b\tc  "), "a b c");
        assert_eq!(normalize_value(""), "");
    }
}
