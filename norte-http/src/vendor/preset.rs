//! Optional configuration for one wire surface. The host still chooses the adapter and model.
use super::VendorProfile;
use crate::{AuthRequirement, AuthScheme, Endpoint, Endpoints, Quirk, Quirks};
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
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::InvalidInput(
                "preset requires an HTTP(S) service base without credentials, query or fragment"
                    .into(),
            ));
        }
        let mut endpoints = BTreeSet::new();
        for route in routes {
            if route.path.is_empty()
                || route.path.starts_with('/')
                || route.path.contains(['#', '\\'])
                || route.path.contains("://")
            {
                return Err(Error::InvalidInput(
                    "preset endpoint must be a nonempty relative resource".into(),
                ));
            }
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
        })
    }

    /// Declare a wire deviation using the same vocabulary as a host profile.
    #[must_use]
    pub fn with_quirk(mut self, quirk: Quirk) -> Self {
        self.quirks.insert(quirk);
        self
    }

    /// Declare another authentication mechanism supported by this surface.
    #[must_use]
    pub fn with_auth_requirement(mut self, requirement: AuthRequirement) -> Self {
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
        self.default_headers.insert(name.into(), value.into());
        self
    }

    /// Inspect the public headers applied by this surface.
    #[must_use]
    pub fn default_headers(&self) -> &BTreeMap<String, String> {
        &self.default_headers
    }

    /// Bind a token using this surface's sole advertised token mechanism.
    ///
    /// # Errors
    ///
    /// Returns an error when the preset requires a different credential or
    /// declares multiple mechanisms that the caller must choose between.
    pub fn profile_with_key(&self, key: impl Into<String>) -> Result<VendorProfile> {
        let auth = match self.authentication() {
            [AuthRequirement::Bearer] => AuthScheme::bearer(key),
            [AuthRequirement::Header { name }] => AuthScheme::header(name.as_str(), key),
            [AuthRequirement::Query { name }] => AuthScheme::query(name, key),
            _ => {
                return Err(Error::InvalidInput(
                    "preset does not declare a single token mechanism".into(),
                ));
            }
        };
        Ok(self.profile(auth))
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

    /// Materialize only this surface's routes, using credentials supplied by the host.
    /// Use ordinary profile builders for deployment-specific overrides and extra headers.
    #[must_use]
    pub fn profile(&self, auth: AuthScheme) -> VendorProfile {
        let mut profile =
            VendorProfile::from_base(self.provider.clone(), self.wire.clone(), self.base.clone())
                .with_endpoints(self.endpoints())
                .with_auth(auth);
        profile.headers.clone_from(&self.default_headers);
        profile.quirks.clone_from(&self.quirks);
        profile
    }
}
