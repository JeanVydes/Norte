//! Discovery through the port: a profile's `models` endpoint, and the page it
//! answers with.
//!
//! The transport is the test's own, so what is pinned is the request the client
//! builds (`GET`, the profile's path, no body) and how the vendor's answer is
//! read, not the network.

use std::pin::Pin;
use std::sync::Mutex;

use norte_core::model_catalog::{ModelInfo, ModelPage};
use norte_core::{Error, ProviderId, Result, WireFamily};
use norte_http::port::{Body, HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport};
use norte_http::ported::list_models;
use norte_http::{Endpoint, VendorProfile};

/// A transport that records the request and answers with a fixed body.
struct Recorded {
    answer: &'static str,
    seen: Mutex<Vec<HttpRequest>>,
}

impl HttpTransport for Recorded {
    fn send(
        &self,
        request: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + '_>> {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request);
        let answer = self.answer;
        Box::pin(async move {
            Ok(HttpResponse {
                head: HttpHead {
                    status: 200,
                    request_id: Some("req-1".to_owned()),
                    retry_count: 0,
                    headers: norte_types::Headers::new(),
                },
                body: Box::pin(futures_util::stream::once(async move {
                    Ok(answer.as_bytes().to_vec().into())
                })),
            })
        })
    }
}

fn profile() -> Result<VendorProfile> {
    VendorProfile::builder()
        .provider(ProviderId::new("acme")?)
        .wire(WireFamily::new("acme.wire")?)
        .base_url("https://api.example.com/v1")
        .endpoint(Endpoint::Models, "models")
        .build()
}

#[tokio::test]
async fn listing_models_is_a_get_to_the_profiles_models_path() {
    let transport = Recorded {
        answer: r#"{"data":[{"id":"gpt-4o","owned_by":"openai"}]}"#,
        seen: Mutex::new(Vec::new()),
    };

    let page = list_models(&transport, &profile().expect("profile"), None)
        .await
        .expect("page");

    assert_eq!(page.models.len(), 1);
    assert_eq!(page.models[0].id.as_str(), "gpt-4o");
    let seen = transport
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(seen[0].method, HttpMethod::Get);
    assert_eq!(seen[0].url().path(), "/v1/models");
    assert!(matches!(seen[0].body, Body::Empty));
}

#[tokio::test]
async fn a_cursor_is_appended_as_a_query_parameter() {
    let transport = Recorded {
        answer: r#"{"models":[],"nextPageToken":"page-2"}"#,
        seen: Mutex::new(Vec::new()),
    };

    let page = list_models(&transport, &profile().expect("profile"), Some("page-1"))
        .await
        .expect("page");

    assert_eq!(page.next_cursor.as_deref(), Some("page-2"));
    let seen = transport
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(seen[0].url().path(), "/v1/models");
    assert_eq!(seen[0].url().query(), Some("after_id=page-1"));
}

#[tokio::test]
async fn a_profile_without_a_models_endpoint_is_a_typed_error() {
    let bare = VendorProfile::builder()
        .provider(ProviderId::new("acme").expect("provider"))
        .wire(WireFamily::new("acme.wire").expect("wire"))
        .base_url("https://api.example.com/v1")
        .build()
        .expect("profile");
    let transport = Recorded {
        answer: "{}",
        seen: Mutex::new(Vec::new()),
    };

    let error = list_models(&transport, &bare, None)
        .await
        .expect_err("no endpoint");

    assert!(matches!(error, Error::InvalidInput(_)), "{error}");
}

#[tokio::test]
async fn what_a_vendor_reports_about_a_model_survives() {
    let transport = Recorded {
        answer: r#"{"models":[{"name":"models/gemini-3.8-flash","displayName":"Gemini 3.8 Flash",
            "inputTokenLimit":1048576,"supportedGenerationMethods":["generateContent","embedContent"]}]}"#,
        seen: Mutex::new(Vec::new()),
    };

    let ModelPage {
        models,
        next_cursor,
    } = list_models(&transport, &profile().expect("profile"), None)
        .await
        .expect("page");

    assert_eq!(next_cursor, None);
    let model: &ModelInfo = &models[0];
    assert_eq!(
        model.id.as_str(),
        "gemini-3.8-flash",
        "the canonical id, not the resource path"
    );
    assert_eq!(model.display_name.as_deref(), Some("Gemini 3.8 Flash"));
    assert_eq!(
        model.get("inputTokenLimit"),
        Some(&serde_json::json!(1_048_576))
    );
    assert!(
        model.generates() && model.embeds(),
        "the vendor listed both methods"
    );
}
