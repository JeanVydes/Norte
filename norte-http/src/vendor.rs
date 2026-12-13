use std::collections::BTreeMap;

use url::Url;

use norte_core::{Error, ProviderId, Result, WireFamily};
use norte_types::{AuthRequirement, Endpoint, Endpoints};

use crate::auth::AuthScheme;
use crate::quirk::{Quirk, Quirks};

mod builder;
mod endpoint;
mod preset;
mod wire;
pub use builder::VendorProfileBuilder;
pub use preset::{PresetResource, PresetRoute, WirePreset};

pub(super) struct WirePresetParts {
    provider: ProviderId,
    wire: WireFamily,
    base_url: Url,
    endpoints: Endpoints,
    quirks: Quirks,
    authentication: Vec<AuthRequirement>,
    headers: BTreeMap<String, String>,
    declaration_error: Option<String>,
}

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
    provider: ProviderId,
    /// The wire family the provider speaks.
    wire: WireFamily,
    /// Where requests are sent.
    base_url: Url,
    /// The path of each operation, relative to `base_url`.
    ///
    /// A wire is a protocol, not a vendor: where a resource lives is the
    /// vendor's, so it travels with the profile instead of being spelled in
    /// each adapter. A path may carry `{model}`, which is replaced with the
    /// model id.
    endpoints: Endpoints,
    /// How requests are authenticated.
    auth: AuthScheme,
    /// Extra headers attached to every request.
    headers: BTreeMap<String, String>,
    /// The deviations this provider has from the expected wire behavior.
    quirks: Quirks,
    auth_requirements: Option<Vec<norte_types::AuthRequirement>>,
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
            .field("auth_requirements", &self.auth_requirements)
            .finish()
    }
}

impl VendorProfile {
    /// Starts the sole validated construction path for a service profile.
    #[must_use]
    pub fn builder() -> VendorProfileBuilder {
        VendorProfileBuilder::empty()
    }

    pub(super) fn parse_base(base: &str) -> Result<Url> {
        Url::parse(base).map_err(|error| Error::InvalidInput(format!("vendor base url: {error}")))
    }

    /// Provider identity declared by this profile.
    #[must_use]
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }

    /// Protocol family selected by this profile.
    #[must_use]
    pub fn wire(&self) -> &WireFamily {
        &self.wire
    }

    /// Absolute HTTP(S) service base without credentials, query or fragment.
    #[must_use]
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// Configured operation routes. The returned map cannot mutate the profile.
    #[must_use]
    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    /// Authentication selected for this service.
    #[must_use]
    pub fn auth(&self) -> &AuthScheme {
        &self.auth
    }

    /// Additional profile headers. Values may contain credentials and are not
    /// included in this type's `Debug` output.
    #[must_use]
    pub fn headers(&self) -> &BTreeMap<String, String> {
        &self.headers
    }

    /// Declared protocol deviations.
    #[must_use]
    pub fn quirks(&self) -> &Quirks {
        &self.quirks
    }

    /// Authentication mechanisms advertised by the preset used to build this
    /// profile, when it was preset-derived.
    #[must_use]
    pub fn authentication_requirements(&self) -> Option<&[norte_types::AuthRequirement]> {
        self.auth_requirements.as_deref()
    }

    /// Consumes the validated profile and returns it to the canonical builder.
    #[must_use]
    pub fn into_builder(self) -> VendorProfileBuilder {
        VendorProfileBuilder::from_profile(self)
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
        let model_name = model
            .model
            .as_str()
            .strip_prefix("models/")
            .unwrap_or(model.model.as_str());
        if model_name
            .split('/')
            .any(|segment| matches!(segment, "." | ".."))
        {
            return Err(Error::InvalidInput(
                "model id contains a path traversal segment".into(),
            ));
        }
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
}

#[cfg(test)]
mod tests;
