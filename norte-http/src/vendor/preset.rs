//! Optional configuration for one wire surface. The host still chooses the adapter and model.
use super::VendorProfile;
use crate::{AuthRequirement, Endpoint, Endpoints, Quirk, Quirks};
use norte_core::{Error, ProviderId, Result, WireFamily, operation::InferenceOperation};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

/// Supporting resources the host supplies for an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PresetResource {
    /// A file reference issued by a provider Files API.
    ProviderFiles,
    /// Host-managed object storage for job inputs and outputs.
    ObjectStorage,
}

/// A transport route owned by this wire and the operation it serves, if any.
/// Discovery and supporting resources need not be inference operations.
#[derive(Clone, Copy, Debug)]
pub struct PresetRoute<'a> {
    /// The resource key in a host profile.
    pub endpoint: Endpoint,
    /// A path relative to this surface's base URL, including any model template.
    pub path: &'a str,
    /// Protocol association only; not a model capability or permission.
    pub operation: Option<InferenceOperation>,
    /// Required supporting resources when using this route for the operation.
    pub resources: &'a [PresetResource],
}

impl<'a> PresetRoute<'a> {
    /// Declare a relative path and its optional inference operation.
    #[must_use]
    pub const fn new(
        endpoint: Endpoint,
        path: &'a str,
        operation: Option<InferenceOperation>,
    ) -> Self {
        Self {
            endpoint,
            path,
            operation,
            resources: &[],
        }
    }

    /// Describe supporting resources for this route.
    #[must_use]
    pub const fn with_resources(mut self, resources: &'a [PresetResource]) -> Self {
        self.resources = resources;
        self
    }
}

/// Inspectable routes and typed quirks for one provider/wire/service plane.
/// It holds no credentials, account headers, model IDs or per-model capabilities.
/// A caller can build its own surface without registering a provider or changing an adapter.
#[derive(Clone)]
pub struct WirePreset<'a> {
    provider: ProviderId,
    wire: WireFamily,
    base: Url,
    quirks: Quirks,
    routes: &'a [PresetRoute<'a>],
    authentication: Vec<AuthRequirement>,
    default_headers: BTreeMap<String, String>,
    declaration_error: Option<String>,
}

impl<'a> WirePreset<'a> {
    /// Define a credential-free service surface using relative route templates.
    ///
    /// # Errors
    /// Rejects an invalid service base, user information, base query/fragment, non-relative route or duplicate resource.
    pub fn new(
        provider: ProviderId,
        wire: WireFamily,
        base: &str,
        routes: &'a [PresetRoute<'a>],
    ) -> Result<Self> {
        let url = VendorProfile::parse_base(base)?;
        super::builder::validate_base_url(&url)?;
        let mut endpoints = BTreeSet::new();
        for route in routes {
            super::builder::validate_relative_route(route.endpoint, route.path)?;
            if !endpoints.insert(route.endpoint) {
                return Err(Error::InvalidInput(format!(
                    "duplicate preset endpoint {}",
                    route.endpoint.as_str()
                )));
            }
        }
        Ok(Self {
            provider,
            wire,
            base: url,
            routes,
            quirks: Quirks::new(),
            authentication: Vec::new(),
            default_headers: BTreeMap::new(),
            declaration_error: None,
        })
    }

    /// Declare a wire deviation using the same vocabulary as a host profile.
    #[must_use]
    pub fn with_quirk(mut self, quirk: Quirk) -> Self {
        if !self.quirks.insert(quirk) || super::builder::has_duplicate_quirk_variant(&self.quirks) {
            self.declaration_error = Some("duplicate preset quirk".into());
        }
        self
    }

    /// Declare another authentication mechanism supported by this surface.
    #[must_use]
    pub fn with_auth_requirement(mut self, requirement: AuthRequirement) -> Self {
        if self.authentication.contains(&requirement) {
            self.declaration_error = Some("duplicate preset authentication requirement".into());
        } else if let Err(error) = requirement.validate() {
            self.declaration_error = Some(error.to_owned());
        }
        self.authentication.push(requirement);
        self
    }

    /// Inspect authentication options without supplying credentials.
    #[must_use]
    pub fn authentication(&self) -> &[AuthRequirement] {
        &self.authentication
    }

    /// Declare a public protocol or attribution header. Supply credentials
    /// and account-specific headers on the bound profile.
    #[must_use]
    pub fn with_default_header(
        mut self,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        let name = name.into();
        if self
            .default_headers
            .keys()
            .any(|existing| existing.eq_ignore_ascii_case(&name))
        {
            self.declaration_error = Some("duplicate preset header name".into());
        }
        self.default_headers.insert(name, value.into());
        self
    }

    /// Inspect the public headers applied by this surface.
    #[must_use]
    pub fn default_headers(&self) -> &BTreeMap<String, String> {
        &self.default_headers
    }

    /// Which provider this optional configuration describes.
    #[must_use]
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }
    /// Which independently implemented protocol the host can bind.
    #[must_use]
    pub fn wire(&self) -> &WireFamily {
        &self.wire
    }
    /// The origin and path prefix of this specific plane.
    #[must_use]
    pub fn base_url(&self) -> &Url {
        &self.base
    }
    /// Transport routes, including operation associations. Multiple routes may serve one operation.
    #[must_use]
    pub fn routes(&self) -> &[PresetRoute<'a>] {
        self.routes
    }
    /// Configured deviations; the chosen adapter checks whether it supports them.
    #[must_use]
    pub fn quirks(&self) -> &Quirks {
        &self.quirks
    }
    /// A route map for reusing this surface on a caller-specified deployment.
    #[must_use]
    pub fn endpoints(&self) -> Endpoints {
        self.routes
            .iter()
            .map(|route| (route.endpoint, route.path.to_owned()))
            .collect()
    }

    pub(super) fn into_parts(self) -> super::WirePresetParts {
        let endpoints: Endpoints = self
            .routes
            .iter()
            .map(|route| (route.endpoint, route.path.to_owned()))
            .collect();
        super::WirePresetParts {
            provider: self.provider,
            wire: self.wire,
            base_url: self.base,
            endpoints,
            quirks: self.quirks,
            authentication: self.authentication,
            headers: self.default_headers,
            declaration_error: self.declaration_error,
        }
    }
}
