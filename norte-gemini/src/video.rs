//! Cloud Veo predictLongRunning and fetchPredictOperation, not the Gemini Developer API.
//! Output stays in host-selected Cloud Storage. Deleting a file is not job cancellation.
//! [Cloud protocol and storage semantics](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/video/extend-videos).
//! The caller controls its OAuth token, project, output directory, polling cadence, and artifact download.
//! An unfinished native operation does not prove that rendering has started.
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, ModelRef, Result,
    operation::{InferenceOperation, JobPhase, JobRef},
    video::{VideoCondition, VideoJobs, VideoRequest, VideoSnapshot},
};
use norte_http::{Endpoint, HttpRequest, HttpTransport, VendorProfile, ported::PortedClient};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
mod rendering;
mod storage;
pub use rendering::VeoRendering;
use storage::gcs;
pub(crate) use storage::valid_segment;

/// A Cloud model bound to its own project, location, publisher and host-supplied OAuth profile.
pub struct CloudVeo {
    model: ModelRef,
    profile: VendorProfile,
    client: PortedClient,
    resource: String,
    rendering: VeoRendering,
}
impl CloudVeo {
    /// The two endpoints are explicitly configured on the profile. Resource names
    /// in every response must belong to this project, location, publisher and model.
    ///
    /// # Errors
    /// Rejects invalid resource segments, missing endpoints and a model from a different provider.
    pub fn new(
        model: ModelRef,
        profile: VendorProfile,
        transport: Arc<dyn HttpTransport>,
        project: &str,
        location: &str,
    ) -> Result<Self> {
        if model.provider != profile.provider
            || ![project, location, model.model.as_str()]
                .into_iter()
                .all(valid_segment)
        {
            return Err(Error::InvalidInput("invalid Cloud Veo scope".into()));
        }
        let resource = format!(
            "projects/{project}/locations/{location}/publishers/google/models/{}",
            model.model
        );
        profile.validate_quirks(|_| false)?;
        for ep in [Endpoint::VideoGeneration, Endpoint::VideoOperation] {
            profile.endpoint_for(&model, ep)?;
        }
        Ok(Self {
            model,
            profile,
            client: PortedClient::new(transport),
            resource,
            rendering: VeoRendering::default(),
        })
    }
    /// Declare which native render settings were enabled on the bound model.
    #[must_use]
    pub fn with_rendering(mut self, rendering: VeoRendering) -> Self {
        self.rendering = rendering;
        self
    }
    fn id(&self, name: &str) -> Result<()> {
        if name
            .strip_prefix(&self.resource)
            .and_then(|s| s.strip_prefix("/operations/"))
            .is_some_and(valid_segment)
        {
            Ok(())
        } else {
            Err(Error::InvalidInput(
                "unexpected video operation name".into(),
            ))
        }
    }
    async fn call(
        &self,
        ep: Endpoint,
        body: &impl Serialize,
        op: InferenceOperation,
        expected: Option<&JobRef>,
    ) -> Result<VideoSnapshot> {
        let path = self.profile.endpoint_for(&self.model, ep)?;
        let reply: Reply = self
            .client
            .send_dto(HttpRequest::post_json(&self.profile, &path, body)?)
            .await?;
        self.id(&reply.name)?;
        let job = JobRef::new(
            op,
            self.model.provider.clone(),
            Some(self.resource.clone()),
            reply.name,
        )?;
        if expected.is_some_and(|reference| reference != &job) {
            return Err(Error::Codec("video reply identifier mismatch".into()));
        }
        let (phase, videos, filtered, error_code) = match (reply.done, reply.response, reply.error)
        {
            (false, None, None) => (None, Vec::new(), None, None),
            (true, None, Some(error)) => {
                (Some(JobPhase::Failed), Vec::new(), None, Some(error.code))
            }
            (true, Some(output), None) => {
                let videos = output
                    .videos
                    .into_iter()
                    .map(|v| {
                        if v.mime_type != "video/mp4" {
                            return Err(Error::Codec("unexpected Veo video type".into()));
                        }
                        gcs(&v.gcs_uri)?;
                        Ok(MediaPart::new(
                            MediaKind::Video,
                            MediaSource::Url(v.gcs_uri),
                            MimeType::new(v.mime_type)?,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                if videos.is_empty() && output.rai_media_filtered_count.unwrap_or(0) == 0 {
                    return Err(Error::Codec("no completed or filtered videos".into()));
                }
                (
                    Some(JobPhase::Succeeded),
                    videos,
                    output.rai_media_filtered_count,
                    None,
                )
            }
            _ => return Err(Error::Codec("inconsistent video operation state".into())),
        };
        Ok(VideoSnapshot {
            job,
            phase,
            videos,
            filtered,
            error_code,
        })
    }
}

#[derive(Deserialize)]
struct Reply {
    name: String,
    #[serde(default)]
    done: bool,
    response: Option<Output>,
    error: Option<Failure>,
}
#[derive(Deserialize)]
struct Failure {
    code: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Output {
    #[serde(default)]
    videos: Vec<Clip>,
    rai_media_filtered_count: Option<u32>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Clip {
    gcs_uri: String,
    mime_type: String,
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
        if input.model != self.model || input.prompt.trim().is_empty() {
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
            &self.model,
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
        job.validate_owner(op, &self.model.provider, Some(&self.resource))?;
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
