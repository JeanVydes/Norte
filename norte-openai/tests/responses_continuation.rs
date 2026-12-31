//! Local fixtures for stateful Responses and stateless reasoning replay.

use futures_util::TryStreamExt;
use norte_core::{
    GenerationCapabilities, Message, ModelRef, ModelRequest, Reasoning, Result, StreamEvent,
    ToolResultPart,
};
use norte_http::{AuthScheme, GenerationWire, ServiceBinding, VendorProfile};
use norte_openai::{OpenAiResponses, ResponsesContinuation, ResponsesOptions, presets::responses};
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};

fn setup(server: &Server) -> Result<(OpenAiResponses, ModelRef)> {
    setup_with_caps(server, GenerationCapabilities::default())
}

fn setup_with_caps(
    server: &Server,
    caps: GenerationCapabilities,
) -> Result<(OpenAiResponses, ModelRef)> {
    let profile = VendorProfile::builder()
        .preset(responses()?)
        .auth(AuthScheme::bearer("fixture"))
        .base_url(&server.base)
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "fixture-model".parse()?);
    let service = ServiceBinding::builder(profile).build()?;
    let port = OpenAiResponses::new(service.bind_reference(model.clone())?, caps)?;
    Ok((port, model))
}

fn sse(frames: &[&str]) -> Answer {
    let mut body = String::new();
    for json in frames {
        body.push_str("data: ");
        body.push_str(json);
        body.push_str("\n\n");
    }
    Answer {
        status: "200 OK",
        headers: vec![("content-type".into(), "text/event-stream".into())],
        body: body.into_bytes(),
        split_at: Some(13),
    }
}

#[tokio::test]
async fn store_then_continue_with_only_new_input_and_count_a_conversation() -> Result<()> {
    let completed =
        sse(&[r#"{"type":"response.completed","response":{"id":"resp_1","status":"completed"}}"#]);
    let server = Server::start(vec![
        completed,
        Answer::status("404 Not Found"),
        Answer::json(r#"{"input_tokens":8}"#),
    ]);
    let (port, model) = setup(&server)?;
    let request = |text| ModelRequest::new(model.clone(), vec![Message::user(text)]);
    let events: Vec<_> = port
        .stream_with_options(
            request("first"),
            ResponsesOptions {
                store: true,
                ..ResponsesOptions::default()
            },
        )
        .await?
        .try_collect()
        .await?;
    let id = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::ResponseMetadata {
                provider_response_id,
                ..
            } => provider_response_id.as_deref(),
            _ => None,
        })
        .expect("response ID");
    let options = ResponsesOptions {
        continuation: Some(ResponsesContinuation::PreviousResponseId(id)),
        ..ResponsesOptions::default()
    };
    assert!(
        port.stream_with_options(request("second"), options)
            .await
            .is_err()
    );
    let options = ResponsesOptions {
        continuation: Some(ResponsesContinuation::Conversation("conv_1")),
        ..ResponsesOptions::default()
    };
    assert_eq!(
        port.count_with_options(&request("third"), options).await?,
        8
    );
    let seen = server.recorded();
    assert_eq!(seen.len(), 3);
    let first: Value = serde_json::from_slice(&seen[0].body)?;
    let second: Value = serde_json::from_slice(&seen[1].body)?;
    let count: Value = serde_json::from_slice(&seen[2].body)?;
    assert_eq!(first["store"], true);
    assert!(
        !first
            .as_object()
            .expect("body")
            .contains_key("previous_response_id")
    );
    assert_eq!(second["previous_response_id"], "resp_1");
    assert_eq!(second["store"], false);
    assert_eq!(
        second["input"],
        json!([
            {"type":"message","role":"user","content":[{"type":"input_text","text":"second"}]}
        ])
    );
    assert_eq!(count["conversation"], "conv_1");
    assert!(count.get("store").is_none());
    assert_eq!(seen[2].path(), "/responses/input_tokens");
    Ok(())
}

#[tokio::test]
async fn previous_response_id_continuation_returns_the_next_fixture_response() -> Result<()> {
    let first =
        sse(&[r#"{"type":"response.completed","response":{"id":"resp_1","status":"completed"}}"#]);
    let second = sse(&[
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"continued"}"#,
        r#"{"type":"response.completed","response":{"id":"resp_2","status":"completed","usage":{"input_tokens":5,"output_tokens":2}}}"#,
    ]);
    let server = Server::start(vec![first, second]);
    let (port, model) = setup(&server)?;
    let first_events: Vec<_> = port
        .stream_with_options(
            ModelRequest::new(model.clone(), vec![Message::user("first turn")]),
            ResponsesOptions {
                store: true,
                ..ResponsesOptions::default()
            },
        )
        .await?
        .try_collect()
        .await?;
    assert!(first_events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata {
            provider_response_id: Some(id),
            ..
        } if id == "resp_1"
    )));

    let continued: Vec<_> = port
        .stream_with_options(
            ModelRequest::new(model, vec![Message::user("second turn")]),
            ResponsesOptions {
                continuation: Some(ResponsesContinuation::PreviousResponseId("resp_1")),
                ..ResponsesOptions::default()
            },
        )
        .await?
        .try_collect()
        .await?;
    assert!(continued.iter().any(|event| matches!(
        event,
        StreamEvent::TextDelta { text, .. } if text == "continued"
    )));
    assert!(continued.iter().any(|event| matches!(
        event,
        StreamEvent::Usage(usage)
            if usage.input_tokens == Some(5) && usage.output_tokens == Some(2)
    )));

    let seen = server.recorded();
    assert_eq!(seen.len(), 2);
    let second_body: Value = serde_json::from_slice(&seen[1].body)?;
    assert_eq!(second_body["previous_response_id"], "resp_1");
    assert_eq!(
        second_body["input"],
        json!([{"type":"message","role":"user","content":[{"type":"input_text","text":"second turn"}]}])
    );
    assert_eq!(second_body["store"], false);
    Ok(())
}

