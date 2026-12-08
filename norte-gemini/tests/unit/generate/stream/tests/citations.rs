//! Tests for the citations a candidate's metadata produces.

use super::super::*;
use super::fixtures::*;
use norte_core::CitationSource;
use serde_json::json;

#[tokio::test]
async fn grounding_metadata_becomes_url_citations() {
    let events = drain(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Rust is fast"}]},"groundingMetadata":{"groundingChunks":[{"web":{"uri":"https://example.test/rust","title":"Rust"}}],"groundingSupports":[{"segment":{"startIndex":0,"endIndex":4},"groundingChunkIndices":[0]}]},"finishReason":"STOP"}]}"#,
    ])
    .await;
    let StreamEvent::Citation { index, citation } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(*index, 0);
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test/rust".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("Rust"));
}
#[tokio::test]
async fn citation_metadata_sources_become_citations() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Rust"}]},"citationMetadata":{"citationSources":[{"uri":"https://example.test/a","title":"A"},{"uri":"https://example.test/b","title":"B","startIndex":0,"endIndex":4,"license":"CC"}]}}]}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test/a".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("A"));
    let StreamEvent::Citation { citation, .. } = &events[2] else {
        panic!("expected a citation");
    };
    assert_eq!(
        citation.source,
        CitationSource::Extension {
            namespace: "google".to_owned(),
            data: json!({
                "uri": "https://example.test/b",
                "title": "B",
                "startIndex": 0,
                "endIndex": 4,
                "license": "CC",
            }),
        }
    );
    assert_eq!(citation.title.as_deref(), Some("B"));
}
#[tokio::test]
async fn grounding_attributions_become_citations() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Rust"}]},"groundingAttributions":[{"sourceId":{"groundingChunk":{"web":{"uri":"https://example.test/a","title":"A"}}},"content":{"parts":[{"text":"Rust"}]}}]}]}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation, got {events:?}");
    };
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test/a".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("A"));
}
