//! Canonical construction and structural validation for service profiles.

use std::collections::BTreeMap;
use std::fmt::Display;

use http::header::HeaderValue;
use norte_core::{Error, ProviderId, Result, WireFamily};
use norte_types::{AuthRequirement, Endpoint, Endpoints, HeaderName};
use url::Url;

use crate::auth::AuthScheme;
use crate::quirk::{Quirk, Quirks};
use crate::vendor::{VendorProfile, WirePreset};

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

    /// Validates the complete service profile before it can be used for requests.
    ///
    /// # Errors
    /// Returns an input error for missing or invalid identifiers, URL, routes, headers,
    /// authentication, preset compatibility, or duplicated quirks.
    pub fn build(self) -> Result<VendorProfile> {
        if let Some(error) = self.pending_error {
            return Err(Error::InvalidInput(error));
        }
        let provider = self
            .provider
            .ok_or_else(|| Error::InvalidInput("vendor profile requires a provider id".into()))?
            .map_err(Error::InvalidInput)?;
        let wire = self
            .wire
            .ok_or_else(|| Error::InvalidInput("vendor profile requires a wire family".into()))?
            .map_err(Error::InvalidInput)?;
        let base_url = self
            .base_url
            .ok_or_else(|| Error::InvalidInput("vendor profile requires a base URL".into()))?
            .map_err(Error::InvalidInput)?;
        validate_base_url(&base_url)?;
        for (endpoint, path) in &self.endpoints {
            validate_relative_route(*endpoint, path)?;
        }
        if let Some(requirements) = &self.auth_requirements {
            for requirement in requirements {
                requirement
                    .validate()
                    .map_err(|error| Error::InvalidInput(error.to_owned()))?;
            }
        }
        validate_auth(
            self.auth.as_ref().unwrap_or(&AuthScheme::None),
            &self.headers,
            &self.endpoints,
        )?;
        if self.duplicate_quirk || has_duplicate_quirk_variant(&self.quirks) {
            return Err(Error::InvalidInput("duplicate profile quirk".into()));
        }
        let auth = self.auth.unwrap_or_default();
        if let Some(requirements) = &self.auth_requirements {
            if !requirements.is_empty()
                && !requirements
                    .iter()
                    .any(|requirement| auth_matches(requirement, &auth))
            {
                return Err(Error::InvalidInput(
                    "selected authentication is not advertised by the preset".into(),
                ));
            }
        }
        Ok(VendorProfile {
            provider,
            wire,
            base_url,
            endpoints: self.endpoints,
            auth,
            headers: normalize_headers(self.headers)?,
            quirks: self.quirks,
            auth_requirements: self.auth_requirements,
        })
    }
}

pub(super) fn validate_base_url(base: &Url) -> Result<()> {
    if !matches!(base.scheme(), "http" | "https")
        || base.host().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(Error::InvalidInput(
            "vendor base URL must be absolute HTTP(S) without credentials, query, or fragment"
                .into(),
        ));
    }
    Ok(())
}

pub(super) fn validate_relative_route(endpoint: Endpoint, route: &str) -> Result<()> {
    let (path, query) = route.split_once('?').unwrap_or((route, ""));
    let invalid = path.is_empty()
        || path.starts_with('/')
        || route.contains(['#', '\\'])
        || path.contains("://")
        || path.bytes().any(|byte| byte.is_ascii_control())
        || path.split('/').any(|segment| {
            if matches!(segment, "" | "." | "..") {
                return true;
            }
            let Some(decoded) = percent_decode(segment) else {
                return true;
            };
            decoded.contains(&b'/')
                || decoded.contains(&b'\\')
                || decoded.contains(&b'%')
                || matches!(decoded.as_slice(), b"." | b"..")
        });
    if invalid
        || percent_decode(query).is_none()
        || query.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(Error::InvalidInput(format!(
            "endpoint {} must be a safe relative route",
            endpoint.as_str()
        )));
    }
    let mut remainder = path;
    while let Some((_, after_open)) = remainder.split_once('{') {
        let Some(after_model) = after_open.strip_prefix("model}") else {
            return Err(Error::InvalidInput(format!(
                "endpoint {} has an unsupported route template",
                endpoint.as_str()
            )));
        };
        remainder = after_model;
    }
    if remainder.contains('}') {
        return Err(Error::InvalidInput(format!(
            "endpoint {} has an unmatched route template delimiter",
            endpoint.as_str()
        )));
    }
    Ok(())
}

