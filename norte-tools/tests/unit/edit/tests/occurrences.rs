//! One behaviour of the edit executor, with the cases that pin it.

use super::super::*;
use super::shared::*;
use crate::edit::matching::MAX_ANCHORS;

#[tokio::test]
async fn an_ambiguous_search_lists_every_occurrence() {
    let duplicated = format!("{SOURCE}\n{SOURCE}");
    let (path, request) = seeded(
        "ambiguous",
        &duplicated,
        vec![("pub struct Config {", "pub struct Settings {")],
    );
    let before = read(&path);
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "ambiguous");
    assert_eq!(structured["failures"][0]["occurrences"], 2);
    assert_eq!(
        structured["failures"][0]["candidates"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    assert_eq!(read(&path), before);

    let text = output.parts.first().and_then(Part::as_text).expect("text");
    // The message says how to resolve it, not only that it is unresolved:
    // widening the block is impossible for two identical lines, and the
    // occurrence is one number.
    assert!(text.contains("matches 2 time(s)"), "{text}");
    assert!(
        text.contains("occurrence"),
        "the answer is in the message: {text}"
    );
    assert!(text.contains("occurrence"), "{text}");
    assert!(
        text.contains("    3 |") && text.contains("   13 |"),
        "{text}"
    );
}

#[tokio::test]
async fn an_ambiguous_search_includes_context_to_distinguish_matches() {
    let content = concat!(
        "fn first() {\n",
        "    before_first();\n",
        "    paint(buf, theme);\n",
        "}\n",
        "fn second() {\n",
        "    before_second();\n",
        "    paint(buf, theme);\n",
        "}\n",
    );
    let (path, request) = seeded(
        "ambiguous-context",
        content,
        vec![("    paint(buf, theme);", "    paint(buf, new_theme);")],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    let text = describe_failure(&output);
    assert!(text.contains("before_first();"), "{text}");
    assert!(text.contains("before_second();"), "{text}");
    assert_eq!(read(&path), content);
}

#[tokio::test]
async fn same_line_occurrences_are_counted_separately() {
    let (path, request) = seeded("same-line", "bar bar\n", vec![("bar", "baz")]);
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "ambiguous");
    assert_eq!(structured["failures"][0]["occurrences"], 2);
    let text = describe_failure(&output);
    assert!(text.contains("matches 2 time(s)"), "{text}");
    assert!(
        text.contains("occurrence"),
        "the answer is in the message: {text}"
    );
    assert_eq!(read(&path), "bar bar\n");
}

#[tokio::test]
async fn overlapping_matches_are_two_places() {
    // `match_indices` would call this one place, and an edit that applies
    // where the block is not is worse than one that refuses.
    let (path, request) = seeded("overlap", "aaa\n", vec![("aa", "b")]);
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "ambiguous");
    assert_eq!(structured["failures"][0]["occurrences"], 2);
    assert_eq!(read(&path), "aaa\n");
}

#[tokio::test]
async fn more_places_than_the_cap_is_ambiguous_not_a_miss() {
    // Seventeen lines that all match up to whitespace: the block is not
    // unique, and a report of "no match, 100% similar" would be a lie.
    let mut content = String::new();
    for _ in 0..=MAX_ANCHORS {
        content.push_str("fn one() {\n  let a = 1;\n}\n\n");
    }
    let (path, request) = seeded(
        "anchors",
        &content,
        vec![("fn one() {\n    let a = 1;\n}", "fn two() {}")],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "ambiguous");
    let occurrences = structured["failures"][0]["occurrences"]
        .as_u64()
        .expect("occurrences");
    assert!(
        occurrences > MAX_ANCHORS as u64,
        "the count is the number of places, not the number scored: {occurrences}"
    );
    assert_eq!(read(&path), content);
}

#[tokio::test]
async fn an_ambiguous_failure_numbers_its_occurrences() {
    // Two identical lines a file apart render the same in any neighbourhood,
    // so a report that shows both without numbering them is a puzzle. The
    // numbers are the ones `occurrence` counts with, so the heading and the
    // field are the same answer said twice.
    let content = "let a = 1;\nlet b = 2;\nlet a = 1;\n";
    let (path, request) = seeded("numbered", content, vec![("let a = 1;", "let a = 3;")]);
    let output = run(&request).await;
    assert!(output.is_error);
    let text = describe_failure(&output);
    assert!(
        text.contains("occurrence 1 at lines"),
        "the first is numbered: {text}"
    );
    assert!(
        text.contains("occurrence 2 at lines"),
        "and so is the second: {text}"
    );
    // The numbers are what the answer uses, so the message says so.
    assert!(text.contains("set \"occurrence\""), "{text}");
    assert_eq!(read(&path), content);
}

