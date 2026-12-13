use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::SupportedParam;

/// Known support for generation parameters. Omitted entries in a partial list
/// have unknown support; omitted entries in a complete list are unsupported.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
pub struct GenerationSupport {
    /// Parameters confirmed to be supported.
    supported: BTreeSet<SupportedParam>,
    /// Whether the list describes all parameters accepted by the model.
    complete: bool,
}

impl<'de> Deserialize<'de> for GenerationSupport {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Descriptor {
            #[serde(default)]
            supported: Vec<SupportedParam>,
            #[serde(default)]
            complete: bool,
        }

        let value = Descriptor::deserialize(deserializer)?;
        let mut supported = BTreeSet::new();
        for param in value.supported {
            if !supported.insert(param) {
                return Err(serde::de::Error::custom(
                    "generation support contains a duplicate parameter",
                ));
            }
        }
        Ok(Self {
            supported,
            complete: value.complete,
        })
    }
}

/// Builder for known generation-parameter support.
#[derive(Clone, Debug, Default)]
pub struct GenerationSupportBuilder {
    support: GenerationSupport,
}

impl GenerationSupportBuilder {
    /// Declares one parameter as supported.
    #[must_use]
    pub fn supported(mut self, param: SupportedParam) -> Self {
        self.support.supported.insert(param);
        self
    }

    /// Declares each supplied parameter as supported.
    #[must_use]
    pub fn supported_parameters(
        mut self,
        parameters: impl IntoIterator<Item = SupportedParam>,
    ) -> Self {
        self.support.supported.extend(parameters);
        self
    }

    /// Sets whether omitted parameters are confirmed unsupported.
    #[must_use]
    pub fn complete(mut self, complete: bool) -> Self {
        self.support.complete = complete;
        self
    }

    /// Builds this support declaration.
    #[must_use]
    pub fn build(self) -> GenerationSupport {
        self.support
    }
}

/// The information a host has about one generation parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParameterSupport {
    /// The host confirms that the model accepts this parameter.
    Supported,
    /// The host confirms that the model rejects this parameter.
    Unsupported,
    /// The host has no declaration for this parameter.
    Unknown,
}

impl GenerationSupport {
    /// Starts a builder for parameter-support declarations.
    #[must_use]
    pub fn builder() -> GenerationSupportBuilder {
        GenerationSupportBuilder::default()
    }

    /// Parameters the host confirms are supported.
    #[must_use]
    pub fn supported(&self) -> &BTreeSet<SupportedParam> {
        &self.supported
    }

    /// Whether omitted parameters are confirmed unsupported.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.complete
    }

    /// Looks up support without treating missing data as a prohibition.
    #[must_use]
    pub fn support(&self, param: SupportedParam) -> ParameterSupport {
        if self.supported.contains(&param) {
            ParameterSupport::Supported
        } else if self.complete {
            ParameterSupport::Unsupported
        } else {
            ParameterSupport::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GenerationSupport, ParameterSupport};
    use crate::SupportedParam;

    #[test]
    fn builder_exposes_supported_unsupported_and_unknown_states() {
        let partial = GenerationSupport::builder()
            .supported(SupportedParam::Temperature)
            .build();
        assert_eq!(
            partial.support(SupportedParam::Temperature),
            ParameterSupport::Supported
        );
        assert_eq!(
            partial.support(SupportedParam::Seed),
            ParameterSupport::Unknown
        );
        assert_eq!(partial.supported().len(), 1);
        assert!(!partial.is_complete());

        let complete = GenerationSupport::builder()
            .supported_parameters([SupportedParam::Temperature])
            .complete(true)
            .build();
        assert_eq!(
            complete.support(SupportedParam::Seed),
            ParameterSupport::Unsupported
        );
        assert!(complete.is_complete());
    }

    #[test]
    fn deserialization_rejects_duplicate_parameters_and_unknown_fields() {
        for value in [
            serde_json::json!({"supported": ["temperature", "temperature"]}),
            serde_json::json!({"supported": [], "unexpected": true}),
        ] {
            assert!(serde_json::from_value::<GenerationSupport>(value).is_err());
        }
    }
}
