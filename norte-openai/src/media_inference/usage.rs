//! Reported media token counts, with untouched vendor dimensions for billing detail.
use norte_core::Usage;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub(super) struct MediaUsage {
    #[serde(rename = "type")]
    billing_kind: Option<String>,
    seconds: Option<serde_json::Number>,
    total_tokens: Option<u64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    input_token_details: Option<TokenDetails>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}
#[derive(Deserialize)]
struct TokenDetails {
    audio_tokens: Option<u64>,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}
impl From<MediaUsage> for Usage {
    fn from(value: MediaUsage) -> Self {
        let mut usage = Usage::default();
        usage.input_tokens = value.input_tokens;
        usage.output_tokens = value.output_tokens;
        usage.vendor = value.extra;
        // The common usage dimensions do not invent token counts for time-billed audio.
        if let Some(kind) = value.billing_kind {
            usage.vendor.insert("type".into(), kind.into());
        }
        if let Some(seconds) = value.seconds {
            usage
                .vendor
                .insert("seconds".into(), Value::Number(seconds));
        }
        if let Some(total) = value.total_tokens {
            usage.vendor.insert("total_tokens".into(), total.into());
        }

        if let Some(detail) = value.input_token_details {
            usage.audio_input_tokens = detail.audio_tokens;
            if !detail.extra.is_empty() {
                usage.vendor.insert(
                    "input_token_details".to_owned(),
                    Value::Object(detail.extra),
                );
            }
        }
        usage
    }
}
