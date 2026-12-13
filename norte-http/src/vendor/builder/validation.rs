//! Structural profile, route and authentication validation.
use std::collections::BTreeMap;

use http::header::HeaderValue;
use norte_core::{Error, Result};
use norte_types::{AuthRequirement, Endpoint, Endpoints, HeaderName};
use url::Url;

use crate::auth::AuthScheme;
use crate::quirk::Quirks;

pub(in crate::vendor) fn validate_base_url(base: &Url) -> Result<()> {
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

pub(in crate::vendor) fn validate_relative_route(endpoint: Endpoint, route: &str) -> Result<()> {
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

pub(in crate::vendor) fn has_duplicate_quirk_variant(quirks: &Quirks) -> bool {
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

pub(super) fn normalize_headers(
    headers: BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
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

pub(super) fn validate_auth(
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

pub(super) fn auth_matches(requirement: &AuthRequirement, auth: &AuthScheme) -> bool {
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
