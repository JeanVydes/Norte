//! Native usage and mapping into the neutral vocabulary.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
/// Native `GenerateContent` token accounting, including provider-only details.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageMetadata {
    /// Input tokens.
    pub prompt_token_count: Option<u64>,
    /// Candidate tokens.
    pub candidates_token_count: Option<u64>,
    /// Thought tokens.
    pub thoughts_token_count: Option<u64>,
    /// Cached prompt tokens.
    pub cached_content_token_count: Option<u64>,
    /// Native total, not inferred from other counters.
    pub total_token_count: Option<u64>,
    /// Tool-use prompt tokens.
    pub tool_use_prompt_token_count: Option<u64>,
    /// Prompt counts by modality.
    pub prompt_tokens_details: Option<Vec<ModalityCount>>,
    /// Candidate counts by modality.
    pub candidates_tokens_details: Option<Vec<ModalityCount>>,
    /// Cache counts by modality.
    pub cache_tokens_details: Option<Vec<ModalityCount>>,
    /// Tool prompt counts by modality.
    pub tool_use_prompt_tokens_details: Option<Vec<ModalityCount>>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Token count for one native modality.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModalityCount {
    /// Open-ended modality name.
    pub modality: String,
    /// Number of tokens.
    pub token_count: u64,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

use norte_core::{Result, Usage};
use std::collections::BTreeMap;
impl UsageMetadata {
    /// Map native counters using the host's optional usage-field aliases, retaining
    /// native totals and modality details for which Norte has no neutral field.
    ///
    /// # Errors
    /// Returns a codec error if native modality details cannot be represented.
    pub fn into_usage(mut self, aliases: Option<&BTreeMap<String, String>>) -> Result<Usage> {
        let mut mapped = Usage::default();
        let mut custom = Vec::new();
        for (native, neutral) in aliases.into_iter().flatten() {
            let value = match native.as_str() {
                "promptTokenCount" => self.prompt_token_count.take(),
                "candidatesTokenCount" => self.candidates_token_count.take(),
                "thoughtsTokenCount" => self.thoughts_token_count.take(),
                "cachedContentTokenCount" => self.cached_content_token_count.take(),
                "totalTokenCount" => self.total_token_count.take(),
                "toolUsePromptTokenCount" => self.tool_use_prompt_token_count.take(),
                key => self
                    .extra
                    .get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| self.extra.remove(key).map(|_| n)),
            };
            if let Some(value) = value {
                custom.push((neutral, value));
            }
        }
        mapped.input_tokens = self.prompt_token_count;
        mapped.output_tokens = self.candidates_token_count;
        mapped.cache_read_tokens = self.cached_content_token_count;
        mapped.reasoning_tokens = self.thoughts_token_count;
        for (neutral, value) in custom {
            claim(&mut mapped, neutral, value);
        }
        mapped.vendor = self.extra.into_iter().collect();
        for (key, count) in [
            ("totalTokenCount", self.total_token_count),
            ("toolUsePromptTokenCount", self.tool_use_prompt_token_count),
        ] {
            if let Some(count) = count {
                mapped.vendor.insert(key.to_owned(), count.into());
            }
        }
        for (key, details) in [
            ("promptTokensDetails", self.prompt_tokens_details),
            ("candidatesTokensDetails", self.candidates_tokens_details),
            ("cacheTokensDetails", self.cache_tokens_details),
            (
                "toolUsePromptTokensDetails",
                self.tool_use_prompt_tokens_details,
            ),
        ] {
            if let Some(details) = details {
                mapped
                    .vendor
                    .insert(key.to_owned(), serde_json::to_value(details)?);
            }
        }
        Ok(mapped)
    }
}
fn claim(usage: &mut Usage, field: &str, value: u64) {
    let slot = match field {
        "input_tokens" | "prompt_tokens" => &mut usage.input_tokens,
        "output_tokens" | "completion_tokens" => &mut usage.output_tokens,
        "reasoning_tokens" => &mut usage.reasoning_tokens,
        "cache_read_tokens" => &mut usage.cache_read_tokens,
        "cache_write_tokens" => &mut usage.cache_write_tokens,
        "audio_input_tokens" => &mut usage.audio_input_tokens,
        "audio_output_tokens" => &mut usage.audio_output_tokens,
        other => {
            usage.extension.insert(other.to_owned(), value);
            return;
        }
    };
    *slot = Some(value);
}
