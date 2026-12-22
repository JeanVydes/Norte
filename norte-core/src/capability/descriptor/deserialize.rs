//! Validated `Deserialize` implementation for [`GenerationCapabilities`].

use std::collections::BTreeSet;

use norte_types::GenerationSupport;
use serde::Deserialize;

use super::super::{
    CacheMechanism, Feature, ModalityCapabilities, Reasoning, StreamingGranularity,
    StructuredOutputMode, ToolKind,
};
use super::GenerationCapabilities;

impl<'de> Deserialize<'de> for GenerationCapabilities {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Descriptor {
            #[serde(default)]
            modalities: ModalityCapabilities,
            #[serde(default)]
            generation: GenerationSupport,
            #[serde(default)]
            reasoning: Reasoning,
            #[serde(default)]
            tool_kinds: BTreeSet<ToolKind>,
            #[serde(default)]
            features: BTreeSet<Feature>,
            #[serde(default)]
            streaming: Option<StreamingGranularity>,
            #[serde(default)]
            structured_output: BTreeSet<StructuredOutputMode>,
            #[serde(default)]
            cache: BTreeSet<CacheMechanism>,
            #[serde(default)]
            max_context: Option<u64>,
            #[serde(default)]
            max_input: Option<u64>,
            #[serde(default)]
            max_output: Option<u64>,
            #[serde(default)]
            min_output: Option<u64>,
            #[serde(default)]
            max_cache_breakpoints: Option<u8>,
        }

        let value = Descriptor::deserialize(deserializer)?;
        let capabilities = Self {
            modalities: value.modalities,
            generation: value.generation,
            reasoning: value.reasoning,
            tool_kinds: value.tool_kinds,
            features: value.features,
            streaming: value.streaming,
            structured_output: value.structured_output,
            cache: value.cache,
            max_context: value.max_context,
            max_input: value.max_input,
            max_output: value.max_output,
            min_output: value.min_output,
            max_cache_breakpoints: value.max_cache_breakpoints,
        };
        capabilities.validate().map_err(serde::de::Error::custom)?;
        Ok(capabilities)
    }
}
