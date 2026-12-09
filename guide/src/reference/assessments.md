# Native assessments

Bind the host's model, vendor profile, transport and encoded-request byte limit with
`norte_http::ported::binding::JsonBinding`. Configure the relevant endpoint, then construct the adapter in its wire crate:
`norte_openai::decision::OpenAiDecision`, `norte_gemini::decision::GeminiDecision`,
`norte_systemone::decision::SystemOneDecision`, `norte_mistral::classification::MistralClassifier`,
`norte_openai::moderation::OpenAiModerator`, or `norte_mistral::moderation::ChatModerator`.
Only the core domain traits cross these protocol boundaries. A
commercial provider's name or a model catalog entry alone never enables an
operation. Authentication and response status handling run through Norte HTTP.

* **Classification** scores the model's configured targets and labels for each
  input. The SDK neither normalizes scores nor chooses an argmax.
* **Moderation** returns the provider's verdicts, category scores and, when
  reported, contributing input types. It does not turn a score into a block.
* **Decision** evaluates questions whose outcomes the caller defines. It
  correlates every answer and distribution to that question, including
  fractional rubric positions, literal-boolean versus string choices, and
  native refusals. Request-level rejection is distinct from a question refusal.
  It does not call structured generation, execute actions or choose policy thresholds.

```rust
use norte_core::decision::{DecisionModel, DecisionOutcome, DecisionRequest, Evidence, Question, QuestionKind};
use norte_core::Result;
use std::collections::BTreeMap;

async fn assess(model: &dyn DecisionModel, text: String) -> Result<DecisionOutcome> {
    let response = model.decide(DecisionRequest {
        state: Evidence::Text(text),
        media: Vec::new(),
        questions: BTreeMap::from([("readable".into(), Question {
            instructions: "Is the writing legible?".into(),
            kind: QuestionKind::Predicate { positive: None, negative: None },
        })]),
    }).await?;
    Ok(response.outcome)
}
```

## Protocol boundaries

The [Mistral classifier specification](https://docs.mistral.ai/api/endpoint/classifiers)
defines different request envelopes for native raw-text and chat endpoints.
Chat assessments preserve system/user/assistant roles, plain text and user
images; unsupported rich parts fail rather than being flattened. The compatible text-only category-scoring wire uses `OpenAiModerator::text_only` plus `Quirk::ModerationCategoryVerdictsOnly`; a Mistral-style chat moderation endpoint uses its own message envelope. Text and chat
batches return one independent result per sample; `OpenAI`'s
[multimodal moderation](https://developers.openai.com/api/reference/resources/moderations/methods/create)
instead evaluates multiple items of evidence together. Unreported aggregate
flags, category attributions and usage remain absent.

The [System One HTTP contract](https://docs.system-one.dev/en/docs/api) and the [SubQ Decisions API](https://docs.subq.ai/endpoints/decisions-api/)
share the same native state, inline images, and named-question layout. Bind the same adapter with the host’s chosen image/choice/question limits; never infer limits from IDs. The adapter covers text or
structured state and text-described criteria for currently documented Snap
limits supplied by the host, not model-name heuristics or arbitrary nested criteria objects.
[OpenAI Decisions](https://developers.openai.com/api/reference/resources/decisions/methods/create)
uses an array of questions, typed choice values, ordered rubric labels, and
explicit per-question refusals. Shared text, object/array-of-objects, and image
evidence are supported. Per-question rich content, conversation/tool history
and cache-control overrides are not part of this portable input surface.
[Gemini Decisions](https://codelabs.developers.google.com/getting-started-with-gemini-decisions-api)
has its own input blocks, safety feedback, and usage vocabulary. It supports
text, images, audio, video and documents through its native decisions endpoint;
it does not implicitly stringify JSON evidence. See the
[Google SDK schema](https://github.com/googleapis/python-genai/tree/main/google/genai/_gaos/types/decisions)
for exact wire fields. The adapter accepts inline bytes and provider-readable
URIs, not implicit blob lookups. Service-side content validation, ACLs, CORS,
token limits and per-model availability remain authoritative.

All these operations are single request/response exchanges. Dropping the
future releases local transport ownership, not proof that a remote service
stopped processing. There are no automatic fallbacks, polling jobs, credential
discovery, or estimates for missing usage. Runtime portability depends on the
host's HTTP port and its access to the chosen origin; local fixtures are not
end-to-end cloud or browser conformance.

Cohere's [legacy Classify endpoint](https://docs.cohere.com/v2/reference/classify)
is deprecated; no default model coverage is advertised. AWS
[ApplyGuardrail](https://docs.aws.amazon.com/bedrock/latest/userguide/guardrails-use-independent-api.html)
evaluates a separately configured policy resource and can transform content;
it is not exposed as if it were a model classifier. Generation-time safety
ratings and refusals remain in the original generation API.