#[tokio::test]
async fn accumulated_reasoning_and_tool_identifiers_survive_replay() -> Result<()> {
    let frames = [
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_one","summary":[],"encrypted_content":"opaque-one"}}"#,
        r#"{"type":"response.output_item.done","output_index":1,"item":{"type":"reasoning","id":"rs_two","summary":[],"encrypted_content":"opaque-two"}}"#,
        r#"{"type":"response.output_item.done","output_index":2,"item":{"type":"function_call","id":"fc_one","call_id":"call_original","name":"lookup","arguments":"{}"}}"#,
        r#"{"type":"response.completed","response":{"status":"completed"}}"#,
    ];
    let server = Server::start(vec![sse(&frames), sse(&frames[3..])]);
    let caps = GenerationCapabilities::builder()
        .reasoning(Reasoning::builder().supported(true).build()?)
        .build()?;
    let (port, model) = setup_with_caps(&server, caps.clone())?;
    let assistant = norte_core::stream::collect(
        &port,
        ModelRequest::new(model.clone(), vec![Message::user("look")]),
    )
    .await?;
    let call = assistant.tool_calls()[0].call_id;
    let output = Message::tool(vec![ToolResultPart::text(call, "found")]);
    let replay = port.request_body(&ModelRequest::new(
        model.clone(),
        vec![assistant.clone(), output.clone()],
    ))?;
    assert_eq!(replay["input"][0]["encrypted_content"], "opaque-one");
    assert_eq!(replay["input"][1]["encrypted_content"], "opaque-two");
    assert_eq!(replay["input"][2]["id"], "fc_one");
    assert_eq!(replay["input"][3]["call_id"], "call_original");

    let foreign = ModelRef::new("different-deployment".parse()?, model.model.clone());
    let foreign_profile = port
        .profile()
        .clone()
        .into_builder()
        .provider(foreign.provider.clone())
        .build()?;
    let foreign_port = OpenAiResponses::new(
        ServiceBinding::builder(foreign_profile)
            .build()?
            .bind_reference(foreign.clone())?,
        caps,
    )?;
    assert!(
        foreign_port
            .request_body(&ModelRequest::new(foreign, vec![assistant.clone()]))
            .is_err(),
        "exact-scope reasoning must not be sent to another provider"
    );
    let options = ResponsesOptions {
        continuation: Some(ResponsesContinuation::PreviousResponseId("resp_1")),
        ..ResponsesOptions::default()
    };
    let request = ModelRequest::new(model, vec![output]);
    assert!(
        port.stream_with_options(request.clone(), options)
            .await
            .is_err()
    );
    let stream = port
        .stream_with_options(
            request,
            ResponsesOptions {
                tool_call_history: &[assistant],
                ..options
            },
        )
        .await?;
    let _: Vec<_> = stream.try_collect().await?;
    let seen = server.recorded();
    assert_eq!(seen.len(), 2);
    let body: Value = serde_json::from_slice(&seen[1].body)?;
    assert_eq!(
        body["input"],
        json!([
            {"type":"function_call_output","call_id":"call_original","output":"found"}
        ])
    );
    Ok(())
}
