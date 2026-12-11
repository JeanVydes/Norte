//! A picture out: what a model produces, and where those bytes go.
//!
//! A generation that is not text arrives as `Part::Media` on the folded result —
//! the stream carries it as `MediaStart`/`MediaChunk` first, and the accumulator
//! assembles those into one part. No engine is involved: this is the `Model`
//! port and the accumulator it feeds.
//!
//! The bytes come back as `MediaSource::Inline` unless a blob store was given,
//! in which case the adapter writes them there and the part names a `BlobId`.
//! Either way the recipe decides what lands on disk.
//!
//! ```sh
//! cargo run -p norte-cookbook --example image-out
//! ```

use std::error::Error;
use std::fs;

use futures_util::StreamExt;
use norte::http::{AuthScheme, VendorProfile, WireAdapter as _};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{
    Capabilities, MediaSource, Message, Modality, Model, ModelRequest, Part, StreamAccumulator,
    StreamEvent, StreamLimits, StreamingGranularity,
};

/// The endpoint, model and key this recipe talks to, spelled out so the file
/// can be copied and run without setting anything in the environment. A real
/// host reads them from its own configuration; a placeholder key is what a
/// recipe can ship, and the provider answers it with an authentication error.
const MODEL: &str = "openai/gpt-6.2-sol";
const ENDPOINT: &str = "https://openrouter.ai/api/v1";
const API_KEY: &str = "sk-or-REPLACE_ME";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = OpenAiChat::new(
        format!("openrouter/{MODEL}").parse()?,
        VendorProfile::new("openrouter".parse()?, WIRE_CHAT.parse()?, ENDPOINT)?
            .with_endpoints(norte::openai::presets::openai_chat_preset()?.endpoints())
            .with_auth(AuthScheme::bearer(API_KEY)),
        Capabilities::builder()
            .input(Modality::Text)
            // The declaration has to say the model produces images, or the
            // adapter refuses the request instead of dropping the part.
            .output(Modality::Text)
            .output(Modality::Image)
            .streaming(StreamingGranularity::Delta)
            .build(),
    )?;

    let mut stream = model
        .stream(ModelRequest::new(
            model.reference().clone(),
            vec![Message::user(
                "Draw a 64 by 64 image: a red circle on a white background.",
            )],
        ))
        .await?;

    // Folds the deltas into parts, the way a runtime does. Media arrives in
    // chunks, so it is assembled rather than printed as it lands.
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    while let Some(event) = stream.next().await {
        let event: StreamEvent = event?;
        if let StreamEvent::TextDelta { text, .. } = &event {
            print!("{text}");
        }
        // `apply` returns the part an event completed, if it completed one.
        accumulator.apply(event)?;
    }
    let folded = accumulator.finish()?;

    let mut saved = 0;
    for part in &folded.parts {
        let Part::Media(media) = part else { continue };
        match &media.source {
            MediaSource::Inline(bytes) => {
                // `MimeType` has no extension helper: the shape of a name is the
                // host's business, so the recipe picks its own suffix.
                let suffix = if media.mime.to_string().ends_with("png") {
                    "png"
                } else {
                    "img"
                };
                let path = format!("out-{saved}.{suffix}");
                fs::write(&path, bytes)?;
                println!("wrote {path} ({} bytes, {})", bytes.len(), media.mime);
                saved += 1;
            }
            // With a blob store wired in, the part names an id instead and the
            // bytes are read back from it. Where media is stored is the host's
            // decision, not the recipe's.
            other => println!("media held elsewhere: {other:?}"),
        }
    }

    if saved == 0 {
        println!("the model produced no image this time");
    }
    println!(
        "stopped: {:?} · {} in · {} out",
        folded.finish_reason,
        folded.usage.input_tokens.unwrap_or(0),
        folded.usage.output_tokens.unwrap_or(0)
    );

    Ok(())
}
