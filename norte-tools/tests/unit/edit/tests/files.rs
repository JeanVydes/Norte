//! One behaviour of the edit executor, with the cases that pin it.

use super::super::*;
use super::shared::*;

#[tokio::test]
async fn an_identical_old_and_new_is_a_reported_failure() {
    let (path, request) = seeded("noop", SOURCE, vec![("pub port: u16,", "pub port: u16,")]);
    let modified = std::fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .expect("modified");
    let output = run(&request).await;
    assert!(output.is_error, "a no-op is a failure");
    let structured = structured(&output);
    assert_eq!(structured["failures"][0]["edit"], 0);
    assert_eq!(read(&path), SOURCE);
    let after = std::fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .expect("modified");
    assert_eq!(modified, after, "the file was not rewritten");
}

#[tokio::test]
async fn a_replace_that_only_differs_in_line_endings_changes_nothing() {
    // search and replace differ as strings, but the replacement takes the
    // file's CRLF and lands as the very text it replaces.
    let content = "one\r\ntwo\r\nthree\r\n";
    let (path, request) = seeded("noop-crlf", content, vec![("two\r\nthree", "two\nthree")]);
    let output = run(&request).await;
    assert!(output.is_error, "a no-op is a failure");
    let structured = structured(&output);
    assert_eq!(structured["code"], "unchanged");
    assert_eq!(structured["written"], false);
    assert_eq!(structured["failures"][0]["reason"], "unchanged");
    assert_eq!(structured["failures"][0]["edit"], 0);
    assert_eq!(structured["failures"][0]["candidates"][0]["start_line"], 1);
    let text = output.parts.first().and_then(Part::as_text).expect("text");
    assert!(text.contains("would change nothing"), "{text}");
    assert!(!text.contains("applied"), "{text}");
    assert_eq!(read(&path), content);
}

#[tokio::test]
async fn a_whitespace_match_whose_replace_is_already_there_changes_nothing() {
    let content = "fn main() {\n    let  x = 1;\n}\n";
    let (path, request) = seeded(
        "noop-whitespace",
        content,
        vec![("    let x = 1;", "    let  x = 1;")],
    );
    let output = run(&request).await;
    assert!(output.is_error, "a no-op is a failure");
    let structured = structured(&output);
    assert_eq!(structured["code"], "unchanged");
    assert_eq!(structured["failures"][0]["reason"], "unchanged");
    assert_eq!(structured["failures"][0]["confidence"], 1.0);
    assert_eq!(read(&path), content);
}

#[tokio::test]
async fn the_digest_of_the_version_an_edit_replaced_is_reported() {
    let (path, request) = seeded("before", SOURCE, vec![("pub port: u16,", "pub port: u32,")]);
    let digest = Digest::of(SOURCE.as_bytes());
    let output = run(&request).await;
    let structured = structured(&output);
    let before = structured["before_digest"].as_str().expect("before_digest");
    let after = structured["content_digest"]
        .as_str()
        .expect("content_digest");
    assert_eq!(before, digest.to_string());
    assert_ne!(before, after);
    assert_ne!(read(&path), SOURCE);
}

#[tokio::test]
async fn a_change_between_the_read_and_the_write_is_refused() {
    let directory = scratch("conflict");
    let path = directory.join("main.rs");
    std::fs::write(&path, "one\n").expect("seed");
    let digest = Digest::of(b"one\n");
    std::fs::write(&path, "another writer was here\n").expect("write");
    let error = ensure_unchanged(&LocalFileSystem, &path, &digest, 1024)
        .await
        .expect_err("a changed file");
    assert!(
        error.to_string().contains("changed while the edit"),
        "{error}"
    );
    assert_eq!(read(&path), "another writer was here\n");
}

#[cfg(unix)]
#[tokio::test]
async fn an_edit_through_a_symlink_keeps_the_link_and_changes_its_target() {
    let directory = scratch("symlink");
    let target = directory.join("real.rs");
    std::fs::write(&target, SOURCE).expect("seed");
    let link = directory.join("link.rs");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    let request = EditRequest {
        path: link.clone(),
        edits: vec![EditSpec {
            old: "pub port: u16,".to_owned(),
            new: "pub port: u32,".to_owned(),
            occurrence: None,
        }],
    };
    let output = run(&request).await;
    assert!(!output.is_error);
    assert_eq!(read(&target), SOURCE.replace("u16", "u32"));
    assert!(
        std::fs::symlink_metadata(&link)
            .expect("metadata")
            .file_type()
            .is_symlink(),
        "the link is still a link"
    );
}
