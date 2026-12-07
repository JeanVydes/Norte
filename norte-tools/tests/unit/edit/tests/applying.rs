//! One behaviour of the edit executor, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn an_exact_block_is_replaced() {
    let (path, request) = seeded(
        "exact",
        SOURCE,
        vec![(
            "pub struct Config {\n    pub port: u16,\n}",
            "pub struct Config {\n    pub port: u16,\n    pub host: String,\n}",
        )],
    );
    let output = run(&request).await;
    assert!(!output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "applied");
    assert_eq!(structured["written"], true);
    assert_eq!(structured["matches"][0]["kind"], "exact");
    assert_eq!(structured["matches"][0]["start_line"], 3);
    assert_eq!(structured["matches"][0]["end_line"], 5);
    assert_eq!(structured["matches"][0]["confidence"], 1.0);
    assert_eq!(
        read(&path),
        SOURCE.replace(
            "    pub port: u16,\n}",
            "    pub port: u16,\n    pub host: String,\n}"
        )
    );
}

#[tokio::test]
async fn a_block_that_only_differs_in_indentation_still_applies() {
    let (path, request) = seeded(
        "whitespace",
        SOURCE,
        vec![(
            "pub struct Config {\npub port: u16,\n}",
            "pub struct Config {\n    pub port: u16,\n    pub host: String,\n}",
        )],
    );
    let output = run(&request).await;
    assert!(
        !output.is_error,
        "indentation alone must not defeat an edit"
    );
    let structured = structured(&output);
    assert_eq!(structured["matches"][0]["kind"], "whitespace");
    assert_eq!(structured["matches"][0]["confidence"], 1.0);
    assert_eq!(structured["matches"][0]["start_line"], 3);
    assert_eq!(
        read(&path),
        SOURCE.replace(
            "    pub port: u16,\n}",
            "    pub port: u16,\n    pub host: String,\n}"
        )
    );
}

#[tokio::test]
async fn a_block_that_differs_in_content_is_refused_by_default() {
    // The default tolerance is whitespace, which is what the tool tells the
    // model: `u16;` where the file has `u16,` is a block the model got
    // wrong, and applying it would write a file neither of them asked for.
    let (path, request) = seeded(
        "strict",
        SOURCE,
        vec![(
            "pub struct Config {\n    pub port: u16;\n}",
            "pub struct Config {\n    pub port: u32;\n}",
        )],
    );
    let output = run(&request).await;
    assert!(output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["code"], "no_match");
    let confidence = structured["failures"][0]["confidence"]
        .as_f64()
        .expect("confidence");
    assert!(
        (0.95..1.0).contains(&confidence),
        "the block is close, and still refused, got {confidence}"
    );
    assert_eq!(read(&path), SOURCE);
}

#[tokio::test]
async fn a_host_may_allow_a_block_that_is_close_in_content() {
    let limits = EditLimits {
        fuzzy_threshold: Some(0.95),
        ..EditLimits::default()
    };
    let (path, request) = seeded(
        "fuzzy",
        SOURCE,
        vec![(
            "pub struct Config {\n    pub port: u16;\n}",
            "pub struct Config {\n    pub port: u32,\n}",
        )],
    );
    let output = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect("edit");
    assert!(!output.is_error);
    let structured = structured(&output);
    assert_eq!(structured["matches"][0]["kind"], "fuzzy");
    let confidence = structured["matches"][0]["confidence"]
        .as_f64()
        .expect("confidence");
    assert!(
        (0.95..1.0).contains(&confidence),
        "a one-character difference is above the threshold, got {confidence}"
    );
    assert_eq!(
        read(&path),
        SOURCE.replace("pub port: u16,", "pub port: u32,")
    );
}

#[tokio::test]
async fn deleting_a_block_removes_its_lines() {
    let (path, request) = seeded(
        "delete",
        SOURCE,
        vec![("    println!(\"{config:?}\");\n", "")],
    );
    let output = run(&request).await;
    assert!(!output.is_error);
    assert!(!read(&path).contains("println"));
    assert!(
        read(&path).ends_with("};\n}\n"),
        "the following lines stay whole: {:?}",
        read(&path)
    );
}

#[tokio::test]
async fn replacing_a_whole_file_with_nothing_leaves_it_empty() {
    let (path, request) = seeded("empty", "only line\n", vec![("only line\n", "")]);
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(read(&path), "");
    assert_eq!(structured(&output)["total_lines"], 0);
}

