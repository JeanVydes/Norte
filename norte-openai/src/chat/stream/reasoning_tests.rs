//! The reasoning reader: the shapes it accepts, and the state it keeps across
//! chunks.

use norte_http::{Quirk, Quirks, ReasoningFormat};
use serde_json::json;

use super::ReasoningReader;

fn with(format: ReasoningFormat) -> Quirks {
    [Quirk::ReasoningFormat(format)].into_iter().collect()
}

#[test]
fn a_reasoning_field_keeps_the_visible_answer() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::Field {
        name: "reasoning_content".to_owned(),
    }));
    let reads = reader.read(&json!({
        "reasoning_content": "Thinking...",
        "content": "Answer"
    }));
    assert_eq!(reads.text.as_deref(), Some("Answer"));
    assert_eq!(reads.reasoning, vec!["Thinking...".to_owned()]);
}

#[test]
fn structured_reasoning_keeps_the_visible_answer() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::Structured {
        field: "reasoning_details".to_owned(),
    }));
    let block = json!({ "type": "reasoning.text", "text": "why" });
    let reads = reader.read(&json!({
        "reasoning_details": [block.clone()],
        "content": "answer"
    }));
    assert_eq!(reads.reasoning.len(), 0);
    assert_eq!(reads.opaque.len(), 0);
    assert_eq!(reads.structured_text, vec![("why".to_owned(), block)]);
    assert_eq!(reads.text.as_deref(), Some("answer"));
}

#[test]
fn the_held_tail_is_released_at_the_end() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::InlineTags {
        opening: "<thinking>".to_owned(),
        closing: "</thinking>".to_owned(),
    }));
    // The text ends in a prefix of the opening tag: it is held, not lost.
    let reads = reader.read(&json!({ "content": "x < y <thi" }));
    assert_eq!(reads.text.as_deref(), Some("x < y "));
    let tail = reader.finish();
    assert_eq!(tail.text.as_deref(), Some("<thi"));
    assert_eq!(tail.reasoning, Vec::<String>::new());
}

#[test]
fn a_held_tail_inside_an_open_tag_is_reasoning() {
    let mut reader = ReasoningReader::new(&with(ReasoningFormat::InlineTags {
        opening: "<thinking>".to_owned(),
        closing: "</thinking>".to_owned(),
    }));
    let reads = reader.read(&json!({ "content": "<thinking>why</thi" }));
    assert_eq!(reads.reasoning, vec!["why".to_owned()]);
    let tail = reader.finish();
    assert_eq!(tail.reasoning, vec!["</thi".to_owned()]);
    assert!(tail.text.is_none());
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
