//! Cloud Veo predictLongRunning and fetchPredictOperation, not the Gemini Developer API.
//! Output stays in host-selected Cloud Storage. Deleting a file is not job cancellation.
//! [Cloud protocol and storage semantics](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/video/extend-videos).
//! The caller controls its OAuth token, project, output directory, polling cadence, and artifact download.
//! An unfinished native operation does not prove that rendering has started.
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, Result,
    operation::{InferenceOperation, JobPhase, JobRef},
    video::VideoSnapshot,
};
use norte_http::{Endpoint, HttpRequest, ModelBinding, ported::PortedClient};
use serde::Serialize;
mod jobs;
mod rendering;
mod storage;
use jobs::Reply;
pub use rendering::VeoRendering;
use storage::{gcs, valid_segment};

/// A Cloud model bound to its own project, location, publisher and host-supplied OAuth profile.
pub struct CloudVeo {
    binding: ModelBinding,
    client: PortedClient,
    resource: String,
    rendering: VeoRendering,
}
impl CloudVeo {
    /// Starts host-local Cloud Veo job configuration for a bound model.
    #[must_use]
    pub fn builder(binding: ModelBinding) -> CloudVeoBuilder {
        CloudVeoBuilder {
            binding,
            project: None,
            location: None,
            rendering: VeoRendering::default(),
        }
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
        let path = self
            .binding
            .profile()
            .endpoint_for(self.binding.reference(), ep)?;
        let reply: Reply = self
            .client
            .send_dto(HttpRequest::post_json(self.binding.profile(), &path, body)?)
            .await?;
        self.id(&reply.name)?;
        let job = JobRef::new(
            op,
            self.binding.reference().provider.clone(),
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

/// Validates the model, project and location before creating a Cloud Veo port.
pub struct CloudVeoBuilder {
    binding: ModelBinding,
    project: Option<String>,
    location: Option<String>,
    rendering: VeoRendering,
}

impl CloudVeoBuilder {
    /// Selects the Cloud project that owns the video model deployment.
    #[must_use]
    pub fn project(mut self, project: impl Into<String>) -> Self {
        self.project = Some(project.into());
        self
    }

    /// Selects the Cloud location that owns the video model deployment.
    #[must_use]
    pub fn location(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// Declares native render settings supported by the selected deployment.
    #[must_use]
    pub fn rendering(mut self, rendering: VeoRendering) -> Self {
        self.rendering = rendering;
        self
    }

    /// Validates the scope and the deployment's configured job routes.
    ///
    /// # Errors
    /// Rejects missing or invalid project/location values, an incompatible wire family,
    /// unsupported quirks, or profiles without the two Cloud Veo routes.
    pub fn build(self) -> Result<CloudVeo> {
        let project = self
            .project
            .ok_or_else(|| Error::InvalidInput("Cloud Veo requires a project".into()))?;
        let location = self
            .location
            .ok_or_else(|| Error::InvalidInput("Cloud Veo requires a location".into()))?;
        if ![
            project.as_str(),
            location.as_str(),
            self.binding.reference().model.as_str(),
        ]
        .into_iter()
        .all(valid_segment)
        {
            return Err(Error::InvalidInput("invalid Cloud Veo scope".into()));
        }
        let resource = format!(
            "projects/{project}/locations/{location}/publishers/google/models/{}",
            self.binding.reference().model
        );
        self.binding
            .profile()
            .validate_wire_family(&[crate::WIRE_CLOUD_VEO])?;
        self.binding.profile().validate_quirks(|_| false)?;
        for endpoint in [Endpoint::VideoGeneration, Endpoint::VideoOperation] {
            self.binding
                .profile()
                .endpoint_for(self.binding.reference(), endpoint)?;
        }
        let client = PortedClient::new(self.binding.transport().clone());
        Ok(CloudVeo {
            binding: self.binding,
            client,
            resource,
            rendering: self.rendering,
        })
    }
}
