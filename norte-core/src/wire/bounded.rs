//! Encode a protocol payload once, stopping at the configured byte budget.
use crate::{Error, Result};
use std::io::{Error as IoError, Write};

enum Failure {
    Limit,
    Sink(IoError),
}

impl Failure {
    // Keep the original error for the caller; only the signal is passed to Serde.
    fn signal(&self) -> IoError {
        match self {
            Self::Limit => IoError::other("JSON byte budget exhausted"),
            Self::Sink(cause) => cause.kind().into(),
        }
    }
}

struct Limited<W> {
    sink: W,
    remaining: usize,
    failure: Option<Failure>,
}

impl<W> Limited<W> {
    fn new(sink: W, limit: usize) -> Self {
        Self {
            sink,
            remaining: limit,
            failure: None,
        }
    }

    fn stop(&mut self, failure: Failure) -> IoError {
        let signal = failure.signal();
        self.failure = Some(failure);
        signal
    }

    fn finish(
        self,
        encoded: serde_json::Result<()>,
        limit: usize,
        label: &'static str,
    ) -> Result<W> {
        match self.failure {
            Some(Failure::Limit) => Err(Error::LimitExceeded {
                what: label.to_owned(),
                limit,
            }),
            Some(Failure::Sink(cause)) => Err(Error::Io(cause)),
            None => encoded.map(|()| self.sink).map_err(Into::into),
        }
    }
}

impl<W: Write> Write for Limited<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(failure) = &self.failure {
            return Err(failure.signal());
        }
        if buf.len() > self.remaining {
            return Err(self.stop(Failure::Limit));
        }
        match self.sink.write(buf) {
            Ok(0) => Err(self.stop(Failure::Sink(std::io::ErrorKind::WriteZero.into()))),
            Ok(written) if written <= buf.len() => {
                self.remaining = self.remaining.saturating_sub(written);
                Ok(written)
            }
            Ok(_) => Err(self.stop(Failure::Sink(std::io::ErrorKind::InvalidData.into()))),
            Err(cause) if cause.kind() == std::io::ErrorKind::Interrupted => Err(cause),
            Err(cause) => Err(self.stop(Failure::Sink(cause))),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(failure) = &self.failure {
            return Err(failure.signal());
        }
        match self.sink.flush() {
            Err(cause) if cause.kind() != std::io::ErrorKind::Interrupted => {
                Err(self.stop(Failure::Sink(cause)))
            }
            other => other,
        }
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

/// Serialize once into a caller-owned sink, limiting the encoded JSON bytes
/// (including escaping). Returns the sink on success, without flushing it.
/// Use a private buffer when publishing the result must be all-or-nothing.
///
/// # Errors
/// [`Error::LimitExceeded`] means the serializer tried to exceed `limit`.
/// Sink failures preserve their original [`Error::Io`] cause; serialization
/// errors are [`Error::Json`]. The first budget or sink failure is final.
/// Any failure may leave a prefix in the sink; it must not be published as
/// a successful result. Successful encoding does not establish durability.
///
/// # Examples
/// ```
/// use norte_core::wire::write_json_bounded;
/// use std::io::Cursor;
///
/// let mut backing = [0; 32];
/// let sink = Cursor::new(backing.as_mut_slice());
/// let used = write_json_bounded(&"line\n", 32, "answer", sink)?.position();
/// assert_eq!(used, 8); // Only this prefix is the encoded value.
/// # Ok::<(), norte_core::Error>(())
/// ```
pub fn write_json_bounded<W: Write>(
    value: &impl serde::Serialize,
    limit: usize,
    label: &'static str,
    sink: W,
) -> Result<W> {
    let mut writer = Limited::new(sink, limit);
    let encoded = serde_json::to_writer(&mut writer, value);
    writer.finish(encoded, limit, label)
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
    fn caller_buffer_distinguishes_encoded_limit_from_short_sink() -> Result<()> {
        use std::io::{Cursor, ErrorKind};
        let value = ["x\n", "é"];
        let expected = r#"["x\n","é"]"#.as_bytes();
        let mut backing = [0x7f; 32];
        let mut sink = Cursor::new(backing.as_mut_slice());
        write_json_bounded(&value, expected.len(), "result", &mut sink)?;
        let used = usize::try_from(sink.position()).expect("bounded array length");
        assert_eq!(backing.get(..used), Some(expected));
        assert_eq!(backing.get(used), Some(&0x7f));

        let mut scratch = [0; 32];
        let mut sink = Cursor::new(scratch.as_mut_slice());
        let max = expected.len().saturating_sub(1);
        assert!(matches!(
            write_json_bounded(&value, max, "result", &mut sink),
            Err(Error::LimitExceeded { what, limit }) if what == "result" && limit == max
        ));
        let used = usize::try_from(sink.position()).expect("bounded array length");
        assert!((1..=max).contains(&used));
        assert_eq!(scratch.get(..used), expected.get(..used));

        let mut short = [0; 2];
        assert!(matches!(
            write_json_bounded(&value, expected.len(), "result", short.as_mut_slice()),
            Err(Error::Io(cause)) if cause.kind() == ErrorKind::WriteZero
        ));
        assert_eq!(short.as_slice(), b"[\"");
        Ok(())
    }

    #[test]
    fn only_acknowledged_bytes_are_charged_and_first_failure_survives_finalization() {
        struct Short<'a> {
            prefix: &'a mut Vec<u8>,
            interrupted: bool,
        }
        impl Write for Short<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                if !self.interrupted {
                    self.interrupted = true;
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                if self.prefix.is_empty() && !bytes.is_empty() {
                    self.prefix.extend(bytes.first());
                    return Ok(1);
                }
                Err(IoError::from_raw_os_error(12_345))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut prefix = Vec::new();
        let mut writer = Limited::new(
            Short {
                prefix: &mut prefix,
                interrupted: false,
            },
            2,
        );
        assert!(writer.write_all(b"ab").is_err());
        assert_eq!(writer.remaining, 1);
        assert!(writer.write(b"c").is_err());
        // Even successful outer serializer completion cannot overwrite the sink failure.
        assert!(
            matches!(writer.finish(Ok(()), 2, "result"), Err(Error::Io(cause))
            if cause.raw_os_error() == Some(12_345))
        );
        assert_eq!(prefix, b"a");

        let mut exhausted = Limited::new(std::io::sink(), 0);
        assert_eq!(exhausted.write(&[]).expect("empty write"), 0);
        assert!(exhausted.write(b"a").is_err());
        assert!(matches!(
            exhausted.finish(Ok(()), 0, "result"),
            Err(Error::LimitExceeded { limit: 0, .. })
        ));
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
