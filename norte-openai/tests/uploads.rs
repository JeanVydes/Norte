//! The `OpenAI` Uploads adapter against a real socket: a transfer in parts that
//! ends in one File.

use norte_core::{Error, FileSource, MimeType, PartReader, Result};
use norte_http::{Endpoint, ServiceBinding, VendorProfile};
use norte_openai::files::{OpenAiUploads, UploadSession};
use norte_testing::files_server::{Answer, Server};

fn profile(base: &str) -> Result<norte_http::VendorProfile> {
    norte_http::VendorProfile::builder()
        .provider("openai")
        .wire(norte_openai::WIRE_FILES)
        .base_url(base)
        .endpoint(Endpoint::Files, "files")
        .endpoint(Endpoint::Uploads, "uploads")
        .build()
}

fn mime() -> Result<MimeType> {
    MimeType::new("application/pdf")
}

fn uploads(base: &str) -> Result<OpenAiUploads> {
    OpenAiUploads::new(ServiceBinding::builder(profile(base)?).build()?)
}
/// A transfer's id is not a file id: the session is its own resource, and only
/// completing it produces a file reference.
#[tokio::test]
async fn an_upload_session_is_not_a_file() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(r#"{"id":"upload_abc","status":"pending","bytes":4,"expires_at":1719127296}"#),
        Answer::json(r#"{"id":"part_1","object":"upload.part"}"#),
        Answer::json(
            r#"{"id":"upload_abc","status":"completed","file":{"id":"file-xyz","bytes":4,"filename":"a.jsonl","purpose":"batch"}}"#,
        ),
    ]);
    let uploads = uploads(&server.base)?;
    let session = uploads
        .create("a.jsonl", &MimeType::new("application/json")?, "batch", 4)
        .await?;
    assert_eq!(session.id, "upload_abc");
    let part = uploads.add_part(&session, b"data".to_vec()).await?;
    assert_eq!(part, "part_1");
    let file = uploads
        .complete(&session, std::slice::from_ref(&part))
        .await?;

    assert_eq!(file.reference.id, "file-xyz");
    assert_ne!(file.reference.id, session.id);
    assert_eq!(file.filename.as_deref(), Some("a.jsonl"));
    assert_eq!(file.purpose.as_deref(), Some("batch"));
    let recorded = server.recorded();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].path(), "/uploads");
    assert_eq!(recorded[1].path(), "/uploads/upload_abc/parts");
    assert_eq!(recorded[2].path(), "/uploads/upload_abc/complete");
    assert!(recorded[2].body_text().contains("part_1"));
    Ok(())
}

#[tokio::test]
async fn configured_upload_route_and_session_id_are_preserved_safely() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(r#"{"id":"upload/a b","bytes":4}"#),
        Answer::json(r#"{"id":"part_1"}"#),
    ]);
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(norte_openai::WIRE_FILES)
        .base_url(&server.base)
        .endpoint(Endpoint::Files, "tenant/v3/files")
        .endpoint(Endpoint::Uploads, "tenant/v3/uploads")
        .build()?;
    let uploads = OpenAiUploads::new(ServiceBinding::builder(profile).build()?)?;
    let session = uploads.create("a.bin", &mime()?, "user_data", 4).await?;
    uploads.add_part(&session, b"data".to_vec()).await?;
    let requests = server.recorded();
    assert_eq!(requests[0].path(), "/tenant/v3/uploads");
    assert_eq!(
        requests[1].path(),
        "/tenant/v3/uploads/upload%2Fa%20b/parts"
    );
    Ok(())
}

/// A completion that answers without a `file` is not read as one: the
/// upload's own id must never become a file reference.
#[tokio::test]
async fn a_completion_without_a_file_is_a_typed_error() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"upload_abc","status":"completed"}"#,
    )]);
    let uploads = uploads(&server.base)?;
    let session = UploadSession {
        id: "upload_abc".to_owned(),
        filename: "a.jsonl".to_owned(),
        bytes: 4,
        expires_at: None,
    };

    let error = uploads
        .complete(&session, &["part_1".to_owned()])
        .await
        .expect_err("no file in the answer");

    assert!(matches!(error, Error::Codec(_)), "{error}");
    Ok(())
}

/// A file larger than one part is sent in parts, and memory stays one part.
#[tokio::test]
async fn a_large_source_is_uploaded_in_bounded_parts() -> Result<()> {
    let mut answers = vec![Answer::json(r#"{"id":"upload_abc","bytes":10}"#)];
    for _ in 0..3 {
        answers.push(Answer::json(r#"{"id":"part"}"#));
    }
    let server = Server::start(answers);
    let uploads = uploads(&server.base)?;
    let source = FileSource::Bytes(bytes::Bytes::from_static(b"0123456789"));
    // Four bytes per part: three parts for ten bytes.
    let mut parts = PartReader::new(source, 4)?;
    let session = uploads.create("a.bin", &mime()?, "user_data", 10).await?;
    let mut ids = Vec::new();
    while let Some(part) = parts.next_part().await? {
        ids.push(uploads.add_part(&session, part).await?);
    }
    assert_eq!(ids.len(), 3);
    // One create and three parts: the test completes nothing, so the transfer
    // is left pending rather than cancelled behind the caller's back.
    let sent = server.recorded();
    assert_eq!(sent.len(), 4);
    // Each request carries only its own part of the file, in order, each
    // followed by the multipart boundary that closes it.
    let contents: Vec<String> = sent
        .iter()
        .skip(1)
        .map(|part| {
            let body = part.body_text();
            let payload = body.split("\r\n\r\n").nth(1).unwrap_or_default();
            payload
                .split("\r\n--")
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert_eq!(contents, vec!["0123", "4567", "89"]);
    Ok(())
}

#[tokio::test]
async fn a_sized_stream_can_complete_a_scoped_multipart_upload() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(r#"{"id":"upload_1"}"#),
        Answer::json(r#"{"id":"part_1"}"#),
        Answer::json(r#"{"id":"upload_1","file":{"id":"file_output"}}"#),
    ]);
    let uploads = uploads(&server.base)?.with_scope("workspace-a");
    let source = FileSource::stream_with_length(
        Box::pin(futures_util::stream::iter([
            Ok(bytes::Bytes::from_static(b"ab")),
            Ok(bytes::Bytes::from_static(b"cd")),
        ])),
        4,
    );
    let file = uploads
        .upload("a.bin", &mime()?, "user_data", source)
        .await?;
    assert_eq!(file.reference.id, "file_output");
    assert_eq!(file.reference.scope.as_deref(), Some("workspace-a"));
    assert_eq!(server.recorded().len(), 3);
    Ok(())
}
