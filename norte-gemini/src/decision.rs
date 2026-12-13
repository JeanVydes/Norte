//! Gemini native decision content, request-level safety feedback, and model resource identity.
use norte_core::decision::validation::{invalid, question_bytes};
use norte_http::ported::binding::JsonBinding;
mod question;
use norte_core::{
    MediaKind, MediaSource, Result,
    decision::{DecisionRequest, Evidence},
};
use std::collections::BTreeMap;

#[derive(serde::Serialize)]
struct Snapshot<'a> {
    model: String,
    input: Input<'a>,
    questions: BTreeMap<&'a str, question::NativeQuestion<'a>>,
}
#[derive(serde::Serialize)]
#[serde(untagged)]
enum Input<'a> {
    Text(&'a str),
    Parts(Vec<Content<'a>>),
}
#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Content<'a> {
    Text { text: &'a str },
    Image(Media<'a>),
    Audio(Media<'a>),
    Video(Media<'a>),
    Document(Media<'a>),
}
#[derive(serde::Serialize)]
struct Media<'a> {
    mime_type: &'a str,
    #[serde(flatten)]
    source: Source<'a>,
}
#[derive(serde::Serialize)]
#[serde(untagged)]
enum Source<'a> {
    Inline { data: String },
    Uri { uri: &'a str },
}
fn request<'a>(b: &JsonBinding, r: &'a DecisionRequest) -> Result<Snapshot<'a>> {
    norte_core::decision::validation::check_questions(b.byte_limit(), r, 1000)?;
    let Evidence::Text(text) = r.state() else {
        return Err(b.unsupported("structured decision evidence"));
    };
    b.bound(text.len())?;
    let mut total = text.len();
    let input = if r.media().is_empty() {
        Input::Text(text)
    } else {
        let mut content = Vec::new();
        if !text.is_empty() {
            content.push(Content::Text { text });
        }
        for m in r.media() {
            total = total
                .saturating_add(m.inline_len())
                .saturating_add(match &m.source {
                    MediaSource::Url(s) => s.len(),
                    _ => 1,
                });
            b.bound(total)?;
            let data = Media {
                mime_type: m.mime.as_str(),
                source: match &m.source {
                    MediaSource::Inline(bytes) if !bytes.is_empty() => Source::Inline {
                        data: norte_core::wire::base64_encode(bytes),
                    },
                    MediaSource::Url(s)
                        if url::Url::parse(s).is_ok_and(|u| {
                            matches!(u.scheme(), "https" | "http" | "gs")
                                && u.host_str().is_some()
                                && u.username().is_empty()
                                && u.password().is_none()
                        }) =>
                    {
                        Source::Uri { uri: s }
                    }
                    _ => return Err(b.unsupported("decision media source")),
                },
            };
            content.push(match m.kind {
                MediaKind::Image => Content::Image(data),
                MediaKind::Audio => Content::Audio(data),
                MediaKind::Video => Content::Video(data),
                MediaKind::Document => Content::Document(data),
                _ => return Err(b.unsupported("decision media kind")),
            });
        }
        Input::Parts(content)
    };
    let mut questions = BTreeMap::new();
    for (name, q) in r.questions() {
        if name.trim() != name || name.chars().any(char::is_control) {
            return Err(invalid("invalid question name"));
        }
        total = total
            .saturating_add(name.len())
            .saturating_add(question_bytes(q));
        b.bound(total)?;
        questions.insert(name.as_str(), question::encode(b, q)?);
    }
    let id = b.reference().model.as_str();
    Ok(Snapshot {
        model: format!("models/{}", id.strip_prefix("models/").unwrap_or(id)),
        input,
        questions,
    })
}
/// Native decision adapter using a host-configured endpoint.
pub struct GeminiDecision(JsonBinding);
impl GeminiDecision {
    /// Bind the native decision endpoint.
    /// # Errors
    /// Fails if the profile has no matching endpoint.
    pub fn new(binding: JsonBinding) -> Result<Self> {
        binding.check_wire_family(&[crate::WIRE_DECISIONS])?;
        binding.check(norte_http::Endpoint::Decision)?;
        Ok(Self(binding))
    }
}
#[async_trait::async_trait]
impl norte_core::decision::DecisionModel for GeminiDecision {
    fn reference(&self) -> &norte_core::ModelRef {
        self.0.reference()
    }
    async fn decide(&self, r: DecisionRequest) -> Result<norte_core::decision::DecisionResponse> {
        let body = request(&self.0, &r)?;
        let raw: envelope::Envelope = self
            .0
            .post(norte_http::Endpoint::Decision, &body, self.0.byte_limit())
            .await?;
        raw.finish(&r)
    }
}

mod answers;
mod envelope;
