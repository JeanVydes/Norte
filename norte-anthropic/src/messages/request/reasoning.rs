//! How a reasoning request becomes this wire's thinking configuration.

use norte_http::{Quirk, Quirks, ThinkingControl};

use super::{
    Error, GenerationCapabilities, MIN_THINKING_BUDGET, ModelRef, ModelRequest, ReasoningEffort,
    ReasoningRequest, Result, Thinking, ThinkingDisplay,
};

/// The effort name this wire writes, when the request names one.
pub(super) fn effort_name(request: ReasoningRequest) -> Option<&'static str> {
    match request {
        // Anthropic's lowest documented level is `low`; a host that overrides
        // the capability set with `minimal` still gets the closest level.
        ReasoningRequest::Effort(ReasoningEffort::Minimal | ReasoningEffort::Low) => Some("low"),
        ReasoningRequest::Effort(ReasoningEffort::Medium) => Some("medium"),
        ReasoningRequest::Effort(ReasoningEffort::High) => Some("high"),
        ReasoningRequest::Effort(ReasoningEffort::XHigh) => Some("xhigh"),
        ReasoningRequest::Effort(ReasoningEffort::Max) => Some("max"),
        _ => None,
    }
}

/// The `thinking` object for the requested mode, if the model takes one.
///
/// Anthropic has two thinking APIs. Through Claude 4.5, a host selects manual
/// extended thinking with `type: "enabled"` and a token budget. From Claude
/// 4.6, a host selects adaptive thinking with `type: "adaptive"` and steers its
/// depth with `output_config.effort`; the token budget remains valid on 4.6
/// only as a deprecated fallback, and 4.7 and later reject it. An explicit
/// request asks for visible summaries so a CLI can show what the model is
/// doing; `automatic` leaves the provider default (and, on the models where
/// adaptive thinking is on by default, its default display) untouched.
pub(super) fn thinking_config(
    model: &ModelRef,
    capabilities: &GenerationCapabilities,
    request: &ModelRequest,
    max_tokens: u64,
    quirks: &Quirks,
) -> Result<Option<Thinking>> {
    // A wire with no thinking field at all takes none, whatever was asked.
    if quirks.contains(&Quirk::ThinkingControl(ThinkingControl::None)) {
        return Ok(None);
    }
    let reasoning = capabilities.reasoning();
    match request.reasoning {
        ReasoningRequest::Automatic => Ok(None),
        ReasoningRequest::Disabled => {
            if reasoning.supported() && !reasoning.can_disable() {
                return Err(Error::InvalidInput(format!(
                    "anthropic: {model:?} does not allow thinking to be disabled"
                )));
            }
            if !reasoning.supported() {
                return Ok(None);
            }
            Ok(Some(Thinking::Disabled))
        }
        ReasoningRequest::Budget(tokens) => {
            if !reasoning.supported() || !reasoning.supports_budget() {
                return Err(Error::InvalidInput(format!(
                    "anthropic: {model:?} does not accept a thinking budget; use an effort level"
                )));
            }
            if tokens < MIN_THINKING_BUDGET {
                return Err(Error::InvalidInput(format!(
                    "anthropic: a thinking budget must be at least {MIN_THINKING_BUDGET} tokens"
                )));
            }
            if u64::from(tokens) >= max_tokens {
                return Err(Error::InvalidInput(format!(
                    "anthropic: a thinking budget of {tokens} must leave room under max_tokens ({max_tokens})"
                )));
            }
            Ok(Some(Thinking::Enabled {
                budget_tokens: tokens,
                display: ThinkingDisplay::Summarized,
            }))
        }
        ReasoningRequest::Effort(_) => {
            if !reasoning.supported() || reasoning.efforts().is_empty() {
                return Err(Error::InvalidInput(format!(
                    "anthropic: {model:?} does not accept an effort level; use auto or a token budget"
                )));
            }
            if adaptive_thinking(model) {
                Ok(Some(Thinking::Adaptive {
                    display: ThinkingDisplay::Summarized,
                }))
            } else {
                // On Claude 4.5, effort composes with a manual budget. A host
                // that asks only for effort gets effort, not thinking; the
                // budget request is how it asks for manual thinking.
                Ok(None)
            }
        }
        _ => Err(Error::InvalidInput(
            "anthropic: unsupported reasoning request".to_owned(),
        )),
    }
}

/// Whether this Claude generation takes the adaptive thinking object.
///
/// The model id is the only generation signal a wire request carries; the
/// capability set says which effort levels and budgets the host may offer, and
/// this says which of Anthropic's two thinking shapes they travel in. The
/// dateless ids from 4.6 on and the dated 4.5 ids both parse here.
pub(super) fn adaptive_thinking(model: &ModelRef) -> bool {
    let id = model.model.as_str();
    if id.contains("fable") || id.contains("mythos") {
        return true;
    }
    if !id.contains("claude") {
        return false;
    }
    claude_version(id).is_some_and(|(major, minor)| (major, minor) >= (4, 6))
}

/// Reads the `major.minor` generation from a Claude model id.
///
/// Families put the pair in different positions (`claude-3-7-sonnet`,
/// `claude-sonnet-4-6`, `claude-opus-5-5`), so the first small numeric pair is
/// the version. A date-only suffix is ignored rather than read as a generation.
pub(super) fn claude_version(id: &str) -> Option<(u32, u32)> {
    let id = id.rsplit('/').next().unwrap_or(id);
    let tokens: Vec<&str> = id.split(['-', '_', '.']).collect();
    for (position, token) in tokens.iter().enumerate() {
        let Ok(major) = token.parse::<u32>() else {
            continue;
        };
        if major > 20 {
            continue;
        }
        let minor = tokens
            .get(position.saturating_add(1))
            .and_then(|next| next.parse::<u32>().ok())
            .unwrap_or(0);
        return Some((major, minor));
    }
    None
}
