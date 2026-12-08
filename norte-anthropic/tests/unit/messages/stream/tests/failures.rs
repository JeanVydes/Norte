use super::shared::*;

#[tokio::test]
async fn failures_surface_as_provider_errors() {
    for (kind, expected) in [
        ("overloaded_error", ProviderErrorKind::ModelOverloaded),
        ("api_error", ProviderErrorKind::ServerError),
        ("rate_limit_error", ProviderErrorKind::RateLimited),
        ("invalid_request_error", ProviderErrorKind::InvalidRequest),
    ] {
        let payload = format!(r#"{{"type":"error","error":{{"type":"{kind}","message":"busy"}}}}"#);
        let mut stream = map(
            stream_of(&[payload.as_str()]),
            continuity(),
            &norte_http::Quirks::new(),
        );
        let error = stream.next().await.expect("some").expect_err("error");
        assert_eq!(error.provider_kind(), Some(expected), "{kind}");
    }
}

#[test]
fn a_context_window_stop_is_truncation() {
    assert_eq!(
        finish_reason("model_context_window_exceeded"),
        FinishReason::Length
    );
}
