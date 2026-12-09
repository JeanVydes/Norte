//! Neutral citations built from native generated candidate sources.
use crate::generate::output::Candidate;
use norte_core::{Citation, CitationSource, Result, StreamEvent};
use std::collections::BTreeSet;

pub(super) fn grounding(index: u32, candidate: &Candidate, events: &mut Vec<StreamEvent>) {
    let chunks = candidate
        .grounding_metadata
        .iter()
        .flat_map(|g| &g.grounding_chunks);
    let attributed = candidate
        .grounding_attributions
        .iter()
        .filter_map(|a| a.source_id.as_ref()?.grounding_chunk.as_ref());
    let mut seen = BTreeSet::new();
    for chunk in chunks.chain(attributed) {
        let Some(context) = chunk
            .web
            .as_ref()
            .or(chunk.retrieved_context.as_ref())
            .or(chunk.maps.as_ref())
        else {
            continue;
        };
        let Some(uri) = &context.uri else {
            continue;
        };
        if seen.insert(uri) {
            events.push(StreamEvent::Citation {
                index,
                citation: Citation {
                    source: CitationSource::Url(uri.clone()),
                    title: context.title.clone(),
                },
            });
        }
    }
}

pub(super) fn citation_metadata(
    index: u32,
    candidate: &Candidate,
    events: &mut Vec<StreamEvent>,
) -> Result<()> {
    let Some(metadata) = &candidate.citation_metadata else {
        return Ok(());
    };
    let mut seen = BTreeSet::new();
    let sources = if metadata.citation_sources.is_empty() {
        &metadata.citations
    } else {
        &metadata.citation_sources
    };
    for source in sources {
        let canonical = serde_json::to_string(source)?;
        if !seen.insert(canonical) {
            continue;
        }
        let uri = source.uri.as_ref().filter(|_| {
            source.start_index.is_none()
                && source.end_index.is_none()
                && source.license.is_none()
                && source.publication_date.is_none()
                && source.extra.is_empty()
        });
        let source_kind = match uri {
            Some(uri) => CitationSource::Url(uri.clone()),
            None => CitationSource::Extension {
                namespace: "google".to_owned(),
                data: serde_json::to_value(source)?,
            },
        };
        events.push(StreamEvent::Citation {
            index,
            citation: Citation {
                source: source_kind,
                title: source.title.clone(),
            },
        });
    }
    Ok(())
}
