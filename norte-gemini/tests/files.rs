//! The `Gemini` Files adapter against a real socket: the resumable upload, the
//! identity fields kept apart, and the paging.

use norte_core::{
    FileListRequest, FileOperation, FileSource, FileState, FileUploadRequest, MimeType,
    ProviderFileRef, ProviderFiles, Result,
};
use norte_http::{Endpoint, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};

use norte_gemini::files::GeminiFiles;

#[path = "files/wire.rs"]
mod wire;

fn profile(base: &str) -> Result<VendorProfile> {
    VendorProfile::builder()
        .provider("google")
        .wire(norte_gemini::WIRE_FILES)
        .base_url(format!("{base}/v1beta"))
        .endpoint(Endpoint::Files, "files")
        .endpoint(Endpoint::Uploads, "upload/v1beta/files")
        .build()
}

fn files(base: &str) -> Result<GeminiFiles> {
    GeminiFiles::new(ServiceBinding::builder(profile(base)?).build()?)
}

fn mime() -> Result<MimeType> {
    MimeType::new("audio/mpeg")
}

fn reference(id: &str) -> Result<ProviderFileRef> {
    Ok(ProviderFileRef::new(
        norte_core::ProviderId::new("google")?,
        id,
    ))
}

/// The upload answer, as the API writes it: the resource under `file`.
const UPLOAD_ANSWER: &str = r#"{"file":{"name":"files/abc","displayName":"clip.mp3","mimeType":"audio/mpeg","sizeBytes":"5","createTime":"2026-01-01T00:00:00Z","updateTime":"2026-01-01T00:00:00Z","expirationTime":"2026-01-03T00:00:00Z","sha256Hash":"abc123","uri":"https://example.test/v1beta/files/abc","downloadUri":"https://download.example/files/abc","state":"ACTIVE","source":"UPLOADED"}}"#;

#[tokio::test]
async fn an_upload_uses_the_resumable_protocol() -> Result<()> {
    // The session URL points back at the same scripted server, as the API's
    // does: the second request goes to the location it was handed.
    let server = Server::start(vec![
        Answer::status("200 OK").with_header("x-goog-upload-url", "PLACEHOLDER"),
        Answer::json(UPLOAD_ANSWER),
    ]);
    let session_url = format!("{}/session", server.base);
    server.rewrite_first(|answer| {
        for (name, value) in &mut answer.headers {
            if name == "x-goog-upload-url" {
                *value = session_url.clone();
            }
        }
    });
    let metadata = files(&server.base)?
        .upload(FileUploadRequest::new(
            "clip.mp3",
            mime()?,
            FileSource::stream_with_length(
                Box::pin(futures_util::stream::iter([
                    Ok(bytes::Bytes::from_static(b"cl")),
                    Ok(bytes::Bytes::from_static(b"ip!")),
                ])),
                5,
            ),
        ))
        .await?;

    assert_eq!(metadata.reference.id, "files/abc");
    assert_eq!(
        metadata.reference.inference_uri.as_deref(),
        Some("https://example.test/v1beta/files/abc")
    );
    assert_eq!(metadata.state, Some(FileState::Ready));
    assert_eq!(metadata.size_bytes, Some(5));
    let sent = server.recorded();
    assert_eq!(sent.len(), 2);
    let start = &sent[0];
    assert_eq!(start.method(), "POST");
    assert_eq!(start.path(), "/upload/v1beta/files");
    assert_eq!(start.header("x-goog-upload-protocol"), Some("resumable"));
    assert_eq!(start.header("x-goog-upload-command"), Some("start"));
    assert_eq!(
        start.header("x-goog-upload-header-content-length"),
        Some("5")
    );
    assert_eq!(
        start.header("x-goog-upload-header-content-type"),
        Some("audio/mpeg")
    );
    assert!(start.body_text().contains("clip.mp3"));
    let upload = &sent[1];
    assert_eq!(upload.path(), "/session");
    assert_eq!(upload.header("x-goog-upload-offset"), Some("0"));
    assert_eq!(
        upload.header("x-goog-upload-command"),
        Some("upload, finalize")
    );
    assert_eq!(upload.body, b"clip!");
    // Already-bytes are sent as one body with its length, not as a stream: the
    // `WASI` and browser transports refuse a streamed request body.
    assert_eq!(upload.header("content-length"), Some("5"));
    assert_eq!(upload.header("transfer-encoding"), None);
    Ok(())
}

#[tokio::test]
async fn a_declined_start_returns_the_provider_status() -> Result<()> {
    let server = Server::start(vec![Answer::status("400 Bad Request")]);
    let result = files(&server.base)?
        .upload(FileUploadRequest::new(
            "clip.mp3",
            mime()?,
            FileSource::empty(),
        ))
        .await;
    assert!(matches!(result, Err(norte_core::Error::Provider(error)) if error.status == Some(400)));
    assert_eq!(server.one().header("x-goog-upload-command"), Some("start"));
    Ok(())
}

