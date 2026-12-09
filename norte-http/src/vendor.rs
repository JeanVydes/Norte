use std::collections::BTreeMap;

use url::Url;

use norte_core::{Error, ProviderId, Result, WireFamily};
use norte_types::{Endpoint, Endpoints};

use crate::auth::AuthScheme;
use crate::quirk::{Quirk, Quirks};

mod endpoint;

/// Everything that makes a wire-compatible vendor reachable: where to send
/// requests, how to authenticate, which extra headers to attach and which known
/// deviations to honour.
///
/// The framework ships no vendor table. Hosts build a profile from their own
/// configuration and hand it to an adapter.
///
/// `Debug` names the provider, the wire and the base `URL`'s origin, and never
/// a header value or a query string: a host may put a credential in an extra
/// header, and a `URL` can carry one in its query.
#[derive(Clone)]
pub struct VendorProfile {
    /// The provider this profile reaches.
    pub provider: ProviderId,
    /// The wire family the provider speaks.
    pub wire: WireFamily,
    /// Where requests are sent.
    pub base_url: Url,
    /// The path of each operation, relative to `base_url`.
    ///
    /// A wire is a protocol, not a vendor: where a resource lives is the
    /// vendor's, so it travels with the profile instead of being spelled in
    /// each adapter. A path may carry `{model}`, which is replaced with the
    /// model id.
    pub endpoints: Endpoints,
    /// How requests are authenticated.
    pub auth: AuthScheme,
    /// Extra headers attached to every request.
    pub headers: BTreeMap<String, String>,
    /// The deviations this provider has from the expected wire behavior.
    pub quirks: Quirks,
}

impl std::fmt::Debug for VendorProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VendorProfile")
            .field("provider", &self.provider)
            .field("wire", &self.wire)
            .field("origin", &self.base_url.origin().ascii_serialization())
            .field("endpoints", &self.endpoints.keys().collect::<Vec<_>>())
            .field("auth", &self.auth)
            // The names, never the values.
            .field("headers", &self.headers.keys().collect::<Vec<_>>())
            // A host quirk carries fields verbatim, so only their number is
            // shown: a named quirk is a fixed enum and safe to print.
            .field(
                "quirks",
                &self
                    .quirks
                    .iter()
                    .map(|quirk| {
                        if quirk.is_host() {
                            "host".to_owned()
                        } else {
                            format!("{quirk:?}")
                        }
                    })
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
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
            endpoints: Endpoints::new(),
            auth: AuthScheme::None,
            headers: BTreeMap::new(),
            quirks: Quirks::new(),
        })
    }

    /// Adds one path to the profile, leaving the others as they are.
    ///
    /// This is how a vendor that differs from its wire in one resource is
    /// expressed: start from the wire's profile, then add the pair that is
    /// its own.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: Endpoint, path: impl Into<String>) -> Self {
        self.endpoints.insert(endpoint, path.into());
        self
    }

    /// Declares every path of a wire at once.
    #[must_use]
    pub fn with_endpoints(mut self, endpoints: Endpoints) -> Self {
        self.endpoints = endpoints;
        self
    }

    /// The path of `endpoint`, without a model: for an operation that lists rather than addresses one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] when the profile has no path for the
    /// operation. The error names the profile's wire, since no model was asked for.
    pub fn listing_path(&self, endpoint: Endpoint) -> Result<String> {
        self.endpoints
            .get(&endpoint)
            .map(|path| path.replace("{model}", ""))
            .ok_or_else(|| {
                Error::InvalidInput(format!(
                    "the `{}` endpoint is not declared on profile {} ({})",
                    endpoint.as_str(),
                    self.provider,
                    self.wire
                ))
            })
    }

    /// The path of `endpoint` for `model`, or a capability error naming the
    /// profile when it declared none.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] when the profile has no path for the
    /// operation: sending it anywhere else would be a guess.
    pub fn endpoint_for(&self, model: &norte_core::ModelRef, endpoint: Endpoint) -> Result<String> {
        norte_types::path_for(&self.endpoints, endpoint, model.model.as_str()).ok_or_else(|| {
            Error::Capability {
                model: model.clone(),
                feature: format!(
                    "the `{}` endpoint on profile {} ({})",
                    endpoint.as_str(),
                    self.provider,
                    self.wire
                ),
            }
        })
    }

    /// Sets the authentication scheme.
    #[must_use]
    pub fn with_auth(mut self, auth: AuthScheme) -> Self {
        self.auth = auth;
        self
    }

    /// A profile that names nobody and carries no credential, for a request to
    /// a host the configuration does not own.
    ///
    /// A `URL` from a model answer or from a provider's transfer response is
    /// not the configured provider's: sending it the API key would hand the
    /// credential to whatever host the string names. The wire family is kept so
    /// the transport still knows which protocol it speaks.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when `base_url` is not a valid absolute
    /// `URL` or the provider id cannot be built.
    pub fn unauthenticated(wire: WireFamily, base_url: &Url) -> Result<Self> {
        let mut profile = Self::new(ProviderId::new("anonymous")?, wire, base_url.as_str())?;
        profile.auth = AuthScheme::None;
        profile.headers.clear();
        Ok(profile)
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
    /// [`Quirk::Host`] is always accepted: it is the host's own description of
    /// its transport, data the adapters ignore by definition, so no adapter has
    /// to list it. A quirk that carries data is checked by its variant, and the
    /// adapter's predicate sees the value: a wire that only knows one field
    /// name refuses the other.
    ///
    /// # Errors
    ///
    /// Returns an error naming the first quirk that the adapter cannot apply,
    /// and one for a second quirk of a variant already declared: two framings,
    /// or two replay rules, describe contradictory wires, and choosing between
    /// them by enum order would be a silent guess.
    pub fn validate_quirks(&self, supported: impl Fn(&Quirk) -> bool) -> Result<()> {
        let mut seen: Vec<std::mem::Discriminant<Quirk>> = Vec::new();
        for quirk in &self.quirks {
            if quirk.is_host() {
                continue;
            }
            let variant = std::mem::discriminant(quirk);
            if seen.contains(&variant) {
                return Err(Error::InvalidInput(format!(
                    "quirk {quirk:?} repeats a variant already declared on wire {}",
                    self.wire
                )));
            }
            seen.push(variant);
            if !supported(quirk) {
                return Err(Error::InvalidInput(format!(
                    "quirk {quirk:?} is not applicable to wire {}",
                    self.wire
                )));
            }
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
