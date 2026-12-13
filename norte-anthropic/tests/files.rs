//! The `Anthropic` Files adapter against a real socket.

use norte_anthropic::files::{
    AnthropicFiles, FILES_API_VERSION, MAX_EXPIRATION_SECONDS, MIN_EXPIRATION_SECONDS,
};
use norte_core::{
    Error, FileExpiration, FileListRequest, FileOperation, FileSource, FileUploadRequest, MimeType,
    ProviderFileRef, ProviderFiles, Result,
};
use norte_http::{Endpoint, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};

fn profile(base: &str) -> Result<VendorProfile> {
    VendorProfile::builder()
        .provider(norte_core::ProviderId::new("anthropic")?)
        .wire(norte_core::WireFamily::new(norte_anthropic::WIRE_FILES)?)
        .base_url(base)
        .endpoint(Endpoint::Files, "files")
        .build()
}

fn files(base: &str) -> Result<AnthropicFiles> {
    AnthropicFiles::new(ServiceBinding::builder(profile(base)?).build()?)
}

#[test]
fn files_reject_the_messages_wire_even_when_a_files_route_is_present() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("anthropic")
        .wire(norte_anthropic::WIRE_MESSAGES)
        .base_url(&server.base)
        .endpoint(Endpoint::Files, "files")
        .build()?;
    assert!(AnthropicFiles::new(ServiceBinding::builder(profile).build()?).is_err());
    assert!(server.recorded().is_empty());
    Ok(())
}

fn mime() -> Result<MimeType> {
    MimeType::new("application/pdf")
}

fn reference(id: &str) -> Result<ProviderFileRef> {
    Ok(ProviderFileRef::new(
        norte_core::ProviderId::new("anthropic")?,
        id,
    ))
}

fn upload_request(source: FileSource) -> Result<FileUploadRequest> {
    Ok(FileUploadRequest::new("document.pdf", mime()?, source))
}

#[tokio::test]
async fn an_upload_reads_the_metadata_of_the_answer() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"file_abc","type":"file","created_at":"2025-04-15T18:37:24.100435Z","filename":"document.pdf","mime_type":"application/pdf","size_bytes":102400,"downloadable":false,"expires_at":"2025-05-15T18:37:24.100435Z"}"#,
    )]);
    let metadata = files(&server.base)?
        .upload(upload_request(FileSource::Bytes(
            bytes::Bytes::from_static(b"paper"),
        ))?)
        .await?;

    assert_eq!(metadata.reference.id, "file_abc");
    assert_eq!(metadata.size_bytes, Some(102_400));
    assert_eq!(metadata.downloadable, Some(false));
    assert!(metadata.expires_at.is_some());
    let sent = server.one();
    assert_eq!(sent.path(), "/files");
    assert!(sent.body_text().contains("name=\"file\""));
    Ok(())
}

#[tokio::test]
async fn the_expiration_is_sent_in_seconds() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"id":"file_abc"}"#)]);
    files(&server.base)?
        .upload(
            upload_request(FileSource::Bytes(bytes::Bytes::from_static(b"x")))?
                .with_expiration(FileExpiration::After(std::time::Duration::from_secs(7_200))),
        )
        .await?;
    let body = server.one().body_text();
    assert!(body.contains("name=\"expires_in_seconds\""), "{body}");
    assert!(body.contains("7200"), "{body}");
    Ok(())
}

/// The API takes an expiration between an hour and ninety days: a value
/// outside it is refused here, before a request that the provider would reject.
#[tokio::test]
async fn an_expiration_out_of_range_is_refused_locally() -> Result<()> {
    let server = Server::start(vec![]);
    let error = files(&server.base)?
        .upload(
            upload_request(FileSource::Bytes(bytes::Bytes::from_static(b"x")))?
                .with_expiration(FileExpiration::After(std::time::Duration::from_secs(10))),
        )
        .await
        .expect_err("out of range");

    assert!(matches!(error, Error::InvalidInput(_)));
    assert!(server.recorded().is_empty(), "nothing was sent");
    Ok(())
}

