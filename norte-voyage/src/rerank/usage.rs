//! Accounting on indexed ranking wires. Billing units are not model token counts.
use norte_core::{Result, Usage};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub(super) struct IndexedUsage {
    total_tokens: Option<u64>,
    #[serde(flatten)]
    extensions: BTreeMap<String, Value>,
}

impl From<IndexedUsage> for Usage {
    fn from(native: IndexedUsage) -> Self {
        let mut usage = Self::default();
        usage.vendor = native.extensions;
        if let Some(total) = native.total_tokens {
            // The producer did not report an input/output split.
            usage.vendor.insert("total_tokens".into(), total.into());
        }
        usage
    }
}

#[derive(Deserialize)]
pub(super) struct Metered {
    tokens: Option<TokenBreakdown>,
    billed_units: Option<BilledUnits>,
}

#[derive(Deserialize)]
struct TokenBreakdown {
    input_tokens: Option<Number>,
    output_tokens: Option<Number>,
    #[serde(flatten)]
    extensions: Map<String, Value>,
}

impl Metered {
    pub(super) fn normalize(self) -> Result<Option<Usage>> {
        if self.tokens.is_none() && self.billed_units.is_none() {
            return Ok(None);
        }
        let mut usage = Usage::default();
        if let Some(mut t) = self.tokens {
            usage.input_tokens = token_count(t.input_tokens, "input_tokens", &mut t.extensions);
            usage.output_tokens = token_count(t.output_tokens, "output_tokens", &mut t.extensions);
            if !t.extensions.is_empty() {
                usage
                    .vendor
                    .insert("tokens".into(), Value::Object(t.extensions));
            }
        }
        if let Some(billed) = self.billed_units {
            // Usage has no neutral monetary/billing dimensions.
            usage
                .vendor
                .insert("billed_units".into(), serde_json::to_value(billed)?);
        }
        Ok(Some(usage))
    }
}

// Only an actual unsigned count fits the neutral vocabulary. Preserve any
// other native number exactly instead of guessing or rounding token counts.
fn token_count(
    number: Option<Number>,
    key: &str,
    extensions: &mut Map<String, Value>,
) -> Option<u64> {
    let number = number?;
    let value = number.as_u64();
    if value.is_none() {
        extensions.insert(key.to_owned(), Value::Number(number));
    }
    value
}

#[derive(Deserialize, Serialize)]
struct BilledUnits {
    #[serde(skip_serializing_if = "Option::is_none")]
    search_units: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    classifications: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    images: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pages: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_tokens: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_tokens: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_tokens: Option<Number>,
    #[serde(flatten)]
    extensions: Map<String, Value>,
}
