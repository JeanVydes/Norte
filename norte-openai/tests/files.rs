//! The `OpenAI` Files and Uploads adapters against a real socket.

use norte_core::{
    ChecksumAlgorithm, Error, FileChecksum, FileCursor, FileExpiration, FileListRequest,
    FileMetadata, FileOperation, FileSource, FileState, FileUploadRequest, MimeType,
    ProviderFileRef, ProviderFiles, Result,
};
use norte_http::{Endpoint, ServiceBinding, VendorProfile};
use norte_openai::files::OpenAiFiles;
use norte_testing::files_server::{Answer, Server};

fn profile(base: &str) -> Result<VendorProfile> {
    VendorProfile::builder()
        .provider("openai")
        .wire(norte_openai::WIRE_FILES)
        .base_url(base)
        .endpoint(Endpoint::Files, "files")
        .build()
}

fn files(base: &str) -> Result<OpenAiFiles> {
    OpenAiFiles::new(ServiceBinding::builder(profile(base)?).build()?)
}

#[test]
fn files_reject_a_chat_wire_even_when_a_files_route_is_present() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(norte_openai::WIRE_CHAT)
        .base_url(&server.base)
        .endpoint(Endpoint::Files, "files")
        .build()?;
    assert!(OpenAiFiles::new(ServiceBinding::builder(profile).build()?).is_err());
    assert!(server.recorded().is_empty());
    Ok(())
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
        r#"{"data":[{"id":"file-1"},{"id":"file-2"}],"last_id":"file-2","has_more":true}"#,
    )]);
    let page = files(&server.base)?
        .list(
            FileListRequest::new()
                .with_limit(2)
                .with_purpose("batch")
                .with_cursor(FileCursor::new("page+x/1==")),
        )
        .await?;

    assert_eq!(page.files.len(), 2);
    assert_eq!(
        page.next_cursor.map(|c| c.as_str().to_owned()),
        Some("file-2".to_owned())
    );
    let path = server.one().path().to_owned();
    assert!(path.contains("limit=2"), "{path}");
    assert!(path.contains("purpose=batch"), "{path}");
    assert!(path.contains("after=page%2Bx%2F1%3D%3D"), "{path}");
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
        .check(
            FileOperation::Register,
            files.service().profile().provider(),
        )
        .expect_err("not declared");
    assert!(matches!(error, Error::Unsupported { .. }));
    assert!(server.recorded().is_empty());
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
        inference_uri: None,
    });
    assert_eq!(metadata.size_bytes, None);
    assert_eq!(metadata.downloadable, None);
}

#[tokio::test]
async fn a_malformed_list_entry_is_not_silently_dropped() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"data":[{}]}"#)]);
    assert!(matches!(
        files(&server.base)?.list(FileListRequest::new()).await,
        Err(norte_core::Error::Codec(_))
    ));
    Ok(())
}

#[tokio::test]
async fn a_configured_file_scope_is_retained_and_checked_before_io() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"id":"file-abc"}"#)]);
    let port = files(&server.base)?.with_scope("workspace-a");
    let reference = reference("file-abc")?.with_scope("workspace-a");
    let metadata = port.retrieve(&reference).await?;
    assert_eq!(metadata.reference.scope.as_deref(), Some("workspace-a"));
    assert!(matches!(
        port.delete(&reference.with_scope("workspace-b")).await,
        Err(norte_core::Error::ProviderFileUnavailable { .. })
    ));
    assert_eq!(server.recorded().len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_profile_route_and_opaque_id_are_preserved() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"id":"file/a b"}"#)]);
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(norte_openai::WIRE_FILES)
        .base_url(&server.base)
        .endpoint(Endpoint::Files, "tenant/v3/files")
        .build()?;
    let files = OpenAiFiles::new(ServiceBinding::builder(profile).build()?)?;
    let metadata = files.retrieve(&reference("file/a b")?).await?;
    assert_eq!(metadata.reference.id, "file/a b");
    assert_eq!(server.one().path(), "/tenant/v3/files/file%2Fa%20b");
    Ok(())
}