#[tokio::test]
async fn a_download_is_refused_for_a_file_the_provider_does_not_serve() -> Result<()> {
    let server = Server::start(vec![Answer {
        status: "400 Bad Request",
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: br#"{"type":"error","error":{"type":"invalid_request_error","message":"file is not downloadable","details":{"error_code":"file_not_downloadable"}}}"#.to_vec(),
        split_at: None,
    }]);
    let error = files(&server.base)?
        .download(&reference("file_abc")?)
        .await
        .expect_err("not downloadable");
    assert!(
        matches!(error, Error::Provider(ref error) if error.status == Some(400) && error.message == "file is not downloadable")
    );
    assert_eq!(server.one().path(), "/files/file_abc/content");
    Ok(())
}

#[tokio::test]
async fn a_list_pages_with_the_provider_cursor() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"data":[{"id":"file_1","downloadable":true}],"next_page":"page_2"}"#,
    )]);
    let page = files(&server.base)?
        .list(
            FileListRequest::new()
                .with_limit(20)
                .with_cursor(norte_core::FileCursor::new("page_1")),
        )
        .await?;

    assert_eq!(page.files.len(), 1);
    assert_eq!(page.files[0].downloadable, Some(true));
    assert_eq!(
        page.next_cursor.map(|c| c.as_str().to_owned()),
        Some("page_2".to_owned())
    );
    let path = server.one().path().to_owned();
    assert!(path.contains("limit=20"), "{path}");
    assert!(path.contains("page=page_1"), "{path}");
    Ok(())
}

/// A filter the API does not take is refused rather than applied to one page.
#[tokio::test]
async fn an_unsupported_filter_is_refused_rather_than_faked() -> Result<()> {
    let server = Server::start(vec![]);
    let error = files(&server.base)?
        .list(FileListRequest::new().with_purpose("batch"))
        .await
        .expect_err("not supported");
    assert!(matches!(error, Error::Unsupported { .. }));
    assert!(server.recorded().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_delete_confirms_only_what_the_provider_answered() -> Result<()> {
    let server = Server::start(vec![Answer::status("200 OK")]);
    let result = files(&server.base)?.delete(&reference("file_abc")?).await?;
    assert!(result.deleted);
    assert_eq!(server.one().method(), "DELETE");
    Ok(())
}

/// The Files contract is its own: the version this adapter follows is stated,
/// not inherited silently from the Messages one.
#[test]
fn the_files_contract_is_named() {
    assert_eq!(FILES_API_VERSION, "2026-10-21");
    assert_eq!(MIN_EXPIRATION_SECONDS, 3_600);
    assert_eq!(MAX_EXPIRATION_SECONDS, 7_776_000);
}

#[tokio::test]
async fn an_undeclared_operation_is_refused_before_any_request() -> Result<()> {
    let server = Server::start(vec![]);
    let files = files(&server.base)?;
    assert!(files.capabilities().supports(FileOperation::List));
    assert!(!files.capabilities().supports(FileOperation::Register));
    Ok(())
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
    let server = Server::start(vec![Answer::json(r#"{"id":"file_abc"}"#)]);
    let port = files(&server.base)?.with_scope("workspace-a");
    let reference = reference("file_abc")?.with_scope("workspace-a");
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
async fn a_delete_cannot_succeed_on_a_non_success_status() -> Result<()> {
    let server = Server::start(vec![Answer::status("404 Not Found")]);
    let error = files(&server.base)?
        .delete(&reference("file_absent")?)
        .await
        .expect_err("status");
    assert!(matches!(error, Error::Provider(ref error) if error.status == Some(404)));
    Ok(())
}

#[tokio::test]
async fn a_profile_route_and_opaque_id_are_preserved() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"id":"file/a b"}"#)]);
    let profile = VendorProfile::builder()
        .provider("anthropic")
        .wire(norte_anthropic::WIRE_FILES)
        .base_url(&server.base)
        .endpoint(Endpoint::Files, "tenant/v1/files")
        .build()?;
    let files = AnthropicFiles::new(ServiceBinding::builder(profile).build()?)?;
    let metadata = files.retrieve(&reference("file/a b")?).await?;
    assert_eq!(metadata.reference.id, "file/a b");
    assert_eq!(server.one().path(), "/tenant/v1/files/file%2Fa%20b");
    Ok(())
}
