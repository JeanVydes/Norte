//! Inspect a built-in one-pixel PNG on an image-capable Chat Completions model.
//! The wire encodes the PNG inline; no file upload or blob store is involved.

use std::{env, error::Error};

use base64::Engine as _;
use futures_util::StreamExt;
use norte::http::{AuthScheme, VendorProfile, WireAdapter as _};
use norte::openai::{OpenAiChat, WIRE_CHAT, openai_endpoints};
use norte::{
    Capabilities, MediaKind, MediaPart, MediaSource, Message, MimeType, Modality, Model, ModelRef,
    ModelRequest, Part, Role, StreamEvent, StreamingGranularity, TextPart, Usage,
};

/// A 1×1 PNG: the smallest thing that is still a real image.
const ONE_PIXEL_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(ONE_PIXEL_PNG)?;

    let reference = ModelRef::new("deployment".parse()?, env::var("NORTE_MODEL")?.parse()?);
    let profile = VendorProfile::new(
        reference.provider.clone(),
        WIRE_CHAT.parse()?,
        &env::var("NORTE_BASE_URL")?,
    )?
    .with_endpoints(openai_endpoints())
    .with_auth(AuthScheme::bearer(env::var("NORTE_API_KEY")?));
    let model = OpenAiChat::new(
        reference,
        profile,
        Capabilities::builder()
            // Both directions: this recipe sends an image and asks about it.
            .input(Modality::Text)
            .input(Modality::Image)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .build(),
    )?;

    // `Inline` keeps the bytes in the request. `Blob` would name a
    // content-addressed store instead, `Url` a location the provider fetches,
    // and `ProviderFile` one it already holds.
    let picture = Part::Media(MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(bytes),
        MimeType::new("image/png")?,
    ));

    let mut stream = model
        .stream(ModelRequest::new(
            model.reference().clone(),
            vec![
                Message::system("Answer in one short sentence."),
                Message::new(
                    Role::User,
                    vec![
                        picture,
                        Part::Text(TextPart::new("What colour is this pixel?")),
                    ],
                ),
            ],
        ))
        .await?;

    // The provider counts the tokens; the recipe only reads what it reports.
    let mut usage = Usage::default();
    while let Some(event) = stream.next().await {
        match event? {
            // `StreamEvent` is what the wire produced. There is no session, no
            // commit and no `EngineEvent` here: those belong to a runtime.
            StreamEvent::TextDelta { text, .. } => print!("{text}"),
            StreamEvent::Usage(reported) => usage = reported,
            _ => {}
        }
    }
    // A provider reports what it counts, and a field it omits stays `None`
    // rather than becoming a zero nobody measured.
    println!(
        "\n\ninput {} · output {}",
        usage
            .input_tokens
            .map_or_else(|| "not reported".to_owned(), |n| n.to_string()),
        usage
            .output_tokens
            .map_or_else(|| "not reported".to_owned(), |n| n.to_string())
    );

    Ok(())
}
