//! One aspect of a read, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn a_binary_file_fails_instead_of_being_shown() {
    let directory = scratch("binary");
    let path = directory.join("blob.bin");
    std::fs::write(&path, [0x00, 0x01, 0xff, 0xfe]).expect("seed");

    let output = ReadTool::new()
        .call(plain(&path))
        .await
        .expect("the read itself works");

    assert!(output.is_error, "binary content is a failed call");
    let structured: ReadOutput =
        serde_json::from_value(output.structured.expect("structured")).expect("shape");
    assert_eq!(structured.text_kind, TextKind::Binary);
    assert!(
        structured.lines.is_empty(),
        "a binary file has no lines to show"
    );
    assert_eq!(structured.bytes, 4);
    let text = output.parts[0].as_text().expect("text");
    assert!(text.contains("binary"), "{text}");
}

#[tokio::test]
async fn a_lossy_file_is_shown_with_replacement_characters() {
    let directory = scratch("lossy");
    let path = directory.join("mixed.txt");
    std::fs::write(&path, b"ok\n\xff bad\n").expect("seed");

    let output = read(ReadTool::new(), plain(&path)).await;

    assert_eq!(output.text_kind, TextKind::Lossy);
    assert_eq!(output.total_lines, 2);
    assert_eq!(numbers(&output), vec![1, 2]);
    assert!(
        output.lines[1].text.contains('\u{fffd}'),
        "the byte that is not text is replaced: {:?}",
        output.lines[1].text
    );
    let text = rendered(ReadTool::new(), plain(&path)).await;
    assert!(text.contains("U+FFFD"), "the reader is told: {text}");
}

#[tokio::test]
async fn control_characters_are_escaped_in_the_result() {
    let directory = scratch("controls");
    let path = seed(&directory, "log.txt", "x\u{1b}y\rz\u{202e}w\ta\n");

    let output = read(ReadTool::new(), plain(&path)).await;

    assert_eq!(
        output.lines[0].text, "x\\ey\\rz\\u{202e}w\ta",
        "a control character cannot act on the terminal, and a tab is text"
    );
}
