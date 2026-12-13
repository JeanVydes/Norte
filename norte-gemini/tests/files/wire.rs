use super::*;

#[test]
fn files_reject_generate_content_wire_even_when_files_routes_are_present() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("google")
        .wire(norte_gemini::WIRE_GENERATE)
        .base_url(format!("{}/v1beta", server.base))
        .endpoint(Endpoint::Files, "files")
        .endpoint(Endpoint::Uploads, "upload/v1beta/files")
        .build()?;
    assert!(GeminiFiles::new(ServiceBinding::builder(profile).build()?).is_err());
    assert!(server.recorded().is_empty());
    Ok(())
}

#[tokio::test]
async fn public_upload_protocol_rejects_generate_content_family_before_http() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("google")
        .wire(norte_gemini::WIRE_GENERATE)
        .base_url(format!("{}/v1beta", server.base))
        .endpoint(Endpoint::Files, "files")
        .endpoint(Endpoint::Uploads, "upload/v1beta/files")
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let request = norte_core::FileUploadRequest::new(
        "input.txt",
        mime()?,
        FileSource::Bytes(bytes::Bytes::from_static(b"x")),
    );
    assert!(
        norte_gemini::files::UploadProtocol::start(
            service.profile(),
            service.transport().as_ref(),
            request,
        )
        .await
        .is_err()
    );
    assert!(server.recorded().is_empty());
    Ok(())
}
