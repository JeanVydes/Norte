//! Inspectable credential shapes; none of these values contains credentials.
use crate::AuthScheme;
use norte_core::{Error, Result};

/// A credential transport accepted by a particular service surface. A preset
/// may accept alternatives. This is not a vendor selector or a credential store.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PresetAuth {
    /// No authentication.
    Anonymous,
    /// HTTP Authorization bearer.
    Bearer,
    /// An API key in this exact HTTP header.
    Header(&'static str),
    /// A credential in this exact query parameter.
    Query(&'static str),
    /// A regional AWS signing scope. No access key is stored here.
    AwsSigV4 {
        /// Regional signing scope.
        region: String,
        /// AWS signing service identifier.
        service: &'static str,
    },
}

impl PresetAuth {
    pub(super) fn accepts(&self, auth: &AuthScheme) -> bool {
        match (self, auth) {
            (Self::Anonymous, AuthScheme::None) | (Self::Bearer, AuthScheme::Bearer(_)) => true,
            (Self::Header(expected), AuthScheme::Header { name, .. }) => {
                expected.eq_ignore_ascii_case(name)
            }
            (Self::Query(expected), AuthScheme::Query { name, .. }) => *expected == name,
            (Self::AwsSigV4 { region, service }, AuthScheme::AwsSigV4(sign)) => {
                sign.config().region() == region && sign.config().service() == *service
            }
            _ => false,
        }
    }

    pub(super) fn check(&self) -> Result<()> {
        match self {
            Self::Header(name) => {
                http::HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| Error::InvalidInput("invalid preset auth header name".into()))?;
            }
            Self::Query(name)
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')) =>
            {
                return Err(Error::InvalidInput(
                    "invalid preset credential parameter name".into(),
                ));
            }
            Self::AwsSigV4 { region, service } if region.is_empty() || service.is_empty() => {
                return Err(Error::InvalidInput("empty preset signing scope".into()));
            }
            _ => {}
        }
        Ok(())
    }
}
