use std::collections::BTreeMap;

use url::Url;

use norte_core::{Error, ProviderId, Result, WireFamily};

use crate::auth::AuthScheme;
use crate::quirk::{Quirk, Quirks};

/// Everything that makes a wire-compatible vendor reachable: where to send
/// requests, how to authenticate, which extra headers to attach and which known
/// deviations to honour.
///
/// The framework ships no vendor table. Hosts build a profile from their own
/// configuration and hand it to an adapter.
#[derive(Clone, Debug)]
pub struct VendorProfile {
    /// The provider this profile reaches.
    pub provider: ProviderId,
    /// The wire family the provider speaks.
    pub wire: WireFamily,
    /// Where requests are sent.
    pub base_url: Url,
    /// How requests are authenticated.
    pub auth: AuthScheme,
    /// Extra headers attached to every request.
    pub headers: BTreeMap<String, String>,
    /// The deviations this provider has from the expected wire behavior.
    pub quirks: Quirks,
}

impl VendorProfile {
    /// A profile for `provider` on `wire`, with `base_url` and no auth, extra
    /// headers or quirks.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when `base_url` is not a valid absolute
    /// `URL`.
    pub fn new(provider: ProviderId, wire: WireFamily, base_url: &str) -> Result<Self> {
        let base_url = Url::parse(base_url)
            .map_err(|error| Error::InvalidInput(format!("vendor base url: {error}")))?;
        Ok(Self {
            provider,
            wire,
            base_url,
            auth: AuthScheme::None,
            headers: BTreeMap::new(),
            quirks: Quirks::new(),
        })
    }

    /// Sets the authentication scheme.
    #[must_use]
    pub fn with_auth(mut self, auth: AuthScheme) -> Self {
        self.auth = auth;
        self
    }

    /// Adds one header attached to every request.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Declares a known deviation from this profile's wire behavior.
    #[must_use]
    pub fn with_quirk(mut self, quirk: Quirk) -> Self {
        self.quirks.insert(quirk);
        self
    }

    /// Checks that all declared quirks have a meaning for the adapter.
    ///
    /// # Errors
    ///
    /// Returns an error naming the first quirk that the adapter cannot apply.
    pub fn validate_quirks(&self, supported: &[Quirk]) -> Result<()> {
        if let Some(quirk) = self.quirks.iter().find(|quirk| !supported.contains(quirk)) {
            return Err(Error::InvalidInput(format!(
                "quirk {quirk:?} is not applicable to wire {}",
                self.wire
            )));
        }
        Ok(())
    }

    /// Checks that the adapter can encode the requested neutral parameters.
    ///
    /// # Errors
    ///
    /// Returns a capability error if the adapter cannot encode a requested field.
    pub fn check_wire_params(
        &self,
        model: &norte_core::ModelRef,
        params: &norte_core::GenerationParams,
        supported: &[norte_core::SupportedParam],
    ) -> Result<()> {
        if let Some(param) = params.requested_params().find(|p| !supported.contains(p)) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("generation parameter {param:?} on wire {}", self.wire),
            });
        }
        Ok(())
    }

    /// The deviations this profile declares.
    #[must_use]
    pub fn quirks(&self) -> &Quirks {
        &self.quirks
    }

    /// Joins `path` onto the base URL, keeping the base path intact even when it
    /// has no trailing slash.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when the joined `URL` is invalid.
    pub fn endpoint(&self, path: &str) -> Result<Url> {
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

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    fn profile(base: &str) -> VendorProfile {
        VendorProfile::new(
            ProviderId::new("acme").expect("provider"),
            WireFamily::new("openai-chat").expect("wire"),
            base,
        )
        .expect("profile")
    }

    #[test]
    fn endpoint_keeps_the_base_path_without_a_trailing_slash() {
        let url = profile("https://api.example.com/v1")
            .endpoint("/responses")
            .expect("url");
        assert_eq!(url.as_str(), "https://api.example.com/v1/responses");
    }

    #[test]
    fn endpoint_handles_a_trailing_slash() {
        let url = profile("https://api.example.com/v1/")
            .endpoint("responses")
            .expect("url");
        assert_eq!(url.as_str(), "https://api.example.com/v1/responses");
    }

    #[test]
    fn wire_family_round_trips() {
        let model_wire = WireFamily::from_str("anthropic-messages").expect("wire");
        assert_eq!(model_wire.as_str(), "anthropic-messages");
    }
}
