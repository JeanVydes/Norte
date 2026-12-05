use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::domain::media::{MediaKind, MimeType};
use crate::domain::part::Part;
use crate::error::{Error, Result};
use crate::id::ModelRef;
use crate::model::{GenerationParams, MAX_TOP_LOGPROBS, ModelRequest};
use crate::tool::ToolSpec;
use norte_types::{GenerationSupport, ParameterSupport};

/// A kind of content a model can accept or produce.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Modality {
    /// Text.
    Text,
    /// Images.
    Image,
    /// Audio.
    Audio,
    /// Video.
    Video,
    /// Documents, such as PDFs.
    Document,
}

impl From<MediaKind> for Modality {
    fn from(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Image => Modality::Image,
            MediaKind::Audio => Modality::Audio,
            MediaKind::Video => Modality::Video,
            MediaKind::Document => Modality::Document,
        }
    }
}

/// Per-modality limits supplied by the host. Every field is optional and an
/// empty set means "no restriction": the framework enforces only what the host
/// configures, so it never needs to know any model.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityLimits {
    /// Accepted MIME types. Empty means any MIME type is accepted.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub mime_types: BTreeSet<MimeType>,
    /// Maximum inline payload size in bytes, when the bytes travel with the part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    /// Maximum number of parts of this modality per request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_count: Option<u32>,
}

impl ModalityLimits {
    /// Whether the limits accept a MIME type; no configured types accepts any.
    #[must_use]
    pub fn accepts_mime(&self, mime: &MimeType) -> bool {
        self.mime_types.is_empty() || self.mime_types.contains(mime)
    }
}

/// What the model accepts on input and can produce on output. Input modalities
/// carry the host's limits; output modalities are a plain set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityCapabilities {
    /// The accepted input modalities, each with its limits.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input: BTreeMap<Modality, ModalityLimits>,
    /// The modalities the model can produce.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub output: BTreeSet<Modality>,
}

impl ModalityCapabilities {
    /// Input modalities without extra limits, and output modalities.
    #[must_use]
    pub fn new(
        input: impl IntoIterator<Item = Modality>,
        output: impl IntoIterator<Item = Modality>,
    ) -> Self {
        Self {
            input: input
                .into_iter()
                .map(|m| (m, ModalityLimits::default()))
                .collect(),
            output: output.into_iter().collect(),
        }
    }

    /// Accepts `modality` on input under `limits`.
    pub fn allow_input(&mut self, modality: Modality, limits: ModalityLimits) {
        self.input.insert(modality, limits);
    }

    /// Produces `modality` on output.
    pub fn allow_output(&mut self, modality: Modality) {
        self.output.insert(modality);
    }

    /// Whether `modality` is accepted on input.
    #[must_use]
    pub fn supports_input(&self, modality: Modality) -> bool {
        self.input.contains_key(&modality)
    }

    /// Whether `modality` is produced on output.
    #[must_use]
    pub fn supports_output(&self, modality: Modality) -> bool {
        self.output.contains(&modality)
    }

    /// The limits configured for an input modality.
    #[must_use]
    pub fn limits(&self, modality: Modality) -> Option<&ModalityLimits> {
        self.input.get(&modality)
    }
}

/// How hard the model should reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReasoningEffort {
    /// The least effort the model offers.
    Minimal,
    /// A low effort level.
    Low,
    /// A medium effort level.
    Medium,
    /// A high effort level.
    High,
    /// An extended high effort, above [`Self::High`], where the model offers it.
    #[serde(rename = "xhigh")]
    XHigh,
    /// The greatest effort a model offers.
    Max,
}

/// A reasoning request in neutral terms. The host resolves it against the
/// per-model capability data; an unsupported request is a typed error, never a
/// silent downgrade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "value")]
#[non_exhaustive]
pub enum ReasoningRequest {
    /// No reasoning.
    Disabled,
    /// Whatever the model decides.
    #[default]
    Automatic,
    /// A named effort level.
    Effort(ReasoningEffort),
    /// A cap on reasoning tokens.
    Budget(u32),
}

/// What a model's reasoning supports.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reasoning {
    /// Whether the model reasons at all.
    pub supported: bool,
    /// Whether the host may turn reasoning off.
    pub can_disable: bool,
    /// The effort levels the model accepts.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub efforts: BTreeSet<ReasoningEffort>,
    /// Whether the model accepts a reasoning token budget.
    pub supports_budget: bool,
    /// The largest budget the model accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_budget: Option<u32>,
}

/// How a tool reaches the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolKind {
    /// A function the host executes.
    Function,
    /// A tool the provider executes itself.
    ProviderExecuted,
    /// A declaration the provider supplies and the host does not execute.
    ProviderSchema,
}