fn percent_decode(value: &str) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(value.len());
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            decoded.push(byte);
            continue;
        }
        let high = hex_value(bytes.next()?)?;
        let low = hex_value(bytes.next()?)?;
        decoded.push((high << 4) | low);
    }
    Some(decoded)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => byte.checked_sub(b'0'),
        b'a'..=b'f' => byte.checked_sub(b'a')?.checked_add(10),
        b'A'..=b'F' => byte.checked_sub(b'A')?.checked_add(10),
        _ => None,
    }
}

pub(super) fn has_duplicate_quirk_variant(quirks: &Quirks) -> bool {
    let mut seen = Vec::new();
    for quirk in quirks {
        let variant = std::mem::discriminant(quirk);
        if seen.contains(&variant) {
            return true;
        }
        seen.push(variant);
    }
    false
}

fn normalize_headers(headers: BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    let mut normalized = BTreeMap::new();
    for (name, value) in headers {
        let parsed = HeaderName::new(name.clone())?;
        HeaderValue::from_str(&value)
            .map_err(|_| Error::InvalidInput("invalid profile header value".into()))?;
        if normalized
            .insert(parsed.as_str().to_owned(), value)
            .is_some()
        {
            return Err(Error::InvalidInput(
                "duplicate profile header names ignoring case".into(),
            ));
        }
    }
    Ok(normalized)
}

fn validate_auth(
    auth: &AuthScheme,
    headers: &BTreeMap<String, String>,
    endpoints: &Endpoints,
) -> Result<()> {
    match auth {
        AuthScheme::Header { name, .. } => {
            HeaderName::new(name.clone())?;
            auth.headers()?;
        }
        AuthScheme::Query { name, .. } => {
            if name.is_empty() || name.chars().any(char::is_control) {
                return Err(Error::InvalidInput(
                    "invalid authentication query name".into(),
                ));
            }
        }
        AuthScheme::Bearer(_) => {
            auth.headers()?;
        }
        AuthScheme::AwsSigV4(signing) => {
            if [signing.config().service(), signing.config().region()]
                .iter()
                .any(|value| value.is_empty() || value.chars().any(char::is_control))
            {
                return Err(Error::InvalidInput(
                    "SigV4 service and region must be nonempty and contain no control characters"
                        .into(),
                ));
            }
        }
        AuthScheme::None => {
            if headers
                .keys()
                .any(|name| is_conventional_credential_header(name))
            {
                return Err(Error::InvalidInput(
                    "credential header requires an explicit authentication scheme".into(),
                ));
            }
        }
    }
    if let AuthScheme::Query { name, .. } = auth {
        if endpoints
            .values()
            .any(|route| route_has_query_key(route, name))
        {
            return Err(Error::InvalidInput(
                "query authentication name collides with a declared route query".into(),
            ));
        }
    }
    let owned = auth.owned_headers();
    if headers
        .keys()
        .any(|name| owned.iter().any(|owned| name.eq_ignore_ascii_case(owned)))
    {
        return Err(Error::InvalidInput(
            "profile header conflicts with the selected authentication scheme".into(),
        ));
    }
    Ok(())
}

fn is_conventional_credential_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization"
            | "proxy-authorization"
            | "api-key"
            | "x-api-key"
            | "x-goog-api-key"
            | "x-auth-token"
            | "x-access-token"
            | "x-amz-security-token"
    )
}

fn route_has_query_key(route: &str, name: &str) -> bool {
    route.split_once('?').is_some_and(|(_, query)| {
        url::form_urlencoded::parse(query.as_bytes()).any(|(key, _)| key == name)
    })
}

fn auth_matches(requirement: &AuthRequirement, auth: &AuthScheme) -> bool {
    match (requirement, auth) {
        (AuthRequirement::None, AuthScheme::None)
        | (AuthRequirement::Bearer, AuthScheme::Bearer(_)) => true,
        (AuthRequirement::Header { name }, AuthScheme::Header { name: selected, .. }) => {
            name.as_str().eq_ignore_ascii_case(selected)
        }
        (AuthRequirement::Query { name }, AuthScheme::Query { name: selected, .. }) => {
            name == selected
        }
        (AuthRequirement::AwsSigV4 { service, region }, AuthScheme::AwsSigV4(signing)) => {
            signing.config().service() == service && signing.config().region() == region
        }
        _ => false,
    }
}
