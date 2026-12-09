//! Encode a protocol payload once, stopping at the configured byte budget.
use crate::{Error, Result};
use std::io::{Error as IoError, Write};

struct Limited {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}
impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(IoError::other("JSON byte budget exhausted"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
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
    let mut writer = Limited {
        bytes: vec![],
        limit,
        exceeded: false,
    };
    match serde_json::to_writer(&mut writer, value) {
        Ok(()) => Ok(writer.bytes),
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
    fn escaping_is_included_in_the_budget() -> Result<()> {
        assert!(matches!(
            encode_json_bounded(&"\n", 3, "body"),
            Err(Error::LimitExceeded { .. })
        ));
        assert_eq!(encode_json_bounded(&"\n", 4, "body")?, br#""\n""#);
        Ok(())
    }
}
