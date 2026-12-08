//! The reasoning reader: the shapes it accepts, and the state it keeps across
//! chunks.

use norte_http::{Quirk, Quirks, ReasoningFormat};
use serde_json::json;

use super::ReasoningReader;

fn with(format: ReasoningFormat) -> Quirks {
    [Quirk::ReasoningFormat(format)].into_iter().collect()
}

#[test]
fn inline_tags_split_text_from_reasoning() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::InlineTags {
        opening: "<thinking>".to_owned(),
        closing: "</thinking>".to_owned(),
    }));
    let reads = reader.read(&json!({ "content": "before <thinking>why</thinking> after" }));
    assert_eq!(reads.text.as_deref(), Some("before  after"));
    assert_eq!(reads.reasoning, vec!["why".to_owned()]);
}

#[test]
fn inline_tags_survive_a_marker_split_across_chunks() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::InlineTags {
        opening: "<thinking>".to_owned(),
        closing: "</thinking>".to_owned(),
    }));
    // The opening marker arrives in three pieces, then the reasoning, then the
    // closing one in two.
    let mut reasoning = String::new();
    let mut text = String::new();
    for chunk in ["<thi", "nki", "ng>Reason", "ing</thi", "nking>Answer"] {
        let reads = reader.read(&json!({ "content": chunk }));
        reasoning.push_str(&reads.reasoning.concat());
        text.push_str(&reads.text.unwrap_or_default());
    }
    assert_eq!(reasoning, "Reasoning");
    assert_eq!(text, "Answer");
}

#[test]
fn an_empty_marker_does_not_loop() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::InlineTags {
        opening: String::new(),
        closing: String::new(),
    }));
    let reads = reader.read(&json!({ "content": "plain" }));
    assert_eq!(reads.text.as_deref(), Some("plain"));
    assert_eq!(reads.reasoning, Vec::<String>::new());
}

#[test]
fn content_blocks_keeps_the_visible_text_beside_reasoning() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::ContentBlocks {
        block_type: "thinking".to_owned(),
    }));
    let reads = reader.read(&json!({
        "content": [
            { "type": "thinking", "text": "why" },
            { "type": "text", "text": "answer" }
        ]
    }));
    assert_eq!(reads.reasoning, vec!["why".to_owned()]);
    assert_eq!(reads.text.as_deref(), Some("answer"));
}
