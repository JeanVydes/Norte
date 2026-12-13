//! Credential-free description of how a service accepts authentication.

use crate::HeaderName;
use serde::{Deserialize, Serialize};

/// One authentication mechanism advertised by a service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
        #[cfg_attr(
            feature = "schema",
            schemars(length(min = 1), regex(pattern = r"^[^\x00-\x1F\x7F-\x9F]+$"))
        )]
        name: String,
    },
    /// AWS Signature Version 4 for a specified service.
    AwsSigV4 {
        /// AWS signing service name.
        #[cfg_attr(
            feature = "schema",
            schemars(length(min = 1), regex(pattern = r"^[^\x00-\x1F\x7F-\x9F]+$"))
        )]
        service: String,
        /// Region used for the signed request.
        #[cfg_attr(
            feature = "schema",
            schemars(length(min = 1), regex(pattern = r"^[^\x00-\x1F\x7F-\x9F]+$"))
        )]
        region: String,
    },
}

impl AuthRequirement {
    /// Validates the values required to describe this authentication mechanism.
    ///
    /// # Errors
    /// Returns an error if a query name, `SigV4` service, or `SigV4` region is
    /// empty or contains a control character.
    pub fn validate(&self) -> std::result::Result<(), &'static str> {
        match self {
            Self::Query { name } if !valid_auth_label(name) => {
                Err("query authentication name must be nonempty and contain no control characters")
            }
            Self::AwsSigV4 { service, .. } if !valid_auth_label(service) => {
                Err("SigV4 service must be nonempty and contain no control characters")
            }
            Self::AwsSigV4 { region, .. } if !valid_auth_label(region) => {
                Err("SigV4 region must be nonempty and contain no control characters")
            }
            _ => Ok(()),
        }
    }
}

fn valid_auth_label(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_control)
}

#[derive(Deserialize)]
#[serde(tag = "scheme", rename_all = "snake_case")]
enum AuthRequirementRepr {
    None,
    Bearer,
    Header { name: HeaderName },
    Query { name: String },
    AwsSigV4 { service: String, region: String },
}

impl<'de> Deserialize<'de> for AuthRequirement {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let requirement = match AuthRequirementRepr::deserialize(deserializer)? {
            AuthRequirementRepr::None => Self::None,
            AuthRequirementRepr::Bearer => Self::Bearer,
            AuthRequirementRepr::Header { name } => Self::Header { name },
            AuthRequirementRepr::Query { name } => Self::Query { name },
            AuthRequirementRepr::AwsSigV4 { service, region } => Self::AwsSigV4 { service, region },
        };
        requirement.validate().map_err(D::Error::custom)?;
        Ok(requirement)
    }
}

#[cfg(test)]
mod tests {
    use super::AuthRequirement;
    use serde_json::json;

    #[test]
    fn deserialization_rejects_empty_and_control_auth_values() {
        for value in [
            json!({"scheme":"query", "name":""}),
            json!({"scheme":"query", "name":"key\nname"}),
            json!({"scheme":"query", "name":"key\u{0085}name"}),
            json!({"scheme":"aws_sig_v4", "service":"", "region":"us-east-1"}),
            json!({"scheme":"aws_sig_v4", "service":"bedrock", "region":""}),
            json!({"scheme":"aws_sig_v4", "service":"bedrock\n", "region":"us-east-1"}),
        ] {
            assert!(
                serde_json::from_value::<AuthRequirement>(value.clone()).is_err(),
                "accepted invalid authentication descriptor {value}"
            );
        }

        assert!(
            serde_json::from_value::<AuthRequirement>(json!({
                "scheme":"query", "name":"key"
            }))
            .is_ok()
        );
        assert!(
            serde_json::from_value::<AuthRequirement>(json!({
                "scheme":"aws_sig_v4", "service":"bedrock", "region":"us-east-1"
            }))
            .is_ok()
        );
    }

    #[cfg(feature = "schema")]
    #[test]
    fn schema_describes_nonempty_control_free_auth_labels() {
        let schema = schemars::schema_for!(AuthRequirement);
        let value = serde_json::to_value(schema).expect("schema JSON");
        let rendered = value.to_string();
        assert!(rendered.contains("\"minLength\":1"));
        assert!(rendered.contains("\"pattern\""), "{rendered}");
        assert!(rendered.contains("x00"), "{rendered}");
        assert!(rendered.contains("x9F"), "{rendered}");
    }
}