#[test]
fn upload_protocol_debug_shows_metadata_but_not_the_location() {
    let protocol = norte_gemini::files::UploadProtocol {
        url: "https://example.invalid/fixture-location".to_owned(),
        content_length: 5,
        content_type: "audio/mpeg".to_owned(),
    };
    for debug in [format!("{protocol:?}"), format!("{protocol:#?}")] {
        assert!(debug.contains("content_length") && debug.contains("audio/mpeg"));
        assert!(!debug.contains("example.invalid") && !debug.contains("fixture-location"));
    }
}

/// The identity fields are kept apart: `name` is the reference, while `uri` and
/// `downloadUri` stay under their own keys.
#[tokio::test]
async fn the_identity_and_the_uris_are_not_collapsed() -> Result<()> {
    let server = Server::start(vec![Answer::json(UPLOAD_ANSWER)]);
    let metadata = files(&server.base)?
        .retrieve(&reference("files/abc")?)
        .await?;

    assert_eq!(metadata.reference.id, "files/abc");
    assert_eq!(
        metadata.extensions.get("uri").and_then(|v| v.as_str()),
        Some("https://example.test/v1beta/files/abc")
    );
    assert_eq!(
        metadata
            .extensions
            .get("downloadUri")
            .and_then(|v| v.as_str()),
        Some("https://download.example/files/abc")
    );
    assert_eq!(server.one().path(), "/v1beta/files/abc");
    Ok(())
}

/// A `PROCESSING` file is not usable yet, and the adapter says so instead of
/// waiting for it.
#[tokio::test]
async fn a_processing_file_is_reported_not_waited_for() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"name":"files/abc","state":"PROCESSING","source":"UPLOADED"}"#,
    )]);
    let metadata = files(&server.base)?
        .retrieve(&reference("files/abc")?)
        .await?;
    assert_eq!(metadata.state, Some(FileState::Processing));
    assert_eq!(server.recorded().len(), 1, "one call, no polling");
    Ok(())
}

#[tokio::test]
async fn a_list_pages_with_the_page_token() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"files":[{"name":"files/a"},{"name":"files/b"}],"nextPageToken":"token-2"}"#,
    )]);
    let page = files(&server.base)?
        .list(
            FileListRequest::new()
                .with_limit(2)
                .with_cursor(norte_core::FileCursor::new("token-1")),
        )
        .await?;

    assert_eq!(page.files.len(), 2);
    assert_eq!(
        page.next_cursor.map(|c| c.as_str().to_owned()),
        Some("token-2".to_owned())
    );
    let path = server.one().path().to_owned();
    assert!(path.contains("pageSize=2"), "{path}");
    assert!(path.contains("pageToken=token-1"), "{path}");
    Ok(())
}

#[tokio::test]
async fn a_delete_targets_the_resource_name() -> Result<()> {
    let server = Server::start(vec![Answer::status("200 OK")]);
    let result = files(&server.base)?
        .delete(&reference("files/abc")?)
        .await?;
    assert!(result.deleted);
    let sent = server.one();
    assert_eq!(sent.method(), "DELETE");
    assert_eq!(sent.path(), "/v1beta/files/abc");
    Ok(())
}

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
    assert!(matches!(error, norte_core::Error::Unsupported { .. }));
    assert!(server.recorded().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_malformed_list_entry_is_not_silently_dropped() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"files":[{}]}"#)]);
    assert!(matches!(
        files(&server.base)?.list(FileListRequest::new()).await,
        Err(norte_core::Error::Codec(_))
    ));
    Ok(())
}

#[tokio::test]
async fn a_configured_file_scope_is_retained_and_checked_before_io() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"name":"files/abc"}"#)]);
    let port = files(&server.base)?.with_scope("workspace-a");
    let reference = reference("files/abc")?.with_scope("workspace-a");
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
async fn a_profile_route_keeps_the_gemini_resource_name_in_one_segment() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"name":"files/a/b"}"#)]);
    let profile = VendorProfile::builder()
        .provider("google")
        .wire(norte_gemini::WIRE_FILES)
        .base_url(format!("{}/v1beta", server.base))
        .endpoint(Endpoint::Files, "tenant/files")
        .endpoint(Endpoint::Uploads, "upload/v1beta/files")
        .build()?;
    let files = GeminiFiles::new(ServiceBinding::builder(profile).build()?)?;
    let metadata = files.retrieve(&reference("files/a/b")?).await?;
    assert_eq!(metadata.reference.id, "files/a/b");
    assert_eq!(server.one().path(), "/v1beta/tenant/files/a%2Fb");
    Ok(())
}
