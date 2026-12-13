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

    /// Resolves a configured collection route from the service origin.
    ///
    /// This is for protocols whose resource plane is a sibling of the API
    /// version path, while retaining the profile's validated origin.
    ///
    /// # Errors
    /// Rejects a missing or invalid route before constructing a request.
    pub fn endpoint_from_origin(&self, endpoint: Endpoint) -> Result<Url> {
        let path = self.collection_route(endpoint)?;
        let mut url = self.base_url.clone();
        url.set_path("/");
        url.set_query(None);
        url.set_fragment(None);
        url.join(&format!("/{path}"))
            .map_err(|error| Error::InvalidInput(format!("endpoint URL: {error}")))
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
        // A path may carry a protocol query. Parse the assembled URL so an
        // already-escaped model path segment stays escaped exactly once.
        let (path, query) = match path.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (path, None),
        };
        let mut url = self.base_url.as_str().trim_end_matches('/').to_owned();
        let path = path.trim_start_matches('/');
        if !path.is_empty() {
            url.push('/');
            url.push_str(path);
        }
        if let Some(query) = query {
            url.push('?');
            url.push_str(query);
        }
        Url::parse(&url).map_err(|error| Error::InvalidInput(format!("endpoint URL: {error}")))
    }
}