#[tokio::test]
async fn a_file_without_a_trailing_newline_keeps_it() {
    let (path, request) = seeded("noeol", "abc", vec![("abc", "xyz")]);
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(read(&path), "xyz", "no terminator is invented");
}

#[tokio::test]
async fn a_crlf_file_stays_crlf() {
    let (path, request) = seeded(
        "crlf",
        "one\r\ntwo\r\nthree\r\n",
        vec![("two\nthree", "two\nTWO")],
    );
    let output = run(&request).await;
    assert!(!output.is_error);
    let written = read(&path);
    assert_eq!(written, "one\r\ntwo\r\nTWO\r\n");
    assert!(
        !written.replace("\r\n", "").contains('\n'),
        "no bare LF was left behind"
    );
    assert_eq!(structured(&output)["matches"][0]["kind"], "whitespace");
}

#[tokio::test]
async fn a_multibyte_block_is_compared_by_characters() {
    let content = "let saludo = \"añáé\";\nlet otro = 1;\n";
    let (path, request) = seeded(
        "multibyte",
        content,
        vec![(
            "let saludo = \"añáé\";\nlet otro = 2;",
            "let saludo = \"adiós\";\nlet otro = 2;",
        )],
    );
    let limits = EditLimits {
        fuzzy_threshold: Some(0.95),
        ..EditLimits::default()
    };
    let output = EditTool::new()
        .with_limits(limits)
        .call(request)
        .await
        .expect("edit");
    assert!(
        !output.is_error,
        "multibyte text must not break the fallback"
    );
    assert_eq!(read(&path), "let saludo = \"adiós\";\nlet otro = 2;\n");
    assert_eq!(structured(&output)["matches"][0]["kind"], "fuzzy");
}

#[tokio::test]
async fn a_block_that_matches_up_to_whitespace_lands_in_the_file_indentation() {
    // The block is written in four-space steps and the file indents with
    // tabs: the replacement moves onto the file's indentation level by
    // level, and the lines around it are left alone (FR-TOOL-EDIT-3).
    let content = "impl Config {\n\tfn port(&self) -> u16 {\n\t\tself.port\n\t}\n}\n";
    let (path, request) = seeded(
        "style",
        content,
        vec![(
            "    fn port(&self) -> u16 {\n        self.port\n    }",
            "    fn port(&self) -> u32 {\n        self.port as u32\n    }",
        )],
    );
    let output = run(&request).await;
    assert!(!output.is_error, "{}", describe_failure(&output));
    assert_eq!(
        read(&path),
        "impl Config {\n\tfn port(&self) -> u32 {\n\t\tself.port as u32\n\t}\n}\n"
    );
    assert_eq!(structured(&output)["matches"][0]["kind"], "whitespace");
}

#[tokio::test]
async fn a_search_that_ends_in_a_newline_is_replaced_literally() {
    // The exact path replaces bytes: a block that carries the terminator
    // takes it with it, and the model asked for exactly that.
    let (path, request) = seeded("literal", "alpha\nbeta\n", vec![("alpha\n", "one")]);
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(read(&path), "onebeta\n");
}

#[tokio::test]
async fn a_replaced_block_keeps_the_terminator_the_following_line_needs() {
    // The line-based path puts back the terminator the replaced lines ended
    // with, so the line after them stays whole (FR-TOOL-FILE-2).
    let content = "fn a() {\n    x\n}\nfn b() {}\n";
    let (path, request) = seeded(
        "terminated",
        content,
        vec![("fn a() {\nx\n}", "fn a() {\ny\n}")],
    );
    let output = run(&request).await;
    assert!(!output.is_error, "{}", describe_failure(&output));
    assert_eq!(read(&path), "fn a() {\ny\n}\nfn b() {}\n");
}

#[tokio::test]
async fn only_the_edited_line_takes_its_own_terminator() {
    // One stray CRLF does not spread: the replacement takes the terminator
    // of the line it lands on (FR-TOOL-FILE-2).
    let content = "alpha\r\nbeta\ngamma\n";
    let (path, request) = seeded("mixed", content, vec![("beta", "delta")]);
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(
        read(&path),
        "alpha\r\nbeta\ngamma\n".replace("beta", "delta")
    );
}
