//! Where a path goes on a profile's base `URL`.

use url::Url;

use norte_core::{Error, Result};

use crate::vendor::VendorProfile;

use norte_types::Endpoint;

impl VendorProfile {
    /// The declared model-independent resource prefix. Unlike a listing that
    /// removes a model placeholder, a job collection has no model template,
    /// query, or fragment. Its relative path is resolved by canonical preparation.
    ///
    /// # Errors
    /// Rejects missing or non-relative resource paths before any authenticated request.
    pub fn collection_route(&self, endpoint: Endpoint) -> Result<&str> {
        let path = self
            .endpoints
            .get(&endpoint)
            .map(|s| s.trim_end_matches('/'))
            .filter(|s| {
                !s.is_empty()
                    && !s.starts_with('/')
                    && !s.contains(['{', '}', '?', '#', ':', '\\'])
                    && s.split('/').all(|part| !matches!(part, "" | "." | ".."))
            })
            .ok_or_else(|| {
                Error::InvalidInput(format!(
                    "missing or invalid relative {} collection on profile {}",
                    endpoint.as_str(),
                    self.provider
                ))
            })?;
        self.endpoint(path)?;
        Ok(path)
    }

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
        // A path may carry a query: it is joined as segments and then set as
        // the query, or `?` would be encoded as part of the last segment.
        let (path, query) = match path.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (path, None),
        };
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
        if let Some(query) = query {
            base.set_query(Some(query));
        }
        Ok(base)
    }
}
