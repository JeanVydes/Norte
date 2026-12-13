//! SystemOne decision snapshot protocol.
use norte_core::decision::validation as encode;
use norte_http::ported::binding::JsonBinding;
mod question;
use norte_core::{Result, decision::DecisionRequest};
use std::collections::BTreeMap;
mod limits;
pub use limits::{DecisionLimits, ImageLimits};
#[derive(serde::Serialize)]
struct Snapshot<'a> {
    model: &'a str,
    #[serde(serialize_with = "serialize_state")]
    state: encode::EvidenceRef<'a>,
    questions: BTreeMap<&'a str, question::NativeQuestion<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<Image<'a>>,
}
fn serialize_state<S: serde::Serializer>(
    state: &encode::EvidenceRef<'_>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    match state {
        encode::EvidenceRef::Text(text) => serializer.serialize_str(text),
        encode::EvidenceRef::Structured(raw) => serde::Serialize::serialize(raw, serializer),
    }
}
#[derive(serde::Serialize)]
struct Image<'a> {
    #[serde(rename = "mediaType")]
    media_type: &'a str,
    base64: String,
}
fn request<'a>(
    b: &'a JsonBinding,
    r: &'a DecisionRequest,
    limits: &DecisionLimits,
) -> Result<Snapshot<'a>> {
    encode::check_questions(b.byte_limit(), r, limits.questions)?;
    let mut questions = BTreeMap::new();
    for (name, q) in r.questions() {
        if name.trim().is_empty()
            || name.chars().count() > limits.name_chars
            || (limits.strict_names
                && (q.instructions.trim().is_empty()
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))))
        {
            return Err(encode::invalid(
                "invalid decision question name or instructions",
            ));
        }
        questions.insert(name.as_str(), question::encode(b, q, limits)?);
    }
    let mut images = Vec::new();
    let mut total = 0usize;
    for m in r.media() {
        let cap = limits
            .images
            .ok_or_else(|| b.unsupported("image evidence"))?;
        if r.media().len() > cap.count {
            return Err(encode::invalid("too many decision images"));
        }
        if m.kind != MediaKind::Image
            || !matches!(m.mime.as_str(), "image/jpeg" | "image/png" | "image/webp")
        {
            return Err(b.unsupported("decision image format"));
        }
        let MediaSource::Inline(bytes) = &m.source else {
            return Err(b.unsupported("inline image bytes required"));
        };
        if bytes.is_empty() {
            return Err(encode::invalid("empty image"));
        }
        total = total.saturating_add(bytes.len());
        bound(bytes.len(), cap.each)?;
        bound(total, b.byte_limit().min(cap.total))?;
        images.push(Image {
            media_type: m.mime.as_str(),
            base64: norte_core::wire::base64_encode(bytes),
        });
    }
    Ok(Snapshot {
        model: b.reference().model.as_str(),
        state: encode::evidence(b.byte_limit(), r)?,
        questions,
        images,
    })
}
use norte_core::{MediaKind, MediaSource};
use norte_http::ported::binding::bound;
/// Native decision adapter using a host-configured endpoint.
pub struct SystemOneDecision(JsonBinding, DecisionLimits);
impl SystemOneDecision {
    /// Bind the native decision endpoint.
    /// # Errors
    /// Fails if the profile has no matching endpoint.
    pub fn new(binding: JsonBinding, limits: DecisionLimits) -> Result<Self> {
        binding.check_wire_family(&[crate::WIRE_DECISIONS])?;
        binding.check(norte_http::Endpoint::Decision)?;
        if limits.questions == 0
            || limits.name_chars == 0
            || limits.choices.is_empty()
            || *limits.choices.start() == 0
            || limits.levels < 2
        {
            return Err(encode::invalid("invalid System One limits"));
        }
        Ok(Self(binding, limits))
    }
}
#[async_trait::async_trait]
impl norte_core::decision::DecisionModel for SystemOneDecision {
    fn reference(&self) -> &norte_core::ModelRef {
        self.0.reference()
    }
    async fn decide(&self, r: DecisionRequest) -> Result<norte_core::decision::DecisionResponse> {
        let body = request(&self.0, &r, &self.1)?;
        let raw: envelope::Envelope = self
            .0
            .post(norte_http::Endpoint::Decision, &body, self.0.byte_limit())
            .await?;
        raw.finish(&r)
    }
}

mod answers;
mod envelope;
