//! The `OpenAI` Files and Uploads adapters against a real socket.

use norte_core::{
    ChecksumAlgorithm, Error, FileChecksum, FileCursor, FileExpiration, FileListRequest,
    FileMetadata, FileOperation, FileSource, FileState, FileUploadRequest, MimeType, PartReader,
    ProviderFileRef, ProviderFiles, Result,
};
use norte_http::{HttpClient, VendorProfile};
use norte_openai::files::{OpenAiFiles, OpenAiUploads};
use norte_testing::files_server::{Answer, Server};
use std::sync::Arc;

fn profile(base: &str) -> Result<VendorProfile> {
    VendorProfile::new(
        norte_core::ProviderId::new("openai")?,
        norte_core::WireFamily::new("openai.chat")?,
        base,
    )
}

fn files(base: &str) -> Result<OpenAiFiles> {
    Ok(OpenAiFiles::new(
        profile(base)?,
        Arc::new(HttpClient::new()?),
    ))
}

fn mime() -> Result<MimeType> {
    MimeType::new("application/pdf")
}

fn reference(id: &str) -> Result<ProviderFileRef> {
    Ok(ProviderFileRef::new(
        norte_core::ProviderId::new("openai")?,
        id,
    ))
}

fn upload_request(source: FileSource) -> Result<FileUploadRequest> {
    Ok(FileUploadRequest::new("report.pdf", mime()?, source))
}

#[tokio::test]
async fn an_upload_sends_the_purpose_of_this_request() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"file-abc","bytes":3,"filename":"report.pdf","purpose":"batch"}"#,
    )]);
    let metadata = files(&server.base)?
        .upload(
            upload_request(FileSource::Bytes(bytes::Bytes::from_static(b"abc")))?
                .with_purpose("batch"),
        )
        .await?;

    assert_eq!(metadata.reference.id, "file-abc");
    assert_eq!(metadata.purpose.as_deref(), Some("batch"));
    let sent = server.one();
    assert_eq!(sent.method(), "POST");
    assert_eq!(sent.path(), "/files");
    let body = sent.body_text();
    assert!(body.contains("name=\"purpose\""), "{body}");
    assert!(body.contains("batch"), "{body}");
    assert!(body.contains("filename=\"report.pdf\""), "{body}");
    Ok(())
}

#[tokio::test]
async fn the_expiration_is_sent_as_the_bracketed_form_field() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"file-abc","purpose":"user_data"}"#,
    )]);
    files(&server.base)?
        .upload(
            upload_request(FileSource::Bytes(bytes::Bytes::from_static(b"abc")))?
                .with_expiration(FileExpiration::After(std::time::Duration::from_secs(3_600))),
        )
        .await?;

    let body = server.one().body_text();
    assert!(body.contains("name=\"expires_after[anchor]\""), "{body}");
    assert!(body.contains("created_at"), "{body}");
    assert!(body.contains("name=\"expires_after[seconds]\""), "{body}");
    assert!(body.contains("3600"), "{body}");
    Ok(())
}

#[tokio::test]
async fn an_upload_without_a_purpose_uses_the_default() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"id":"file-abc"}"#)]);
    files(&server.base)?
        .upload(upload_request(FileSource::Bytes(
            bytes::Bytes::from_static(b"abc"),
        ))?)
        .await?;
    assert!(server.one().body_text().contains("user_data"));
    Ok(())
}

#[tokio::test]
async fn a_download_keeps_the_head_of_the_response() -> Result<()> {
    let server =
        Server::start(vec![Answer::bytes(b"content").with_header(
            "content-disposition",
            "attachment; filename=\"report.pdf\"",
        )]);
    let download = files(&server.base)?
        .download(&reference("file-abc")?)
        .await?;

    assert_eq!(download.content_length, Some(7));
    assert_eq!(
        download.headers.get("content-disposition"),
        Some("attachment; filename=\"report.pdf\"")
    );
    let bytes = download.collect_with_limit(64).await?;
    assert_eq!(bytes, b"content");
    assert_eq!(server.one().path(), "/files/file-abc/content");
    Ok(())
}