/// How finely the model streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StreamingGranularity {
    /// As deltas within a part.
    Delta,
    /// One part at a time.
    Part,
    /// Not at all.
    Disabled,
}

/// Whether and how the model caches prompt prefixes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CacheMode {
    /// No caching.
    #[default]
    None,
    /// The provider caches prefixes on its own.
    Automatic,
    /// The host marks the content that may be cached.
    Explicit,
}

/// Independent on/off capabilities. They are a closed, typed set instead of
/// loose booleans so hosts and adapters stay in sync as providers evolve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Feature {
    /// The model attaches citations to text.
    Citations,
    /// The model can ask for several calls in one turn.
    ParallelToolCalls,
    /// The host can force a tool call.
    ForcedToolChoice,
    /// The provider offers a batch endpoint.
    Batch,
    /// Token-level log probabilities (`top_logprobs`) for a turn.
    Logprobs,
}

/// The kinds of structured output a model can produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StructuredOutputMode {
    /// Valid JSON of any shape.
    JsonObject,
    /// JSON that follows a supplied schema.
    JsonSchema,
    /// A schema the provider enforces exactly.
    StrictSchema,
}

/// What a model can do. The host fills this in from whatever source it trusts
/// (a JSON file, an endpoint, provider docs); the engine only asks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Capabilities {
    /// What the model accepts and produces, with the host's limits.
    pub modalities: ModalityCapabilities,
    /// Known generation parameters; an incomplete list leaves others unknown.
    #[serde(default)]
    pub generation: GenerationSupport,
    /// What the model's reasoning supports.
    #[serde(default)]
    pub reasoning: Reasoning,
    /// The tool kinds the model accepts.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tool_kinds: BTreeSet<ToolKind>,
    /// The independent features the model declares.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub features: BTreeSet<Feature>,
    /// How finely the model streams, when it does.
    pub streaming: Option<StreamingGranularity>,
    /// The structured-output modes the model can produce.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub structured_output: BTreeSet<StructuredOutputMode>,
    /// Whether and how the model caches prompt prefixes.
    pub cache: CacheMode,
    /// The context window in tokens, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context: Option<u64>,
    /// The largest answer in tokens, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u64>,
}

impl Capabilities {
    /// Starts a fluent, fully typed builder.
    ///
    /// Every setter takes a closed enum or a typed value, never a string, so a
    /// descriptor is built by name instead of by string or field position.
    #[must_use]
    pub fn builder() -> CapabilitiesBuilder {
        CapabilitiesBuilder::default()
    }

    /// Whether the model accepts a tool kind.
    #[must_use]
    pub fn supports(&self, kind: ToolKind) -> bool {
        self.tool_kinds.contains(&kind)
    }

    /// Whether the model declares a feature.
    #[must_use]
    pub fn supports_feature(&self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }

    /// Fails unless the model supports the requested reasoning mode.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] when the request cannot be honored.
    pub fn check_reasoning(&self, model: &ModelRef, request: ReasoningRequest) -> Result<()> {
        let reasoning = &self.reasoning;
        match request {
            ReasoningRequest::Disabled => {
                if reasoning.supported && !reasoning.can_disable {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "disabling reasoning".to_owned(),
                    });
                }
            }
            ReasoningRequest::Automatic => {}
            ReasoningRequest::Effort(effort) => {
                if !reasoning.supported || !reasoning.efforts.contains(&effort) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("reasoning effort {effort:?}"),
                    });
                }
            }
            ReasoningRequest::Budget(budget) => {
                if !reasoning.supported || !reasoning.supports_budget {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "a reasoning token budget".to_owned(),
                    });
                }
                if reasoning.max_budget.is_some_and(|max| budget > max) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!(
                            "a reasoning budget above {}",
                            reasoning.max_budget.unwrap_or(0)
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// Validates the effective request before passing it to the wire adapter.
    ///
    /// # Errors
    ///
    /// Returns an error if a requested feature, parameter value, or part is unsupported.
    pub fn check_request(&self, model: &ModelRef, request: &ModelRequest) -> Result<()> {
        self.check_reasoning(model, request.reasoning)?;
        self.check_generation(model, &request.params)?;
        self.check_tools(model, &request.tools)?;
        self.check_part_iter(model, request.messages.iter().flat_map(|msg| &msg.parts))
    }

    /// Enforces the host-configured limits for every part. Without configured
    /// limits nothing is rejected, which is the model-agnostic default.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] for an unsupported modality, an unaccepted
    /// MIME type, an oversized payload, or too many parts of one modality.
    pub fn check_parts(&self, model: &ModelRef, parts: &[Part]) -> Result<()> {
        self.check_part_iter(model, parts)
    }

    fn check_part_iter<'a>(
        &self,
        model: &ModelRef,
        parts: impl IntoIterator<Item = &'a Part>,
    ) -> Result<()> {
        let mut counts: BTreeMap<Modality, u32> = BTreeMap::new();
        for part in parts {
            let Part::Media(media) = part else {
                continue;
            };
            let modality = Modality::from(media.kind);
            let Some(limits) = self.modalities.limits(modality) else {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("input modality {modality:?}"),
                });
            };
            if !limits.accepts_mime(&media.mime) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("MIME type {}", media.mime),
                });
            }
            if let Some(max_bytes) = limits.max_bytes {
                let bytes = media.inline_len() as u64;
                if bytes > max_bytes {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("{modality:?} larger than {max_bytes} bytes"),
                    });
                }
            }
            let count = counts.entry(modality).or_insert(0);
            *count += 1;
            if limits.max_count.is_some_and(|max| *count > max) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("more than {count} {modality:?} parts"),
                });
            }
        }
        Ok(())
    }

    /// Fails when the model cannot accept one of the offered tool kinds.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] for an unsupported tool kind.
    pub fn check_tools(&self, model: &ModelRef, tools: &[ToolSpec]) -> Result<()> {
        for tool in tools {
            if !self.supports(tool.kind) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("tool kind {:?} ({})", tool.kind, tool.name),
                });
            }
        }
        Ok(())
    }

    /// Fails when the model cannot honor a generation parameter the turn asks
    /// for. Parameter values are validated before feature support is checked.
    ///
    /// # Errors
    ///
    /// Returns a capability error for unsupported features and an input or
    /// limit error for invalid parameter values.
    pub fn check_generation(&self, model: &ModelRef, params: &GenerationParams) -> Result<()> {
        params.validate()?;
        for param in params.requested_params() {
            if self.generation.support(param) == ParameterSupport::Unsupported {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("generation parameter {param:?}"),
                });
            }
        }
        if params.output_schema.is_some()
            && !self
                .structured_output
                .contains(&StructuredOutputMode::JsonSchema)
            && !self
                .structured_output
                .contains(&StructuredOutputMode::StrictSchema)
        {
            return Err(Error::Capability {
                model: model.clone(),
                feature: "structured output with a JSON schema".to_owned(),
            });
        }
        let Some(top) = params.logprobs else {
            return Ok(());
        };
        if top > MAX_TOP_LOGPROBS {
            return Err(Error::LimitExceeded {
                what: "logprobs".to_owned(),
                limit: usize::from(MAX_TOP_LOGPROBS),
            });
        }
        if !self.supports_feature(Feature::Logprobs) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: "log probabilities".to_owned(),
            });
        }
        Ok(())
    }
}

/// Fluent, fully typed constructor for [`Capabilities`], started by
/// [`Capabilities::builder`].
#[derive(Debug, Default)]
pub struct CapabilitiesBuilder {
    capabilities: Capabilities,
}

impl CapabilitiesBuilder {
    /// Accepts `modality` as an input modality with no extra limits.
    #[must_use]
    pub fn input(mut self, modality: Modality) -> Self {
        self.capabilities
            .modalities
            .allow_input(modality, ModalityLimits::default());
        self
    }

    /// Accepts `modality` as an input modality under host-supplied limits.
    #[must_use]
    pub fn input_limits(mut self, modality: Modality, limits: ModalityLimits) -> Self {
        self.capabilities.modalities.allow_input(modality, limits);
        self
    }

    /// Produces `modality` as an output modality.
    #[must_use]
    pub fn output(mut self, modality: Modality) -> Self {
        self.capabilities.modalities.allow_output(modality);
        self
    }

    /// Sets the model's known generation parameter support.
    #[must_use]
    pub fn generation(mut self, generation: GenerationSupport) -> Self {
        self.capabilities.generation = generation;
        self
    }

    /// Sets the reasoning descriptor.
    #[must_use]
    pub fn reasoning(mut self, reasoning: Reasoning) -> Self {
        self.capabilities.reasoning = reasoning;
        self
    }

    /// Adds one accepted tool kind.
    #[must_use]
    pub fn tool_kind(mut self, kind: ToolKind) -> Self {
        self.capabilities.tool_kinds.insert(kind);
        self
    }

    /// Adds several accepted tool kinds.
    #[must_use]
    pub fn tool_kinds(mut self, kinds: impl IntoIterator<Item = ToolKind>) -> Self {
        self.capabilities.tool_kinds.extend(kinds);
        self
    }

    /// Adds one supported feature flag.
    #[must_use]
    pub fn feature(mut self, feature: Feature) -> Self {
        self.capabilities.features.insert(feature);
        self
    }

