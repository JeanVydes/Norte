//! Optional configuration for one wire surface. The host still chooses the adapter and model.
mod auth;
use super::VendorProfile;
use crate::{AuthScheme, Endpoint, Quirk, Quirks};
pub use auth::PresetAuth;
use norte_core::{Error, ProviderId, Result, WireFamily, operation::InferenceOperation};
use std::collections::BTreeMap;
use url::Url;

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
    /// Further protocol operations handled by this same endpoint (not model claims).
    pub additional_operations: &'a [InferenceOperation],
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
            additional_operations: &[],
        }
    }
    /// Associate further operations without duplicating or inventing transport routes.
    #[must_use]
    pub const fn with_additional_operations(
        mut self,
        operations: &'a [InferenceOperation],
    ) -> Self {
        self.additional_operations = operations;
        self
    }
    /// All native inference operations for which this route is used.
    pub fn operations(&self) -> impl Iterator<Item = InferenceOperation> + '_ {
        self.operation
            .into_iter()
            .chain(self.additional_operations.iter().copied())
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
    authentication: Vec<PresetAuth>,
    headers: BTreeMap<&'static str, &'static str>,
}

impl<'a> WirePreset<'a> {
    /// Define a credential-free service surface. Use non-secret relative route templates;
    /// authentication and application headers belong to the bound profile.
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
        let mut endpoints = std::collections::BTreeSet::new();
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
            headers: BTreeMap::new(),
        })
    }

    /// Declare a wire deviation using the same vocabulary as a host profile.
    #[must_use]
    pub fn with_quirk(mut self, quirk: Quirk) -> Self {
        self.quirks.insert(quirk);
        self
    }

    /// Declare the credential shapes supported by this deployment; an unbound custom
    /// descriptor leaves this list empty and accepts the host's explicit scheme.
    ///
    /// # Errors
    /// Rejects invalid header names, signing scopes and query names.
    pub fn with_authentication(
        mut self,
        methods: impl IntoIterator<Item = PresetAuth>,
    ) -> Result<Self> {
        self.authentication = methods.into_iter().collect();
        for method in &self.authentication {
            method.check()?;
        }
        Ok(self)
    }

    /// Accepted credential shapes. Empty means host-defined, not anonymous.
    #[must_use]
    pub fn authentication(&self) -> &[PresetAuth] {
        &self.authentication
    }

    /// Add a public, static protocol or attribution header. Never put passwords,
    /// API keys, session tokens or account-specific values here; bind authentication
    /// on the profile instead.
    ///
    /// # Errors
    /// Rejects invalid HTTP headers, credential headers and duplicate defaults.
    pub fn with_public_header(mut self, name: &'static str, value: &'static str) -> Result<Self> {
        let header = http::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| Error::InvalidInput("invalid public preset header name".into()))?;
        http::HeaderValue::from_str(value)
            .map_err(|_| Error::InvalidInput("invalid public preset header value".into()))?;
        let lower = header.as_str();
        if matches!(
            lower,
            "authorization" | "proxy-authorization" | "cookie" | "set-cookie" | "api-key"
        ) || lower.ends_with("-key")
            || lower.ends_with("-token")
            || self.headers.keys().any(|k| k.eq_ignore_ascii_case(name))
        {
            return Err(Error::InvalidInput(
                "duplicate or credential-bearing preset header".into(),
            ));
        }
        self.headers.insert(name, value);
        Ok(self)
    }

    /// Public default headers only (never the headers that carry credentials).
    #[must_use]
    pub fn default_headers(&self) -> &BTreeMap<&'static str, &'static str> {
        &self.headers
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
    /// Materialize only this surface's routes, using credentials supplied by the host.
    /// Use ordinary profile builders for deployment-specific overrides and extra headers.
    ///
    /// # Errors
    /// Rejects a mismatched credential scheme or a header owned by authentication.
    pub fn profile(&self, auth: AuthScheme) -> Result<VendorProfile> {
        if !self.authentication.is_empty()
            && !self.authentication.iter().any(|shape| shape.accepts(&auth))
        {
            return Err(Error::InvalidInput(
                "credentials do not match the preset authentication contract".into(),
            ));
        }
        auth.headers()?;
        let owned = auth.owned_headers();
        if self
            .headers
            .keys()
            .any(|k| owned.iter().any(|auth| k.eq_ignore_ascii_case(auth)))
        {
            return Err(Error::InvalidInput(
                "public preset header overlaps authentication".into(),
            ));
        }
        let mut profile =
            VendorProfile::from_base(self.provider.clone(), self.wire.clone(), self.base.clone())
                .with_endpoints(
                    self.routes
                        .iter()
                        .map(|r| (r.endpoint, r.path.to_owned()))
                        .collect(),
                )
                .with_auth(auth);
        profile.quirks.clone_from(&self.quirks);
        for (&name, &value) in &self.headers {
            profile = profile.with_header(name, value);
        }
        Ok(profile)
    }
}
