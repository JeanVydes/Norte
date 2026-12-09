//! Decode native source locations into the core citation type.
use norte_core::{Citation, CitationSource, Result};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

#[derive(Deserialize)]
#[serde(untagged)]
enum Source {
    Known(KnownSource),
    Extension(OtherSource),
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum KnownSource {
    #[serde(rename = "char_location")]
    Character {
        start_char_index: u32,
        end_char_index: u32,
        document_title: Option<String>,
    },
    #[serde(rename = "search_result_location")]
    Search {
        source: String,
        title: Option<String>,
    },
}
#[derive(Deserialize, Serialize)]
struct OtherSource {
    #[serde(rename = "type", deserialize_with = "other_kind")]
    kind: String,
    // Page, block, encrypted and future locations have no lossless neutral equivalent.
    #[serde(flatten)]
    fields: Map<String, Value>,
}
fn other_kind<'de, D: Deserializer<'de>>(de: D) -> std::result::Result<String, D::Error> {
    let kind = String::deserialize(de)?;
    if matches!(
        kind.as_str(),
        "" | "char_location" | "search_result_location"
    ) {
        Err(serde::de::Error::custom("malformed Messages citation"))
    } else {
        Ok(kind)
    }
}

impl Source {
    fn into_citation(self) -> Result<Citation> {
        let (source, title) = match self {
            Self::Known(KnownSource::Character {
                start_char_index: start,
                end_char_index: end,
                document_title,
            }) => (CitationSource::Range { start, end }, document_title),
            Self::Known(KnownSource::Search { source: url, title }) => {
                (CitationSource::Url(url), title)
            }
            Self::Extension(rest) => {
                let title = rest
                    .fields
                    .get("document_title")
                    .or_else(|| rest.fields.get("title"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                (
                    CitationSource::Extension {
                        namespace: "anthropic".into(),
                        data: serde_json::to_value(rest)?,
                    },
                    title,
                )
            }
        };
        Ok(Citation { source, title })
    }
}
pub(super) fn citation_of(native: &Value) -> Result<Citation> {
    Source::deserialize(native)?.into_citation()
}
pub(super) fn citations<'de, D: Deserializer<'de>>(
    de: D,
) -> std::result::Result<Vec<Citation>, D::Error> {
    Option::<Vec<Source>>::deserialize(de)?
        .unwrap_or_default()
        .into_iter()
        .map(Source::into_citation)
        .collect::<Result<_>>()
        .map_err(serde::de::Error::custom)
}
