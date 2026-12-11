//! Credential-free description of how a service accepts authentication.

use crate::HeaderName;
use serde::{Deserialize, Serialize};

/// One authentication mechanism advertised by a service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "scheme", rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuthRequirement {
    /// Requests can be sent unauthenticated.
    None,
    /// A bearer token in the Authorization header.
    Bearer,
    /// A token in a named HTTP header.
    Header {
        /// HTTP header name.
        name: HeaderName,
    },
    /// A token in a named URL query parameter.
    Query {
        /// Query parameter name.
        name: String,
    },
    /// AWS Signature Version 4 for a specified service.
    AwsSigV4 {
        /// AWS signing service name.
        service: String,
        /// Region used for the signed request.
        region: String,
    },
}
