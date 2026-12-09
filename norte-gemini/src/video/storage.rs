//! Cloud resource and storage namespaces accepted by the video operation.
use norte_core::{Error, Result};
pub(crate) fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !matches!(s, "." | "..")
}
pub(super) fn gcs(uri: &str) -> Result<&str> {
    let url = url::Url::parse(uri)
        .map_err(|_| Error::InvalidInput("invalid Cloud Storage URI".into()))?;
    if url.scheme() != "gs"
        || url.host_str().is_none()
        || url.path().len() < 2
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(Error::InvalidInput(
            "expected a Cloud Storage object or directory".into(),
        ));
    }
    Ok(uri)
}
