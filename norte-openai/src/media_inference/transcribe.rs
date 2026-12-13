//! Native language-preserving transcription or audio-to-English translation.
use super::{MediaFeature, MediaUsage, OpenAiMediaInference, file, input_text, text};
use norte_core::speech::{
    RecognitionTask, SpeechRecognizer, TimedText, Transcript, TranscriptTiming,
    TranscriptionRequest,
};
use norte_core::{Error, MediaKind, Result};
use norte_http::{Endpoint, HttpMethod, HttpRequest, port::Body};
use serde::Deserialize;

use std::time::Duration;

#[derive(Deserialize)]
struct TextResponse {
    text: String,
    language: Option<String>,
    usage: Option<MediaUsage>,
    words: Option<Vec<Word>>,
    segments: Option<Vec<Segment>>,
}
#[derive(Deserialize)]
struct Word {
    #[serde(rename = "word")]
    text: String,
    start: f64,
    end: f64,
}
#[derive(Deserialize)]
struct Segment {
    text: String,
    start: f64,
    end: f64,
}
fn timed(text: String, start: f64, end: f64) -> Result<TimedText> {
    let to_time = |v| {
        Duration::try_from_secs_f64(v).map_err(|_| Error::Codec("invalid transcript offset".into()))
    };
    let (start, end) = (to_time(start)?, to_time(end)?);
    if start > end {
        return Err(Error::Codec("transcript end precedes its start".into()));
    }
    Ok(TimedText { text, start, end })
}

#[async_trait::async_trait]
impl SpeechRecognizer for OpenAiMediaInference {
    async fn transcribe(&self, input: TranscriptionRequest) -> Result<Transcript> {
        let (endpoint, timing, language) = match input.task {
            RecognitionTask::Transcribe { language, timing } => {
                (Endpoint::SpeechRecognition, timing, language)
            }
            RecognitionTask::TranslateToEnglish => {
                self.require(MediaFeature::EnglishTranslation)?;
                (Endpoint::SpeechTranslation, TranscriptTiming::None, None)
            }
        };
        let path = self.path(&input.model, endpoint)?;
        let mut fields = vec![text("model", input.model.model.to_string())];
        let need_words = matches!(
            timing,
            TranscriptTiming::Words | TranscriptTiming::WordsAndSegments
        );
        let need_segments = matches!(
            timing,
            TranscriptTiming::Segments | TranscriptTiming::WordsAndSegments
        );
        let format = if timing == TranscriptTiming::None {
            "json"
        } else {
            self.require(MediaFeature::TranscriptTimestamps)?;
            if need_words {
                fields.push(text("timestamp_granularities[]", "word".into()));
            }
            if need_segments {
                fields.push(text("timestamp_granularities[]", "segment".into()));
            }
            "verbose_json"
        };
        fields.push(text("response_format", format.into()));
        fields.push(
            file(
                &input.model,
                "file",
                input.audio,
                MediaKind::Audio,
                25 * 1024 * 1024,
            )?
            .0,
        );
        for (name, hint) in [("language", language), ("prompt", input.prompt)] {
            if let Some(hint) = hint {
                input_text(&hint)?;
                fields.push(text(name, hint));
            }
        }
        let request = HttpRequest::on(self.binding.profile(), HttpMethod::Post, &path)?
            .with_body(Body::Multipart(fields));
        let answer: TextResponse = self.client.send_dto(request).await?;
        if (need_words && answer.words.is_none()) || (need_segments && answer.segments.is_none()) {
            return Err(Error::Codec(
                "requested transcript timestamps are missing".into(),
            ));
        }
        Ok(Transcript {
            text: answer.text,
            language: answer.language,
            usage: answer.usage.map(Into::into),
            words: answer
                .words
                .map(|items| {
                    items
                        .into_iter()
                        .map(|w| timed(w.text, w.start, w.end))
                        .collect::<Result<_>>()
                })
                .transpose()?,
            segments: answer
                .segments
                .map(|items| {
                    items
                        .into_iter()
                        .map(|s| timed(s.text, s.start, s.end))
                        .collect::<Result<_>>()
                })
                .transpose()?,
        })
    }
}
