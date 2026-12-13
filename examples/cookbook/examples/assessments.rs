//! Native classification and moderation remain separate provider operations.
//!
//! ```sh
//! MISTRAL_API_KEY=... MISTRAL_CLASSIFIER_MODEL=... MISTRAL_MODERATOR_MODEL=... \\
//! OPENAI_API_KEY=... OPENAI_MODERATION_MODEL=... \\
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example assessments
//! ```

use std::error::Error;

use norte::classification::{ClassificationInput, Classifier};
use norte::http::ported::binding::JsonBinding;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::moderation::{ModerationInput, Moderator};
use norte::{Message, ModelId, ModelRef, ProviderId};

fn binding(profile: VendorProfile, model: ModelRef) -> Result<JsonBinding, Box<dyn Error>> {
    let service = ServiceBinding::builder(profile).build()?;
    let model = service.bind_reference(model)?;
    let bytes = std::num::NonZeroUsize::new(64 * 1024).ok_or("non-zero request budget")?;
    Ok(JsonBinding::new(model, bytes))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let key = std::env::var("MISTRAL_API_KEY")?;
    let classifier_ref = ModelRef::new(
        ProviderId::new("mistral")?,
        ModelId::new(std::env::var("MISTRAL_CLASSIFIER_MODEL")?)?,
    );
    let classifier_profile = VendorProfile::builder()
        .provider(classifier_ref.provider.clone())
        .wire(norte::mistral::WIRE_CLASSIFICATION)
        .base_url("https://api.mistral.ai/v1")
        .endpoint(Endpoint::Classification, "classifications")
        .auth(AuthScheme::bearer(key.clone()))
        .build()?;
    let classifier = norte::mistral::classification::MistralClassifier::new(binding(
        classifier_profile,
        classifier_ref,
    )?)?;
    let samples = vec![
        "The package arrived sealed and undamaged.".to_owned(),
        "The package was empty and its seal was broken.".to_owned(),
    ];
    let labels = classifier
        .classify(ClassificationInput::Texts(&samples))
        .await?;
    for (index, targets) in labels.results.iter().enumerate() {
        println!("classification sample {index}: {targets:?}");
    }
    println!("classification usage: {:?}", labels.usage);

    let moderation_ref = ModelRef::new(
        ProviderId::new("mistral")?,
        ModelId::new(std::env::var("MISTRAL_MODERATOR_MODEL")?)?,
    );
    let moderation_profile = VendorProfile::builder()
        .provider(moderation_ref.provider.clone())
        .wire(norte::mistral::WIRE_MODERATION)
        .base_url("https://api.mistral.ai/v1")
        .endpoint(Endpoint::ChatModeration, "chat/moderations")
        .auth(AuthScheme::bearer(key))
        .build()?;
    let moderator = norte::mistral::moderation::ChatModerator::new(binding(
        moderation_profile,
        moderation_ref,
    )?)?;
    let moderated = moderator
        .moderate(ModerationInput::Chats(vec![vec![Message::user(
            "A synthetic example requesting a safe moderation assessment.",
        )]]))
        .await?;
    for assessment in moderated.results {
        println!(
            "moderation flagged={:?} native_categories={:?} native_scores={:?}",
            assessment.flagged, assessment.categories, assessment.scores
        );
    }
    println!("moderation usage: {:?}", moderated.usage);

    let openai_ref = ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new(std::env::var("OPENAI_MODERATION_MODEL")?)?,
    );
    let openai_profile = VendorProfile::builder()
        .provider(openai_ref.provider.clone())
        .wire("openai.moderations")
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Moderation, "moderations")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let openai =
        norte::openai::moderation::OpenAiModerator::new(binding(openai_profile, openai_ref)?)?;
    let assessed = openai
        .moderate(ModerationInput::Texts(vec![
            "A benign synthetic sample for a moderation endpoint.".into(),
        ]))
        .await?;
    for result in assessed.results {
        println!(
            "OpenAI moderation flagged={:?} native_categories={:?} native_scores={:?}",
            result.flagged, result.categories, result.scores
        );
    }
    Ok(())
}
