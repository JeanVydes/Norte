//! Controls on the Cloud predict-long-running wire, gated by the deployment
//! rather than a baked-in list of model names.
//! [Native controls](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/video/generate-videos-from-references).
use norte_core::{
    Error, ModelRef, Result,
    video::{VideoAspect, VideoHeight, VideoRendering},
};
use serde::Serialize;
use std::{collections::BTreeSet, num::NonZeroU8};

/// Optional controls explicitly enabled for a host-selected video deployment.
/// Empty capabilities allow one output with default timing, dimensions and audio.
#[derive(Default)]
pub struct VeoRendering {
    /// Durations in integral seconds allowed for this deployment.
    pub durations: BTreeSet<NonZeroU8>,
    /// Advertised render heights.
    pub heights: BTreeSet<VideoHeight>,
    /// Advertised aspects.
    pub aspects: BTreeSet<VideoAspect>,
    /// Upper bound for independent outputs (this native wire allows at most four).
    pub max_samples: Option<NonZeroU8>,
    /// Explicit native seed conditioning.
    pub seed: bool,
    /// Explicit native soundtrack generation.
    pub audio: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Parameters<'a> {
    storage_uri: &'a str,
    sample_count: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_seconds: Option<NonZeroU8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    aspect_ratio: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolution: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generate_audio: Option<bool>,
}
impl VeoRendering {
    pub(super) fn encode<'a>(
        &self,
        model: &ModelRef,
        request: &VideoRendering,
        storage: &'a str,
        extension: bool,
    ) -> Result<Parameters<'a>> {
        let unavailable = |field: &str| Error::Capability {
            model: model.clone(),
            feature: format!("video rendering: {field}"),
        };
        let count = request.count.map_or(1, NonZeroU8::get);
        if count > self.max_samples.map_or(1, NonZeroU8::get).min(4) {
            return Err(unavailable("count"));
        }
        if request
            .duration_seconds
            .is_some_and(|s| extension || !self.durations.contains(&s))
        {
            return Err(unavailable("duration"));
        }
        if request.aspect.is_some_and(|s| !self.aspects.contains(&s)) {
            return Err(unavailable("aspect ratio"));
        }
        if request.height.is_some_and(|s| !self.heights.contains(&s)) {
            return Err(unavailable("resolution"));
        }
        if request.seed.is_some() && (!self.seed || extension) {
            return Err(unavailable("seed"));
        }
        if request.generate_audio.is_some() && (!self.audio || extension) {
            return Err(unavailable("audio"));
        }
        Ok(Parameters {
            storage_uri: storage,
            sample_count: count,
            duration_seconds: request.duration_seconds,
            aspect_ratio: request.aspect.map(|a| match a {
                VideoAspect::Landscape => "16:9",
                VideoAspect::Portrait => "9:16",
            }),
            resolution: request.height.map(|h| match h {
                VideoHeight::Hd720 => "720p",
                VideoHeight::Hd1080 => "1080p",
                VideoHeight::Uhd2160 => "4k",
            }),
            seed: request.seed,
            generate_audio: request.generate_audio,
        })
    }
}
