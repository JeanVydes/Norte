//! The citations a candidate carries: grounding chunks and attributions, plus
//! the vendor's citation metadata.

use norte_core::{Citation, CitationSource, StreamEvent};
use serde_json::Value;

use super::Decoder;
use super::values::uri_only;

impl Decoder {
    /// Surfaces search / maps grounding as neutral `URL` citations on the text
    /// part being streamed, from both `groundingMetadata.groundingChunks` and a
    /// candidate's `groundingAttributions`.
    pub(super) fn grounding(&self, candidate: &Value, events: &mut Vec<StreamEvent>) {
        let Some(index) = self.text_index else {
            return;
        };
        let chunks = candidate
            .get("groundingMetadata")
            .and_then(|metadata| metadata.get("groundingChunks"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        let attributed = candidate
            .get("groundingAttributions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|attribution| attribution.get("sourceId"))
            .filter_map(|source| source.get("groundingChunk"));
        let mut seen = std::collections::BTreeSet::new();
        for chunk in chunks.chain(attributed) {
            let context = ["web", "retrievedContext", "maps"]
                .iter()
                .find_map(|key| chunk.get(*key));
            let Some(context) = context else {
                continue;
            };
            let Some(uri) = norte_core::wire::opt_str(context, "uri") else {
                continue;
            };
            if !seen.insert(uri.to_owned()) {
                continue;
            }
            events.push(StreamEvent::Citation {
                index,
                citation: Citation {
                    source: CitationSource::Url(uri.to_owned()),
                    title: norte_core::wire::opt_str(context, "title").map(ToOwned::to_owned),
                },
            });
        }
    }

    /// Surfaces `citationMetadata` sources as neutral citations on the text part
    /// being streamed. A source carrying only a URI maps onto a `URL` citation;
    /// one with ranges or licensing keeps its vendor object, so nothing is lost.
    pub(super) fn citation_metadata(&self, candidate: &Value, events: &mut Vec<StreamEvent>) {
        let Some(index) = self.text_index else {
            return;
        };
        let Some(metadata) = candidate
            .get("citationMetadata")
            .filter(|value| !value.is_null())
        else {
            return;
        };
        let Some(sources) = metadata
            .get("citationSources")
            .or_else(|| metadata.get("citations"))
            .and_then(Value::as_array)
        else {
            return;
        };
        let mut seen = std::collections::BTreeSet::new();
        for source in sources {
            if !seen.insert(source.to_string()) {
                continue;
            }
            let title = norte_core::wire::opt_str(source, "title").map(ToOwned::to_owned);
            let citation = match uri_only(source) {
                Some(uri) => Citation {
                    source: CitationSource::Url(uri.to_owned()),
                    title,
                },
                None => Citation {
                    source: CitationSource::Extension {
                        namespace: "google".to_owned(),
                        data: source.clone(),
                    },
                    title,
                },
            };
            events.push(StreamEvent::Citation { index, citation });
        }
    }
}
