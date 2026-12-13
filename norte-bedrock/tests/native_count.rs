//! Compare the Bedrock count envelope with the exact prompt sent by Converse.
use norte_bedrock::{converse::BedrockConverse, presets};
use norte_core::{
    GenerationCapabilities, GenerationSupport, Message, ModelRef, ModelRequest, Result,
    SupportedParam, ToolKind, ToolSpec, token_count::TokenCounter,
};
use norte_http::{AuthScheme, Endpoint, GenerationWire, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};

#[tokio::test]
async fn count_reuses_system_tools_messages_and_only_prompt_extensions() -> Result<()> {
    let server = Server::start(vec![Answer::json(r#"{"inputTokens":14}"#)]);
    let profile = VendorProfile::builder()
        .preset(presets::converse("us-east-1")?)
        .auth(AuthScheme::bearer("fixture-token"))
        .base_url(&server.base)
        .endpoint(Endpoint::CountTokens, "runtime/{model}/measure")
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "caller-model".parse()?);
    let caps = GenerationCapabilities::builder()
        .generation(
            GenerationSupport::builder()
                .supported(SupportedParam::MaxOutputTokens)
                .build(),
        )
        .tool_kind(ToolKind::Function)
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let port = BedrockConverse::new(service.bind_reference(model.clone())?, caps)?;
    let mut req = ModelRequest::new(model, vec![Message::system("one"), Message::user("two")]);
    req.params.max_output_tokens = Some(12);
    req.tools.push(ToolSpec {
        name: "query".parse()?,
        description: String::new(),
        kind: ToolKind::Function,
        parameters: json!({"type":"object"}),
        declaration: None,
    });
    req.extensions.insert(
        "bedrock.converse:additionalModelRequestFields.hints.top_k".parse()?,
        json!(2),
    );
    req.extensions.insert(
        "bedrock.converse:requestMetadata".parse()?,
        json!({"run":"fixture"}),
    );
    req.extensions.insert(
        "another.wire:cachePoint.ttl".parse()?,
        json!("not-a-bedrock-ttl"),
    );
    let generation = port.request_body(&req)?;
    assert_eq!(port.count_input_tokens(&req).await?, 14);
    let seen = server.one();
    assert_eq!(seen.path(), "/runtime/caller-model/measure");
    let count: Value = serde_json::from_slice(&seen.body)?;
    assert_eq!(
        count,
        json!({"input":{"converse":{
            "system":[{"text":"one"}], "messages":[{"role":"user","content":[{"text":"two"}]}],
            "toolConfig":{"tools":[{"toolSpec":{"name":"query","inputSchema":{"json":{"type":"object"}}}}]},
            "additionalModelRequestFields":{"hints":{"top_k":2}}
        }}})
    );
    for key in [
        "system",
        "messages",
        "toolConfig",
        "additionalModelRequestFields",
    ] {
        assert_eq!(count["input"]["converse"][key], generation[key]);
    }
    assert_eq!(generation["requestMetadata"]["run"], "fixture");
    assert_eq!(generation["inferenceConfig"]["maxTokens"], 12);
    // An overlapping host path must fail before sending another count request.
    req.extensions.insert(
        "bedrock.converse:additionalModelRequestFields.hints".parse()?,
        json!("scalar"),
    );
    assert!(port.count_input_tokens(&req).await.is_err());
    assert_eq!(server.recorded().len(), 1);
    Ok(())
}
