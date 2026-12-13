//! The harness the stream cases share: a real adapter, binary fixtures and the
//! helpers that drive them.
//!
//! The frames are `EventStream` documents generated from the Smithy
//! specification, not by this workspace's encoder: a fixture built by the
//! decoder's own writer could share its bugs and still pass.
//!
//! A helper that can fail returns a `Result` and the case propagates it, so a
//! failure is the error the production path would give, not a panic.

use base64::Engine as _;
use futures_util::StreamExt;
use norte_bedrock::presets;
// A case file imports its harness once and gets the names its assertions use,
// instead of repeating the same imports in each of them.
pub(super) use norte_core::{
    ContinuityAdapter, ContinuityToken, Error, FinishReason, GenerationCapabilities, Message,
    Modality, Model, ModelRequest, Part, ProviderErrorKind, ReasoningPart, ReasoningVisibility,
    Result, Role, StreamEvent,
};
pub(super) use norte_http::{GenerationWire, HttpHead, HttpResponse, Quirks};

/// The fixture frames, as base64.
#[path = "../fixtures/frames.rs"]
pub(super) mod frames;
/// Whole bodies of frames for the decoder's invariants.
#[path = "../fixtures/invariants.rs"]
pub(super) mod invariants;

/// The bytes of one base64 fixture frame.
pub(super) fn bytes(frame: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(frame)
        .map_err(|error| Error::Codec(format!("fixture: {error}")))
}

/// A response whose body is the concatenation of `frames`.
pub(super) fn response(frames: &[&str]) -> Result<HttpResponse> {
    let body = frames
        .iter()
        .try_fold(Vec::new(), |mut body, frame| -> Result<Vec<u8>> {
            body.extend(bytes(frame)?);
            Ok(body)
        })?;
    Ok(HttpResponse {
        head: HttpHead {
            status: 200,
            request_id: Some("req-1".to_owned()),
            retry_count: 0,
            headers: norte_http::Headers::new(),
        },
        body: norte_http::ported::body_of(body),
    })
}

/// A profile for `us-east-1` signed with test credentials.
pub(super) fn profile() -> Result<norte_http::VendorProfile> {
    use norte_http::{AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, VendorProfile};
    VendorProfile::builder()
        .preset(presets::converse("us-east-1")?)
        .auth(AuthScheme::AwsSigV4(AwsSigV4::new(
            AwsCredentials::new("AKIDEXAMPLE", "secret"),
            AwsSigningConfig::new("us-east-1", "bedrock"),
        )))
        .build()
}

/// The adapter under test: one model of the Converse wire.
pub(super) fn adapter() -> Result<norte_bedrock::BedrockConverse> {
    let capabilities = GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build()?;
    let service = norte_http::ServiceBinding::builder(profile()?).build()?;
    norte_bedrock::converse::BedrockConverse::new(
        service.bind_model("anthropic.claude-sonnet-4-5-v1:0")?,
        capabilities,
    )
}

/// A continuity bound to the adapter's model, as a host would build it.
pub(super) fn continuity() -> Result<norte_bedrock::BedrockContinuity> {
    Ok(norte_bedrock::BedrockContinuity::new(
        norte_core::WireFamily::new(norte_bedrock::WIRE_CONVERSE)?,
        adapter()?.reference().clone(),
    ))
}

/// The exact body the adapter would send for `request`.
pub(super) fn body(request: &ModelRequest) -> Result<serde_json::Value> {
    GenerationWire::request_body_with_quirks(&adapter()?, request, &Quirks::new())
}

/// Every event of the frames, stopping at the first error.
pub(super) async fn decoded(frames: &[&str]) -> Result<(Vec<StreamEvent>, Option<Error>)> {
    decode_response(response(frames)?, &norte_core::StreamLimits::default()).await
}

/// Every event of one whole body, under explicit stream limits.
pub(super) async fn decoded_with(
    body: &str,
    limits: &norte_core::StreamLimits,
) -> Result<(Vec<StreamEvent>, Option<Error>)> {
    let bytes = bytes(body)?;
    decode_response(
        HttpResponse {
            head: HttpHead {
                status: 200,
                request_id: Some("req-1".to_owned()),
                retry_count: 0,
                headers: norte_http::Headers::new(),
            },
            body: norte_http::ported::body_of(bytes),
        },
        limits,
    )
    .await
}

async fn decode_response(
    response: HttpResponse,
    limits: &norte_core::StreamLimits,
) -> Result<(Vec<StreamEvent>, Option<Error>)> {
    let stream = norte_bedrock::converse::EventStreamEvent::stream_of(response);
    let model = norte_bedrock::converse::decode(&adapter()?, stream, limits);
    let mut events = Vec::new();
    let mut error = None;
    for event in model.collect::<Vec<_>>().await {
        match event {
            Ok(event) => events.push(event),
            Err(failure) => {
                error = Some(failure);
                break;
            }
        }
    }
    Ok((events, error))
}

/// The text of every text delta, joined.
pub(super) fn text_of(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// The finish reason, if the stream reported one.
pub(super) fn finish_of(events: &[StreamEvent]) -> Option<FinishReason> {
    events.iter().find_map(|event| match event {
        StreamEvent::Finish(reason) => Some(reason.clone()),
        _ => None,
    })
}

/// Folds the continuity of a reasoning block and answers with the neutral part.
pub(super) async fn reasoning_block(frames: &[&str]) -> Result<ReasoningPart> {
    let (events, error) = decoded(frames).await?;
    if let Some(error) = error {
        return Err(error);
    }
    let mut token: Option<ContinuityToken> = None;
    let mut text = String::new();
    for event in events {
        match event {
            StreamEvent::Continuity { fragment, .. } => {
                token = Some(continuity()?.merge(token, fragment)?);
            }
            StreamEvent::ReasoningDelta { text: delta, .. } => text.push_str(&delta),
            _ => {}
        }
    }
    Ok(ReasoningPart {
        visibility: ReasoningVisibility::Full,
        text,
        continuity: token,
    })
}
