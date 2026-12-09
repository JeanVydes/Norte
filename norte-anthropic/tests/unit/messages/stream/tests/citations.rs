use super::shared::*;

#[tokio::test]
async fn char_citations_become_neutral_ranges() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Rust is fast"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"char_location","cited_text":"Rust","document_index":0,"document_title":"intro.txt","start_char_index":0,"end_char_index":4}}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
    let StreamEvent::Citation { index, citation } = &events[2] else {
        panic!("expected a citation");
    };
    assert_eq!(*index, 0);
    assert_eq!(citation.source, CitationSource::Range { start: 0, end: 4 });
    assert_eq!(citation.title.as_deref(), Some("intro.txt"));
}

#[tokio::test]
async fn search_result_citations_become_urls() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"search_result_location","cited_text":"x","source":"https://example.test","title":"Example"}}}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("Example"));
}

#[tokio::test]
async fn unknown_citations_keep_the_vendor_payload() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"future_location","token":"abc"}}}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation");
    };
    let CitationSource::Extension { namespace, data } = &citation.source else {
        panic!("expected an extension source");
    };
    assert_eq!(namespace, "anthropic");
    assert_eq!(data["token"], "abc");
}

#[tokio::test]
async fn page_ranges_retain_their_native_units_and_attribution() {
    let events=drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"page_location","document_title":"manual","document_index":2,"start_page_number":3,"end_page_number":5}}}"#,
    ]).await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected page citation")
    };
    let CitationSource::Extension { data, .. } = &citation.source else {
        panic!("page numbers are not character offsets")
    };
    assert_eq!(data["document_index"], 2);
    assert_eq!(data["start_page_number"], 3);
    assert_eq!(citation.title.as_deref(), Some("manual"));
}
