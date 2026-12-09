//! An embedding adapter over a transport the host supplies.
//!
//! The adapter used to need the native client, so a wasm host could build a
//! request body but never send it. Now the transport is one field: this case
//! installs a recorded one and pins that the adapter's mapping runs unchanged
//! on either side of it.

use std::pin::Pin;
use std::sync::Arc;

use norte_core::{EmbeddingModel, EmbeddingRequest, Error, Result};
use norte_http::port::{BodyStream, HttpHead, HttpRequest, HttpResponse, HttpTransport};
use norte_http::{Endpoint, VendorProfile, WireAdapter};
use norte_openai::OpenAiEmbeddings;

/// A transport that answers every request with the same recorded body.
struct Recorded(&'static str);

impl HttpTransport for Recorded {
    fn send(
        &self,
        _request: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + '_>> {
        let body = self.0;
        Box::pin(async move {
            let stream: BodyStream = Box::pin(futures_util::stream::once(async move {
                Ok(body.as_bytes().to_vec().into())
            }));
            Ok(HttpResponse {
                head: HttpHead {
                    status: 200,
                    request_id: Some("req-7".to_owned()),
                    retry_count: 0,
                    headers: norte_http::Headers::new(),
                },
                body: stream,
            })
        })
    }
}

fn profile() -> Result<VendorProfile> {
    Ok(VendorProfile::new(
        norte_core::ProviderId::new("acme")?,
        norte_core::WireFamily::new("acme.embeddings")?,
        "https://api.example.com/v1",
    )?
    .with_endpoint(Endpoint::Embedding, "embeddings"))
}

fn adapter(body: &'static str) -> Result<OpenAiEmbeddings> {
    let profile = profile()?;
    let reference = norte_core::ModelRef::new(
        profile.provider.clone(),
        norte_core::ModelId::new("text-embedding-3-small")?,
    );
    // A host declares what its model accepts; this one takes text.
    let mut capabilities = norte_core::EmbeddingCapabilities::default();
    capabilities.modalities.allow_input(
        norte_core::Modality::Text,
        norte_core::ModalityLimits::default(),
    );
    Ok(
        <OpenAiEmbeddings as WireAdapter>::new(reference, profile, capabilities)?
            .with_transport(Arc::new(Recorded(body))),
    )
}

#[tokio::test]
async fn the_answer_comes_back_through_the_installed_transport() {
    let model =
        adapter(r#"{"data":[{"index":0,"embedding":[1.0,2.0]}],"usage":{"prompt_tokens":3}}"#)
            .expect("adapter");
    let request = EmbeddingRequest::new(
        model.reference().clone(),
        vec![vec![norte_core::Part::text("hello")]],
    );

    let answer = model.embed(request).await.expect("embed");

    assert_eq!(answer.embeddings.len(), 1);
    assert_eq!(answer.embeddings[0].vector, vec![1.0, 2.0]);
    assert_eq!(answer.usage.input_tokens, Some(3));
}

#[tokio::test]
async fn a_malformed_answer_is_the_adapters_own_error() {
    let model = adapter(r#"{"data":[]}"#).expect("adapter");
    let request = EmbeddingRequest::new(
        model.reference().clone(),
        vec![vec![norte_core::Part::text("hello")]],
    );

    let error = model
        .embed(request)
        .await
        .expect_err("one vector per input");

    assert!(matches!(error, Error::Codec(_)), "{error}");
}
