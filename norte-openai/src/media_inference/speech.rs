//! Native speech synthesis: an owned byte stream or a bounded collected artifact.
use super::{MediaFeature, OpenAiMediaInference, input_text};
use futures_util::{StreamExt, stream};
use norte_core::{
    Error, FileDownload, MediaKind, MediaPart, MediaSource, MimeType, Result,
    speech::{SpeechEncoding, SpeechRequest, SpeechStream, SpeechSynthesizer},
};
use norte_http::{
    Endpoint,
    ported::{MAX_RESPONSE_BYTES, check_status},
};
use serde::Serialize;
#[derive(Serialize)]
struct Synthesis<'a> {
    model: &'a str,
    input: &'a str,
    voice: &'a str,
    response_format: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<&'a str>,
}

use std::num::NonZeroUsize;

#[async_trait::async_trait]
impl SpeechStream for OpenAiMediaInference {
    async fn stream_speech(
        &self,
        input: SpeechRequest,
        max_bytes: NonZeroUsize,
    ) -> Result<FileDownload> {
        input_text(&input.text)?;
        input_text(&input.voice)?;
        let (encoding, mime) = match input.format {
            SpeechEncoding::Mp3 => ("mp3", "audio/mpeg"),
            SpeechEncoding::Wav => ("wav", "audio/wav"),
            SpeechEncoding::Flac => ("flac", "audio/flac"),
        };
        if let Some(style) = &input.instructions {
            self.require(MediaFeature::SpeechInstructions)?;
            input_text(style)?;
        }
        let body = Synthesis {
            model: input.model.model.as_str(),
            input: &input.text,
            voice: &input.voice,
            response_format: encoding,
            instructions: input.instructions.as_deref(),
        };
        let mut request = self.post(&input.model, Endpoint::SpeechSynthesis, &body)?;
        mime.clone_into(&mut request.accept);
        let response = check_status(self.client.transport().send(request).await?).await?;
        if response.head.status != 200 {
            return Err(Error::Codec(
                "expected complete media response with HTTP 200".into(),
            ));
        }
        if response
            .head
            .headers
            .get("content-type")
            .and_then(|h| h.split(';').next())
            .is_some_and(|ct| {
                !ct.eq_ignore_ascii_case(mime)
                    && !ct.eq_ignore_ascii_case("application/octet-stream")
            })
        {
            return Err(Error::Codec("incompatible speech content type".into()));
        }

        let limit = max_bytes.get();
        let length = response
            .head
            .header("content-length")
            .map(|v| {
                v.parse::<u64>()
                    .map_err(|_| Error::Codec("invalid speech content length".into()))
            })
            .transpose()?;
        if length.is_some_and(|n| usize::try_from(n).map_or(true, |n| n > limit)) {
            return Err(Error::LimitExceeded {
                what: "speech output bytes".into(),
                limit,
            });
        }
        let body = stream::try_unfold(
            (response.body, 0usize),
            move |(mut body, seen)| async move {
                match body.next().await.transpose()? {
                    Some(chunk) => {
                        let next = seen
                            .checked_add(chunk.len())
                            .filter(|n| *n <= limit)
                            .ok_or_else(|| Error::LimitExceeded {
                                what: "speech output bytes".into(),
                                limit,
                            })?;
                        if length.is_some_and(|n| u64::try_from(next).map_or(true, |n2| n2 > n)) {
                            return Err(Error::Codec(
                                "speech body exceeded declared length".into(),
                            ));
                        }
                        Ok(Some((chunk, (body, next))))
                    }
                    None if seen == 0 || length.is_some_and(|n| u64::try_from(seen) != Ok(n)) => {
                        Err(Error::Codec("empty or incomplete speech body".into()))
                    }
                    None => Ok(None),
                }
            },
        );
        Ok(FileDownload {
            mime: Some(MimeType::new(mime)?),
            content_length: length,
            headers: response.head.headers,
            body: Box::pin(body),
        })
    }
}

#[async_trait::async_trait]
impl SpeechSynthesizer for OpenAiMediaInference {
    async fn synthesize(&self, input: SpeechRequest) -> Result<MediaPart> {
        let limit = NonZeroUsize::new(MAX_RESPONSE_BYTES)
            .ok_or_else(|| Error::InvalidInput("zero speech output limit".into()))?;
        let download = self.stream_speech(input, limit).await?;
        let mime = download
            .mime
            .clone()
            .ok_or_else(|| Error::Codec("missing speech media type".into()))?;
        Ok(MediaPart::new(
            MediaKind::Audio,
            MediaSource::Inline(download.collect_with_limit(limit.get()).await?),
            mime,
        ))
    }
}