#[tokio::test]
async fn a_unique_failure_is_not_numbered() {
    // One candidate is not a choice: numbering it would suggest there are
    // others, and the field it names has nothing to pick.
    let (path, request) = seeded(
        "not-numbered",
        SOURCE,
        vec![("pub port: u17,", "pub port: u32,")],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    let text = describe_failure(&output);
    assert!(
        !text.contains("occurrence 1"),
        "a single candidate is not a list: {text}"
    );
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn an_occurrence_picks_one_of_several_identical_places() {
    // The case the ambiguity failure hits most, and the answer to it. Two
    // lines two apart are identical in every neighbourhood a report could
    // show — copying twenty lines to disambiguate something the file already
    // numbers is work the request does not have to do. The number is the
    // whole of it.
    let content = "let a = 1;\nlet b = 2;\nlet a = 1;\n";
    let path = scratch("occurrence").join("main.rs");
    std::fs::write(&path, content).expect("seed");
    let request = EditRequest {
        path: path.clone(),
        edits: vec![EditSpec::new("let a = 1;", "let a = 3;").nth(2)],
    };
    let output = run(&request).await;
    assert!(!output.is_error, "the second one was found: {output:?}");
    assert_eq!(
        read(&path),
        "let a = 1;\nlet b = 2;\nlet a = 3;\n",
        "the second occurrence changed and the first did not"
    );

    // The first one, in the same file and the same block: the other way.
    let path = scratch("occurrence-first").join("main.rs");
    std::fs::write(&path, content).expect("seed");
    let request = EditRequest {
        path: path.clone(),
        edits: vec![EditSpec::new("let a = 1;", "let a = 3;").nth(1)],
    };
    let output = run(&request).await;
    assert!(!output.is_error, "{output:?}");
    assert_eq!(read(&path), "let a = 3;\nlet b = 2;\nlet a = 1;\n");
}

#[tokio::test]
async fn an_occurrence_the_file_does_not_have_is_refused_with_the_count() {
    // A number past the end is a mistake, and the useful part of saying so is
    // the count: "there are two" is what lets the next attempt be right.
    let content = "let a = 1;\nlet b = 2;\nlet a = 1;\n";
    let (path, request) = seeded(
        "occurrence-past",
        content,
        vec![("let a = 1;", "let a = 3;")],
    );
    let mut request = request;
    request.edits[0] = request.edits[0].clone().nth(3);
    // A failure to match is a reported outcome, not a rejected request: the
    // call answers, and the answer says what went wrong.
    let output = run(&request).await;
    assert!(output.is_error, "the third of two does not exist");
    let text: String = output
        .parts
        .iter()
        .filter_map(norte_core::Part::as_text)
        .collect();
    assert!(text.contains("occurrence 3"), "{text}");
    assert!(
        text.contains("matches 2 time(s)"),
        "and how many there are: {text}"
    );
    let structured = structured(&output);
    assert_eq!(structured["code"], "ambiguous");
    assert_eq!(structured["failures"][0]["reason"], "no_such_occurrence");
    assert_eq!(structured["failures"][0]["asked_occurrence"], 3);
    assert_eq!(read(&path), content, "nothing was written");
}

#[tokio::test]
async fn an_occurrence_of_zero_is_invalid_input() {
    // Counting starts at one, as the file numbers it: a zero is a request
    // that meant "the first" and said something else.
    let (path, mut request) = seeded(
        "occurrence-zero",
        SOURCE,
        vec![("pub port: u16,", "pub port: u32,")],
    );
    request.edits[0] = request.edits[0].clone().nth(0);
    let error = EditTool::new().call(request).await.expect_err("zero");
    assert!(
        matches!(&error, Error::InvalidInput(reason) if reason.contains("counted from 1")),
        "{error}"
    );
    assert_eq!(read(&path), SOURCE, "nothing was written");
}

#[tokio::test]
async fn an_occurrence_on_a_unique_block_still_applies() {
    // It is not only for the ambiguous case: a request that names the first
    // of one is not wrong, and refusing it would make the number a trap.
    let (path, mut request) = seeded(
        "occurrence-first-of-one",
        SOURCE,
        vec![("pub port: u16,", "pub port: u32,")],
    );
    request.edits[0] = request.edits[0].clone().nth(1);
    let output = run(&request).await;
    assert!(!output.is_error, "{output:?}");
    assert!(read(&path).contains("pub port: u32,"));
}

#[tokio::test]
async fn an_ambiguous_failure_offers_the_occurrence() {
    // The advice used to be to widen the block, and only that. For two
    // identical lines it is advice that cannot be taken: no neighbourhood
    // tells them apart. The message says what can be done.
    let content = "let a = 1;\nlet b = 2;\nlet a = 1;\n";
    let (path, request) = seeded(
        "ambiguous-advice",
        content,
        vec![("let a = 1;", "let a = 3;")],
    );
    let output = run(&request).await;
    assert!(output.is_error, "an ambiguous block is refused");
    let structured = structured(&output);
    assert_eq!(structured["code"], "ambiguous");
    assert_eq!(structured["failures"][0]["occurrences"], 2);
    let text = output
        .parts
        .iter()
        .filter_map(norte_core::Part::as_text)
        .collect::<String>();
    assert!(
        text.contains("occurrence"),
        "the failure says how to pick one: {text}"
    );
    assert_eq!(read(&path), content);
}
