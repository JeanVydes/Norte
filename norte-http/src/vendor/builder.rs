//! Canonical construction and structural validation for service profiles.

use std::collections::BTreeMap;
use std::fmt::Display;

use norte_core::{ProviderId, WireFamily};
use norte_types::{AuthRequirement, Endpoint, Endpoints};
use url::Url;

use crate::auth::AuthScheme;
use crate::quirk::{Quirk, Quirks};
use crate::vendor::{VendorProfile, WirePreset};

mod construction;
mod validation;
pub(super) use validation::{
    has_duplicate_quirk_variant, validate_base_url, validate_relative_route,
};

/// Builder for an immutable, structurally validated [`VendorProfile`].
pub struct VendorProfileBuilder {
    provider: Option<std::result::Result<ProviderId, String>>,
    wire: Option<std::result::Result<WireFamily, String>>,
    base_url: Option<std::result::Result<Url, String>>,
    endpoints: Endpoints,
    auth: Option<AuthScheme>,
    headers: BTreeMap<String, String>,
    quirks: Quirks,
    duplicate_quirk: bool,
    auth_requirements: Option<Vec<AuthRequirement>>,
    pending_error: Option<String>,
}

impl VendorProfileBuilder {
    pub(super) fn empty() -> Self {
        Self {
            provider: None,
            wire: None,
            base_url: None,
            endpoints: Endpoints::new(),
            auth: None,
            headers: BTreeMap::new(),
            quirks: Quirks::new(),
            duplicate_quirk: false,
            auth_requirements: None,
            pending_error: None,
        }
    }

    pub(crate) fn from_profile(profile: VendorProfile) -> Self {
        Self {
            provider: Some(Ok(profile.provider)),
            wire: Some(Ok(profile.wire)),
            base_url: Some(Ok(profile.base_url)),
            endpoints: profile.endpoints,
            auth: Some(profile.auth),
            headers: profile.headers,
            quirks: profile.quirks,
            duplicate_quirk: false,
            auth_requirements: profile.auth_requirements,
            pending_error: None,
        }
    }

    /// Sets the open provider identifier. Strings and validated identifiers are accepted.
    #[must_use]
    pub fn provider<P, E>(mut self, provider: P) -> Self
    where
        P: TryInto<ProviderId, Error = E>,
        E: Display,
    {
        self.provider = Some(provider.try_into().map_err(|error| error.to_string()));
        self
    }

    /// Sets the protocol family independently of provider identity.
    #[must_use]
    pub fn wire<W, E>(mut self, wire: W) -> Self
    where
        W: TryInto<WireFamily, Error = E>,
        E: Display,
    {
        self.wire = Some(wire.try_into().map_err(|error| error.to_string()));
        self
    }

    /// Sets an absolute service base. HTTP(S), host, and credential-free URL rules are checked by `build`.
    #[must_use]
    pub fn base_url(mut self, base_url: impl Display) -> Self {
        self.base_url = Some(
            Url::parse(&base_url.to_string()).map_err(|error| format!("vendor base url: {error}")),
        );
        self
    }

    /// Adds or replaces one relative operation route.
    #[must_use]
    pub fn endpoint(mut self, endpoint: Endpoint, path: impl Into<String>) -> Self {
        self.endpoints.insert(endpoint, path.into());
        self
    }

    /// Adds or replaces each declared route; matching endpoint keys are replaced deliberately.
    #[must_use]
    pub fn endpoints<I, S>(mut self, endpoints: I) -> Self
    where
        I: IntoIterator<Item = (Endpoint, S)>,
        S: Into<String>,
    {
        self.endpoints.extend(
            endpoints
                .into_iter()
                .map(|(endpoint, path)| (endpoint, path.into())),
        );
        self
    }

    /// Selects authentication explicitly. Profiles without credentials use `AuthScheme::None`.
    #[must_use]
    pub fn auth(mut self, auth: AuthScheme) -> Self {
        self.auth = Some(auth);
        self
    }

    /// Adds or replaces a profile header by case-insensitive name.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        self.headers
            .retain(|existing, _| !existing.eq_ignore_ascii_case(&name));
        self.headers.insert(name, value.into());
        self
    }

    /// Merges profile headers. Duplicate names within this input are rejected at `build`.
    #[must_use]
    pub fn headers<I, N, V>(mut self, headers: I) -> Self
    where
        I: IntoIterator<Item = (N, V)>,
        N: Into<String>,
        V: Into<String>,
    {
        let mut names = Vec::<String>::new();
        for (name, value) in headers {
            let name = name.into();
            if names
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&name))
            {
                self.pending_error = Some("duplicate profile header name".to_owned());
                continue;
            }
            names.push(name.clone());
            self.headers
                .retain(|existing, _| !existing.eq_ignore_ascii_case(&name));
            self.headers.insert(name, value.into());
        }
        self
    }

    /// Adds a declared protocol deviation. Duplicate declarations fail validation.
    #[must_use]
    pub fn quirk(mut self, quirk: Quirk) -> Self {
        self.duplicate_quirk |= !self.quirks.insert(quirk);
        self
    }

    /// Adds declared protocol deviations and rejects duplicate declarations at `build`.
    #[must_use]
    pub fn quirks(mut self, quirks: impl IntoIterator<Item = Quirk>) -> Self {
        for quirk in quirks {
            self.duplicate_quirk |= !self.quirks.insert(quirk);
        }
        self
    }

    /// Initializes this builder from a credential-free service preset.
    ///
    /// Presets may only initialize an otherwise empty builder. Configure credentials,
    /// headers, routes, or quirks afterward so the builder can validate the final profile.
    #[must_use]
    pub fn preset(mut self, preset: WirePreset<'_>) -> Self {
        if self.provider.is_some()
            || self.wire.is_some()
            || self.base_url.is_some()
            || !self.endpoints.is_empty()
            || self.auth.is_some()
            || !self.headers.is_empty()
            || !self.quirks.is_empty()
        {
            self.pending_error = Some("a preset must initialize an empty profile builder".into());
            return self;
        }
        let parts = preset.into_parts();
        self.pending_error = parts.declaration_error;
        self.provider = Some(Ok(parts.provider));
        self.wire = Some(Ok(parts.wire));
        self.base_url = Some(Ok(parts.base_url));
        self.endpoints = parts.endpoints;
        self.quirks = parts.quirks;
        self.headers = parts.headers;
        self.auth_requirements = Some(parts.authentication);
        self
    }

    /// Explicitly permits authentication outside the preset's advertised mechanisms.
    #[must_use]
    pub fn allow_unlisted_auth(mut self) -> Self {
        self.auth_requirements = None;
        self
    }
}
