//! OpenAI Responses reasoning, strict structured output, and parallel tools.
//!
//! This recipe sets each capability from host knowledge about the selected
//! model. Reasoning effort and structured output are distinct request controls;
//! a Responses continuity token is wire-owned and is not interchangeable with
//! another provider's signature or opaque block.
//!
//! Set `OPENAI_API_KEY` and `OPENAI_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example generation_advanced
//! ```

use std::error::Error;

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};
use norte::{
    Feature, GenerationCapabilities, Message, Modality, Model, ModelRequest, Reasoning,
    ReasoningEffort, ReasoningRequest, StructuredOutputMode, ToolChoice, ToolKind, ToolName,
    ToolSpec,
};
use serde_json::json;

#[path = "support/request.rs"]
mod support;

const BASE_URL: &str = "https://api.openai.com/v1";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(WIRE_RESPONSES)
        .base_url(BASE_URL)
        .endpoint(Endpoint::Responses, "responses")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let model_id = std::env::var("OPENAI_MODEL")?;
    let capabilities = GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .reasoning(
            Reasoning::builder()
                .supported(true)
                .effort(ReasoningEffort::Low)
                .build()?,
        )
        .structured_output(StructuredOutputMode::StrictSchema)
        .tool_kind(ToolKind::Function)
        .features([Feature::ForcedToolChoice, Feature::ParallelToolCalls])
        .build()?;
    let model = OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(model_id)?,
        capabilities,
    )?;

    let mut structured = ModelRequest::new(
        model.reference().clone(),
        vec![Message::user(
            "Classify this label as 'warm' or 'cool': blue.",
        )],
    );
    structured.reasoning = ReasoningRequest::Effort(ReasoningEffort::Low);
    structured.params.output_schema = Some(json!({
        "type": "object",
        "properties": {"label": {"type": "string", "enum": ["warm", "cool"]}},
        "required": ["label"],
        "additionalProperties": false
    }));
    let _structured_answer = support::run(&model, structured).await?;

    let mut tools = ModelRequest::new(
        model.reference().clone(),
        vec![Message::user(
            "Look up the weather for Lisbon and the time for Tokyo. Use both tools.",
        )],
    );
    tools.tools = vec![
        lookup_tool("weather", "Look up weather for a city.")?,
        lookup_tool("time", "Look up local time for a city.")?,
    ];
    tools.params.tool_choice = Some(ToolChoice::Required);
    // `false` leaves the wire's parallel-call behavior enabled. Set `true`
    // only when the host explicitly needs to serialize calls.
    tools.params.disable_parallel_tool_use = Some(false);
    let _tool_answer = support::run(&model, tools).await?;
    Ok(())
}

fn lookup_tool(name: &str, description: &str) -> norte::Result<ToolSpec> {
    Ok(ToolSpec {
        name: ToolName::new(name)?,
        description: description.to_owned(),
        kind: ToolKind::Function,
        parameters: json!({
            "type": "object",
            "properties": {"city": {"type": "string"}},
            "required": ["city"],
            "additionalProperties": false
        }),
        declaration: None,
    })
}
