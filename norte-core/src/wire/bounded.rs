//! Encode a protocol payload once, stopping at the configured byte budget.
use crate::{Error, Result};
use std::io::{Error as IoError, Write};

struct Limited<W> {
    sink: W,
    remaining: usize,
    exceeded: bool,
}
impl<W: Write> Write for Limited<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let Some(remaining) = self.remaining.checked_sub(buf.len()) else {
            self.exceeded = true;
            return Err(IoError::other("JSON byte budget exhausted"));
        };
        self.sink.write_all(buf)?;
        self.remaining = remaining;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.sink.flush()
    }
}
/// Serialize a wire value under a byte budget (including JSON escaping).
/// Does not allocate the full oversized body and then reject it.
///
/// # Errors
/// Returns a limit error for oversized output or the original encoding error.
pub fn encode_json_bounded(
    value: &impl serde::Serialize,
    limit: usize,
    label: &'static str,
) -> Result<Vec<u8>> {
    write_json_bounded(value, limit, label, Vec::new())
}

/// Check the exact serialized size, including escaping, without keeping JSON
/// that would immediately be discarded. Does not avoid serialization itself.
pub(crate) fn check_json_bounded(
    value: &impl serde::Serialize,
    limit: usize,
    label: &'static str,
) -> Result<()> {
    write_json_bounded(value, limit, label, std::io::sink()).map(|_| ())
}

fn write_json_bounded<W: Write>(
    value: &impl serde::Serialize,
    limit: usize,
    label: &'static str,
    sink: W,
) -> Result<W> {
    let mut writer = Limited {
        sink,
        remaining: limit,
        exceeded: false,
    };
    match serde_json::to_writer(&mut writer, value) {
        Ok(()) => Ok(writer.sink),
        Err(_) if writer.exceeded => Err(Error::LimitExceeded {
            what: label.to_owned(),
            limit,
        }),
        Err(err) => Err(err.into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_sinks_enforce_the_serialized_byte_threshold() -> Result<()> {
        let row = ["line\n\t\u{1}\\\"", "🪶", ""];
        let expected = serde_json::to_vec(&row)?;
        for limit in 0..=expected.len() {
            let kept = encode_json_bounded(&row, limit, "probe");
            let checked = check_json_bounded(&row, limit, "probe");
            if limit == expected.len() {
                assert_eq!(kept?, expected);
                checked?;
            } else {
                for result in [kept.map(drop), checked] {
                    assert!(matches!(result, Err(Error::LimitExceeded {what, limit: n})
                        if what == "probe" && n == limit));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn serialization_errors_keep_their_identity_in_both_sinks() {
        struct Fails;
        impl serde::Serialize for Fails {
            fn serialize<S: serde::Serializer>(
                &self,
                _: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("invalid fixture"))
            }
        }
        // At zero bytes the array's opening bracket fails before its first
        // item is visited. At one byte the item's own error must survive.
        for (limit, is_limit) in [(0, true), (1, false)] {
            for result in [
                encode_json_bounded(&[Fails], limit, "probe").map(drop),
                check_json_bounded(&[Fails], limit, "probe"),
            ] {
                let err = result.expect_err("the fixture always fails");
                assert_eq!(matches!(&err, Error::LimitExceeded { .. }), is_limit);
                if !is_limit {
                    assert!(err.to_string().contains("invalid fixture"));
                }
            }
        }
    }
}