#[tokio::test]
async fn a_retrieve_reads_the_metadata_of_the_answer() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"file-abc","bytes":120000,"created_at":1677610602,"expires_at":1680202602,"filename":"mydata.jsonl","purpose":"fine-tune","status":"processed"}"#,
    )]);
    let metadata = files(&server.base)?
        .retrieve(&reference("file-abc")?)
        .await?;

    assert_eq!(metadata.size_bytes, Some(120_000));
    assert_eq!(metadata.state, Some(FileState::Ready));
    assert!(metadata.expires_at.is_some());
    assert_eq!(server.one().path(), "/files/file-abc");
    Ok(())
}

#[tokio::test]
async fn a_list_keeps_the_cursor_opaque_and_sends_the_filters() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"data":[{"id":"file-1"},{"id":"file-2"}],"next_cursor":"cursor-2"}"#,
    )]);
    let page = files(&server.base)?
        .list(
            FileListRequest::new()
                .with_limit(2)
                .with_purpose("batch")
                .with_cursor(FileCursor::new("cursor-1")),
        )
        .await?;

    assert_eq!(page.files.len(), 2);
    assert_eq!(
        page.next_cursor.map(|c| c.as_str().to_owned()),
        Some("cursor-2".to_owned())
    );
    let path = server.one().path().to_owned();
    assert!(path.contains("limit=2"), "{path}");
    assert!(path.contains("purpose=batch"), "{path}");
    assert!(path.contains("after=cursor-1"), "{path}");
    Ok(())
}

#[tokio::test]
async fn a_delete_reports_what_the_provider_confirmed() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"file-abc","object":"file","deleted":true}"#,
    )]);
    let reference = reference("file-abc")?;
    let result = files(&server.base)?.delete(&reference).await?;

    assert!(result.deleted);
    assert_eq!(result.reference, reference);
    assert_eq!(server.one().method(), "DELETE");
    Ok(())
}

/// The adapter declares only what it implements: asking for the rest is a
/// typed refusal, not a request that reaches the provider.
#[tokio::test]
async fn an_undeclared_operation_is_refused_before_any_request() -> Result<()> {
    let server = Server::start(vec![]);
    let files = files(&server.base)?;
    assert!(files.capabilities().supports(FileOperation::Upload));
    assert!(!files.capabilities().supports(FileOperation::Register));

    let error = files
        .capabilities()
        .check(FileOperation::Register, &files.profile().provider)
        .expect_err("not declared");
    assert!(matches!(error, Error::Unsupported { .. }));
    assert!(server.recorded().is_empty());
    Ok(())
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
    let uploads = OpenAiUploads::new(profile(&server.base)?, Arc::new(HttpClient::new()?));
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
    let recorded = server.recorded();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].path(), "/uploads");
    assert_eq!(recorded[1].path(), "/uploads/upload_abc/parts");
    assert_eq!(recorded[2].path(), "/uploads/upload_abc/complete");
    assert!(recorded[2].body_text().contains("part_1"));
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
    let uploads = OpenAiUploads::new(profile(&server.base)?, Arc::new(HttpClient::new()?));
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

#[test]
fn a_reference_keeps_its_scope_apart_from_its_id() -> Result<()> {
    let reference = reference("file-abc")?.with_scope("project-a");
    assert_eq!(reference.scope.as_deref(), Some("project-a"));
    assert_eq!(reference.id, "file-abc");
    Ok(())
}

#[test]
fn a_provider_checksum_keeps_its_algorithm() {
    let md5 = FileChecksum {
        algorithm: ChecksumAlgorithm::Md5,
        value: "abc".to_owned(),
    };
    assert_eq!(norte_core::reported_digest(Some(&md5)), None);
    let sha = FileChecksum {
        algorithm: ChecksumAlgorithm::Sha256,
        value: "def".to_owned(),
    };
    assert_eq!(norte_core::reported_digest(Some(&sha)), Some("def"));
}

#[test]
fn metadata_of_a_file_without_a_fallback_blob_is_still_valid() {
    let metadata = FileMetadata::new(ProviderFileRef {
        provider: norte_core::ProviderId::new("openai").expect("provider"),
        id: "file-abc".to_owned(),
        scope: None,
    });
    assert_eq!(metadata.size_bytes, None);
    assert_eq!(metadata.downloadable, None);
}
