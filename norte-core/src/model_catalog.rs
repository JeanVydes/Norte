//! What a vendor says about one of its models, in the neutral vocabulary.
//!
//! Discovery is the one call that describes models instead of using them, so
//! its answer is here, in core, and every vendor's response is read into it by
//! [`crate::model_catalog::ModelPage::from_value`].
//!
//! Only what every vendor reports is a field: an id and a display name.
//! Everything else differs per vendor (token limits are Gemini's, an owner is
//! OpenAI's, a canonical slug is OpenRouter's) and is kept verbatim in
//! [`crate::model_catalog::ModelInfo::vendor`] rather than promoted into a neutral field that would be
//! empty for the others.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::id::ModelId;

/// One model a vendor offers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// The model's id, as the vendor names it: the one a request takes.
    pub id: ModelId,
    /// A human-facing name, when the vendor has one distinct from the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Everything the vendor reported that this vocabulary does not model,
    /// kept verbatim under its own key.
    #[serde(flatten)]
    pub vendor: BTreeMap<String, Value>,
}

impl ModelInfo {
    /// The keys a vendor may name the id with.
    const ID_KEYS: [&'static str; 4] = ["id", "name", "slug", "model"];
    /// The keys a vendor may name the display name with.
    const DISPLAY_KEYS: [&'static str; 5] =
        ["displayName", "display_name", "display", "title", "label"];

    /// A model with only its id known.
    #[must_use]
    pub fn new(id: ModelId) -> Self {
        Self {
            id,
            display_name: None,
            vendor: BTreeMap::new(),
        }
    }

    /// Reads one vendor entry.
    ///
    /// The id is the first of the known id keys that is a string, with a
    /// `models/` resource prefix removed: a resource path is not the id a
    /// generation request takes. The display name is the first of the known
    /// display keys, or the vendor's `name` when that is not the id (a router
    /// means the display name by it; Gemini means the resource). The rest stays
    /// in `vendor`.
    ///
    /// # Errors
    ///
    /// Returns a codec error when no key holds an id.
    pub fn from_value(value: &Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| crate::Error::Codec("a model entry is not an object".to_owned()))?;
        let (id_key, raw_id) = Self::ID_KEYS
            .iter()
            .find_map(|key| {
                object
                    .get(*key)
                    .and_then(Value::as_str)
                    .map(|id| (*key, id))
            })
            .ok_or_else(|| crate::Error::Codec("a model entry names no id".to_owned()))?;
        let id = ModelId::new(raw_id.strip_prefix("models/").unwrap_or(raw_id))?;
        let (display_key, display) = Self::DISPLAY_KEYS
            .iter()
            .find_map(|key| {
                object
                    .get(*key)
                    .and_then(Value::as_str)
                    .map(|name| (*key, name))
            })
            .or_else(|| {
                object
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| *name != raw_id)
                    .map(|name| ("name", name))
            })
            .unzip();
        let mut vendor: BTreeMap<String, Value> = object
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        // Only what was claimed leaves: another spelling of the same thing is
        // still vendor metadata, and dropping it would lose what we promise to
        // keep.
        for key in [Some(id_key), display_key].into_iter().flatten() {
            vendor.remove(key);
        }
        Ok(Self {
            id,
            display_name: display.map(ToOwned::to_owned),
            vendor,
        })
    }

    /// Keeps the rest of a vendor's object, under `vendor`.
    #[must_use]
    pub fn with_vendor(mut self, vendor: BTreeMap<String, Value>) -> Self {
        self.vendor = vendor;
        self
    }

    /// A field the vendor reported, by its own name.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.vendor.get(key)
    }

    /// Whether the vendor says this model supports `method`.
    ///
    /// The methods are the vendor's own list (`supportedGenerationMethods` on
    /// `Gemini`); a vendor that lists none says nothing, so the answer is
    /// `false`. Nothing is inferred from an id: a model only embeds if its
    /// vendor said so.
    #[must_use]
    pub fn supports(&self, method: &str) -> bool {
        self.get("supportedGenerationMethods")
            .and_then(Value::as_array)
            .is_some_and(|methods| {
                methods
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|listed| listed == method)
            })
    }

    /// Whether the vendor says this model can embed.
    #[must_use]
    pub fn embeds(&self) -> bool {
        self.supports("embedContent") || self.supports("batchEmbedContents")
    }

    /// Whether the vendor says this model can generate.
    #[must_use]
    pub fn generates(&self) -> bool {
        self.supports("generateContent") || self.supports("streamGenerateContent")
    }
}

/// One page of a vendor's model list.
///
/// A vendor that pages returns a cursor; one that does not leaves it `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelPage {
    /// The models on this page.
    pub models: Vec<ModelInfo>,
    /// Where the next page starts, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

impl ModelPage {
    /// The keys a vendor may put the list under.
    const LIST_KEYS: [&'static str; 4] = ["data", "models", "items", "results"];
    /// The keys a vendor may put the next cursor under.
    const CURSOR_KEYS: [&'static str; 7] = [
        "nextPageToken",
        "next_page_token",
        "next",
        "last_id",
        "after_id",
        "next_cursor",
        "cursor",
    ];

    /// Reads one vendor response.
    ///
    /// A vendor with more than one page says so with a cursor, or with
    /// `has_more`; a page that says neither is the last one.
    ///
    /// # Errors
    ///
    /// Returns a codec error when no key holds a list of models, and one for
    /// each entry that names no id.
    pub fn from_value(value: &Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| crate::Error::Codec("the model list is not an object".to_owned()))?;
        let entries = Self::LIST_KEYS
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_array))
            .ok_or_else(|| {
                crate::Error::Codec("the answer carries no list of models".to_owned())
            })?;
        let models = entries
            .iter()
            .map(ModelInfo::from_value)
            .collect::<Result<Vec<_>>>()?;
        // A vendor that pages says so: with `has_more`, or by carrying a cursor.
        let more = object
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                Self::CURSOR_KEYS.iter().any(|key| {
                    object
                        .get(*key)
                        .and_then(Value::as_str)
                        .is_some_and(|c| !c.is_empty())
                })
            });
        let next_cursor = if more {
            Self::CURSOR_KEYS
                .iter()
                .find_map(|key| object.get(*key).and_then(Value::as_str))
                .filter(|cursor| !cursor.is_empty())
                .map(ToOwned::to_owned)
        } else {
            None
        };
        Ok(Self {
            models,
            next_cursor,
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/model_catalog/tests.rs"]
mod tests;
