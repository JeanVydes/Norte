//! Exercise optional public deployments through the same profile-binding code as a host.
//! No credential lookup, network or model capability inference.
#![cfg(all(
    feature = "openai",
    feature = "anthropic",
    feature = "gemini",
    feature = "mistral",
    feature = "voyage",
    feature = "systemone",
    feature = "elevenlabs",
    feature = "stability"
))]
use norte::{
    ModelRef, Result,
    http::{
        AuthScheme, Endpoint, Quirk,
        vendor::{PresetAuth, WirePreset},
    },
    operation::InferenceOperation as Op,
};

#[test]
fn host_binds_native_and_compatible_routes_without_a_registry() -> Result<()> {
    use norte::{mistral::presets as m, systemone::presets as d, voyage::presets as v};
    let cases = [
        (
            d::decision_preset()?,
            Endpoint::Decision,
            "https://system-one.dev/v1/systemone",
        ),
        (
            d::subq_preset()?,
            Endpoint::Decision,
            "https://api.subq.ai/v1/systemone",
        ),
        (
            m::batch_preset()?,
            Endpoint::BatchJobs,
            "https://api.mistral.ai/v1/batch/jobs",
        ),
        (
            m::classification_preset()?,
            Endpoint::ChatClassification,
            "https://api.mistral.ai/v1/chat/classifications",
        ),
        (
            m::chat_moderation_preset()?,
            Endpoint::ChatModeration,
            "https://api.mistral.ai/v1/chat/moderations",
        ),
        (
            v::batch_preset()?,
            Endpoint::BatchJobs,
            "https://api.voyageai.com/v1/batches",
        ),
        (
            v::rerank_preset()?,
            Endpoint::Rerank,
            "https://api.voyageai.com/v1/rerank",
        ),
        (
            v::cohere_rerank_preset()?,
            Endpoint::Rerank,
            "https://api.cohere.com/v2/rerank",
        ),
        (
            v::jina_rerank_preset()?,
            Endpoint::Rerank,
            "https://api.jina.ai/v1/rerank",
        ),
        (
            norte::openai::presets::mistral_chat_preset()?,
            Endpoint::Inference,
            "https://api.mistral.ai/openai/v1/chat/completions",
        ),
        (
            norte::stability::presets::preset()?,
            Endpoint::ImageEditing,
            "https://api.stability.ai/v2beta/stable-image/edit/inpaint",
        ),
    ];
    for (surface, ep, url) in cases {
        assert_eq!(surface.authentication(), &[PresetAuth::Bearer]);
        assert!(surface.profile(AuthScheme::None).is_err());
        assert_eq!(resolved(&surface, AuthScheme::bearer("fixture"), ep)?, url);
    }
    assert_eq!(d::decision_preset()?.wire(), d::subq_preset()?.wire());
    assert!(
        m::text_moderation_preset()?
            .quirks()
            .contains(&Quirk::ModerationCategoryVerdictsOnly)
    );
    assert_eq!(
        v::rerank_preset()?.wire(),
        v::cohere_rerank_preset()?.wire()
    );
    assert!(
        v::cohere_rerank_preset()?
            .quirks()
            .contains(&Quirk::RankingMeteredMetadata)
    );
    Ok(())
}

fn resolved(surface: &WirePreset<'_>, auth: AuthScheme, ep: Endpoint) -> Result<String> {
    let profile = surface.profile(auth)?;
    let model = ModelRef::new(profile.provider.clone(), "from-host".parse()?);
    Ok(profile
        .endpoint(&profile.endpoint_for(&model, ep)?)?
        .to_string())
}

#[test]
fn public_headers_do_not_carry_credentials_and_service_planes_are_distinct() -> Result<()> {
    use norte::{anthropic::presets as a, gemini::presets as g};
    let date = a::anthropic_preset()?;
    assert_eq!(
        date.default_headers().get("anthropic-version"),
        Some(&"2023-06-01")
    );
    assert_eq!(date.authentication(), &[PresetAuth::Header("x-api-key")]);
    assert!(!date.default_headers().contains_key("x-api-key"));
    assert!(date.profile(AuthScheme::bearer("fixture")).is_err());
    assert_eq!(
        a::anthropic_profile("fixture")?.headers,
        date.profile(AuthScheme::header("x-api-key", "fixture"))?
            .headers
    );
    let gemini = g::gemini_embeddings_preset()?;
    assert_eq!(gemini.wire(), g::gemini_preset()?.wire());
    assert_eq!(
        resolved(
            &gemini,
            AuthScheme::header("x-goog-api-key", "fixture"),
            Endpoint::Embedding
        )?,
        "https://generativelanguage.googleapis.com/v1beta/models/from-host:embedContent"
    );
    let live = g::gemini_live_preset()?;
    assert_eq!(live.authentication(), &[PresetAuth::Query("key")]);
    assert!(
        live.profile(AuthScheme::query("different", "fixture"))
            .is_err()
    );
    assert_eq!(
        resolved(
            &live,
            AuthScheme::query("key", "fixture"),
            Endpoint::Realtime
        )?,
        "https://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
    );
    let video = g::vertex_veo_preset("host-project", "us-central1")?;
    assert!(g::vertex_veo_preset("a/b", "us-central1").is_err());
    assert!(
        video
            .routes()
            .iter()
            .all(|r| r.operations().eq([Op::VideoGeneration, Op::VideoEditing]))
    );
    assert_eq!(
        resolved(
            &video,
            AuthScheme::bearer("fixture"),
            Endpoint::VideoOperation
        )?,
        "https://us-central1-aiplatform.googleapis.com/v1/projects/host-project/locations/us-central1/publishers/google/models/from-host:fetchPredictOperation"
    );
    let sound = norte::elevenlabs::presets::preset()?;
    assert_eq!(
        resolved(
            &sound,
            AuthScheme::header("xi-api-key", "fixture"),
            Endpoint::AudioGeneration
        )?,
        "https://api.elevenlabs.io/v1/sound-generation"
    );
    Ok(())
}