    /// Adds several supported feature flags.
    #[must_use]
    pub fn features(mut self, features: impl IntoIterator<Item = Feature>) -> Self {
        self.capabilities.features.extend(features);
        self
    }

    /// Sets the streaming granularity.
    #[must_use]
    pub fn streaming(mut self, granularity: StreamingGranularity) -> Self {
        self.capabilities.streaming = Some(granularity);
        self
    }

    /// Adds one supported structured-output mode.
    #[must_use]
    pub fn structured_output(mut self, mode: StructuredOutputMode) -> Self {
        self.capabilities.structured_output.insert(mode);
        self
    }

    /// Sets the prompt-cache mode.
    #[must_use]
    pub fn cache(mut self, mode: CacheMode) -> Self {
        self.capabilities.cache = mode;
        self
    }

    /// Sets the maximum context window in tokens.
    #[must_use]
    pub fn max_context(mut self, tokens: u64) -> Self {
        self.capabilities.max_context = Some(tokens);
        self
    }

    /// Sets the maximum output in tokens.
    #[must_use]
    pub fn max_output(mut self, tokens: u64) -> Self {
        self.capabilities.max_output = Some(tokens);
        self
    }

    /// Finishes the descriptor.
    #[must_use]
    pub fn build(self) -> Capabilities {
        self.capabilities
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    fn model() -> ModelRef {
        ModelRef::from_str("openai/gpt-5").expect("model")
    }

    #[test]
    fn reasoning_errors_name_the_model_and_feature() {
        let capabilities = Capabilities::default();
        let error = capabilities
            .check_reasoning(&model(), ReasoningRequest::Effort(ReasoningEffort::High))
            .expect_err("unsupported");
        match error {
            Error::Capability {
                model: named,
                feature,
            } => {
                assert_eq!(named, model());
                assert!(feature.contains("reasoning"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn the_top_efforts_use_their_provider_names() {
        assert_eq!(
            serde_json::to_string(&ReasoningEffort::XHigh).expect("xhigh"),
            "\"xhigh\""
        );
        assert_eq!(
            serde_json::to_string(&ReasoningEffort::Max).expect("max"),
            "\"max\""
        );
    }

    #[test]
    fn media_needs_the_input_modality() {
        use crate::domain::media::{MediaPart, MediaSource};
        let part = Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Url("https://example.com/a.png".to_owned()),
            MimeType::new("image/png").expect("mime"),
        ));
        assert!(
            Capabilities::default()
                .check_parts(&model(), &[part])
                .is_err()
        );
    }

    #[test]
    fn configured_limits_are_enforced_and_optional() {
        use crate::domain::media::{MediaPart, MediaSource};
        let mut capabilities = Capabilities::default();
        let mut limits = ModalityLimits::default();
        limits
            .mime_types
            .insert(MimeType::new("image/png").expect("mime"));
        limits.max_count = Some(1);
        capabilities.modalities.allow_input(Modality::Image, limits);

        let png = || {
            Part::Media(MediaPart::new(
                MediaKind::Image,
                MediaSource::Inline(vec![0u8; 4]),
                MimeType::new("image/png").expect("mime"),
            ))
        };
        assert!(capabilities.check_parts(&model(), &[png()]).is_ok());
        assert!(capabilities.check_parts(&model(), &[png(), png()]).is_err());

        let webp = Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Inline(vec![0u8; 4]),
            MimeType::new("image/webp").expect("mime"),
        ));
        assert!(capabilities.check_parts(&model(), &[webp]).is_err());
    }

    #[test]
    fn the_builder_composes_a_descriptor_without_strings() {
        let capabilities = Capabilities::builder()
            .input(Modality::Text)
            .input(Modality::Image)
            .output(Modality::Text)
            .tool_kind(ToolKind::Function)
            .feature(Feature::ParallelToolCalls)
            .streaming(StreamingGranularity::Delta)
            .reasoning(Reasoning {
                supported: true,
                supports_budget: true,
                ..Reasoning::default()
            })
            .max_context(200_000)
            .max_output(32_000)
            .build();

        assert!(capabilities.modalities.supports_input(Modality::Text));
        assert!(capabilities.modalities.supports_input(Modality::Image));
        assert!(capabilities.modalities.supports_output(Modality::Text));
        assert!(!capabilities.modalities.supports_output(Modality::Image));
        assert!(capabilities.supports(ToolKind::Function));
        assert!(capabilities.supports_feature(Feature::ParallelToolCalls));
        assert_eq!(capabilities.streaming, Some(StreamingGranularity::Delta));
        assert!(capabilities.reasoning.supported);
        assert_eq!(capabilities.max_context, Some(200_000));
        assert_eq!(capabilities.max_output, Some(32_000));
    }
}
