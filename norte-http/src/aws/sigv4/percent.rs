//! Percent-encoding as `SigV4` spells it: every byte but the unreserved ones,
//! uppercase hex, and a decoder for the query string the transport already
//! encoded.

use std::fmt::Write as _;

/// The AWS URI encoding: everything but the unreserved characters, uppercase
/// hex, and a slash only where the caller keeps it.
#[must_use]
pub fn uri_encode(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(bytes.as_ref().len());
    for byte in bytes.as_ref() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(*byte));
        } else {
            out.push('%');
            let _ = write!(out, "{byte:02X}");
        }
    }
    out
}

/// The bytes a percent-encoded string means, with `+` read as a space.
///
/// It is the inverse of the form encoding a URL query carries, which is what
/// the canonical query needs: `SigV4` re-encodes the *values*, so they have to be
/// read back first. An escape that is not followed by two hex digits, or a
/// sequence that is not `UTF-8`, keeps its bytes as they are rather than
/// failing: the signature covers what was sent.
#[must_use]
pub fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut position = 0;
    while let Some(byte) = bytes.get(position).copied() {
        match byte {
            b'+' => {
                out.push(b' ');
                position = position.saturating_add(1);
            }
            b'%' => {
                if let Some(decoded) = bytes
                    .get(position.saturating_add(1)..position.saturating_add(3))
                    .and_then(|pair| {
                        let text = std::str::from_utf8(pair).ok()?;
                        u8::from_str_radix(text, 16).ok()
                    })
                {
                    out.push(decoded);
                    position = position.saturating_add(3);
                } else {
                    out.push(byte);
                    position = position.saturating_add(1);
                }
            }
            other => {
                out.push(other);
                position = position.saturating_add(1);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unreserved_characters_pass_and_the_rest_is_uppercase_hex() {
        assert_eq!(uri_encode("aZ0-_.~"), "aZ0-_.~");
        assert_eq!(uri_encode(":/ @"), "%3A%2F%20%40");
        assert_eq!(uri_encode("é"), "%C3%A9");
    }

    #[test]
    fn a_plus_is_a_space_and_an_escape_is_its_byte() {
        assert_eq!(percent_decode("a+b"), b"a b");
        assert_eq!(percent_decode("a%2Fb"), b"a/b");
        assert_eq!(percent_decode("%E2%82%AC"), "€".as_bytes());
    }

    #[test]
    fn a_broken_escape_keeps_its_bytes() {
        assert_eq!(percent_decode("100%"), b"100%");
        assert_eq!(percent_decode("%zz"), b"%zz");
        assert_eq!(percent_decode("%4"), b"%4");
    }

    #[test]
    fn decoding_then_encoding_is_the_canonical_form() {
        assert_eq!(uri_encode(percent_decode("a%2Fb+c")), "a%2Fb%20c");
    }
}
