//! Where a path goes on a profile's base `URL`.

use url::Url;

use norte_core::{Error, Result};

use crate::vendor::VendorProfile;

impl VendorProfile {
    /// Joins `path` onto the base URL, keeping the base path intact even when it
    /// has no trailing slash.
    ///
    /// An absolute `http` or `https` `URL` is returned as it is: a provider
    /// hands out transfer and download locations on hosts of its own, and
    /// joining one onto the API base would address the wrong place.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when the joined `URL` is invalid.
    pub fn endpoint(&self, path: &str) -> Result<Url> {
        if let Ok(url) = Url::parse(path) {
            if matches!(url.scheme(), "http" | "https") {
                return Ok(url);
            }
        }
        let mut base = self.base_url.clone();
        // The base path is a prefix, not a directory: `v1` and `v1/` have to
        // join `chat` the same way, or an endpoint loses a segment.
        let mut segments = base.path_segments_mut().map_err(|()| {
            Error::InvalidInput("endpoint: the base URL cannot be a base".to_owned())
        })?;
        segments.pop_if_empty();
        for segment in path.split('/').filter(|segment| !segment.is_empty()) {
            segments.push(segment);
        }
        drop(segments);
        Ok(base)
    }
}
