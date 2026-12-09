//! Per-deployment settings supplied by the host; no service or model ID selects limits.
use std::ops::RangeInclusive;
/// Decoded budget for ordered inline images. Absence means text/JSON inputs only.
#[derive(Clone, Copy, Debug)]
pub struct ImageLimits {
    /// Maximum number of images per snapshot.
    pub count: usize,
    /// Maximum decoded bytes in one image.
    pub each: usize,
    /// Maximum total decoded bytes.
    pub total: usize,
}
/// Model-specific input constraints from the host's configuration. The HTTP binding
/// independently enforces the UTF-8 encoded request-body limit, including base64.
#[derive(Clone, Debug)]
pub struct DecisionLimits {
    /// Maximum named questions per call.
    pub questions: usize,
    /// Maximum Unicode characters in a question name.
    pub name_chars: usize,
    /// Permitted number of alternatives for a choice.
    pub choices: RangeInclusive<usize>,
    /// Maximum levels in an ordered score.
    pub levels: usize,
    /// Whether inline image evidence is supported and its byte/count limits.
    pub images: Option<ImageLimits>,
    /// Require nonempty instructions and conservative ASCII identifier characters.
    pub strict_names: bool,
}
