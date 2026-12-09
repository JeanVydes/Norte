//! Configuration ambiguities are rejected before the transport sees the request.
use norte_http::{AuthScheme, HttpMethod, HttpRequest, prepared::Prepared};

#[test]
fn a_query_credential_must_have_one_owner() {
    let url = url::Url::parse("https://example.test/models?key=existing").expect("URL");
    let req =
        HttpRequest::to(url, HttpMethod::Get).with_auth(AuthScheme::query("key", "configured"));
    assert!(matches!(
        Prepared::new(req),
        Err(norte_core::Error::InvalidInput(_))
    ));
}

#[test]
fn urls_with_userinfo_do_not_carry_implicit_authentication() {
    let url = url::Url::parse("https://user@example.test/models").expect("URL");
    assert!(matches!(
        Prepared::new(HttpRequest::to(url, HttpMethod::Get)),
        Err(norte_core::Error::InvalidInput(_))
    ));
}
