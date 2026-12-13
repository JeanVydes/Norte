//! Cloud Veo job request and response codecs.
use super::storage::gcs;
use super::{CloudVeo, rendering};
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, Result,
    operation::{InferenceOperation, JobRef},
    video::{VideoCondition, VideoJobs, VideoRequest, VideoSnapshot},
};
use norte_http::Endpoint;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub(super) struct Reply {
    pub(super) name: String,
    #[serde(default)]
    pub(super) done: bool,
    pub(super) response: Option<Output>,
    pub(super) error: Option<Failure>,
}
#[derive(Deserialize)]
pub(super) struct Failure {
    pub(super) code: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Output {
    #[serde(default)]
    pub(super) videos: Vec<Clip>,
    pub(super) rai_media_filtered_count: Option<u32>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Clip {
    pub(super) gcs_uri: String,
    pub(super) mime_type: String,
}

fn cloud_input(media: MediaPart, kind: MediaKind) -> Result<Clip> {
    if media.kind != kind
        || !matches!(
            (kind, media.mime.as_str()),
            (MediaKind::Image, "image/png" | "image/jpeg") | (MediaKind::Video, "video/mp4")
        )
    {
        return Err(Error::InvalidInput("unsupported Veo input media".into()));
    }
    let MediaSource::Url(uri) = media.source else {
        return Err(Error::InvalidInput(
            "Veo storage-backed input requires gs:// media".into(),
        ));
    };
    gcs(&uri)?;
    Ok(Clip {
        gcs_uri: uri,
        mime_type: media.mime.to_string(),
    })
}

#[derive(Serialize)]
struct Prediction<'a> {
    instances: [Instance<'a>; 1],
    parameters: rendering::Parameters<'a>,
}
#[derive(Serialize)]
struct Instance<'a> {
    prompt: &'a str,
    #[serde(flatten)]
    input: Condition,
}
#[derive(Serialize)]
#[serde(untagged)]
enum Condition {
    Text {},
    Image { image: Clip },
    Video { video: Clip },
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Fetch<'a> {
    operation_name: &'a str,
}

#[async_trait::async_trait]
impl VideoJobs for CloudVeo {
    async fn submit(&self, input: VideoRequest) -> Result<VideoSnapshot> {
        if input.model != *self.binding.reference() || input.prompt.trim().is_empty() {
            return Err(Error::InvalidInput("invalid video prompt or model".into()));
        }
        if input.prompt.len() > 128 * 1024 {
            return Err(Error::LimitExceeded {
                what: "video prompt bytes".into(),
                limit: 128 * 1024,
            });
        }
        let (condition, op) = match input.condition {
            VideoCondition::Text => (Condition::Text {}, InferenceOperation::VideoGeneration),
            VideoCondition::FirstFrame(image) => (
                Condition::Image {
                    image: cloud_input(image, MediaKind::Image)?,
                },
                InferenceOperation::VideoGeneration,
            ),
            VideoCondition::Extend(video) => (
                Condition::Video {
                    video: cloud_input(video, MediaKind::Video)?,
                },
                InferenceOperation::VideoEditing,
            ),
        };
        let params = self.rendering.encode(
            self.binding.reference(),
            &input.rendering,
            gcs(&input.destination)?,
            op == InferenceOperation::VideoEditing,
        )?;
        self.call(
            Endpoint::VideoGeneration,
            &Prediction {
                instances: [Instance {
                    prompt: &input.prompt,
                    input: condition,
                }],
                parameters: params,
            },
            op,
            None,
        )
        .await
    }

    async fn retrieve(&self, job: &JobRef) -> Result<VideoSnapshot> {
        let op = job.operation();
        if !matches!(
            op,
            InferenceOperation::VideoGeneration | InferenceOperation::VideoEditing
        ) {
            return Err(Error::InvalidInput("not a video operation".into()));
        }
        job.validate_owner(op, &self.binding.reference().provider, Some(&self.resource))?;
        self.id(job.id())?;
        self.call(
            Endpoint::VideoOperation,
            &Fetch {
                operation_name: job.id(),
            },
            op,
            Some(job),
        )
        .await
    }
}
