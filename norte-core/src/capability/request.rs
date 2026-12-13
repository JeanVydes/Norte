//! Validating a request against what the model declares.
//!
//! A request is checked once, at the boundary, before any adapter sees it:
//! every feature, parameter value and part it asks for must be one the model
//! says it supports, so an adapter never has to guess whether a field is legal.

use std::collections::BTreeMap;

use super::{GenerationCapabilities, Modality};
use crate::domain::part::Part;
use crate::error::{Error, Result};
use crate::id::ModelRef;
use crate::model::ModelRequest;

impl GenerationCapabilities {
    /// Validates the effective request before passing it to the wire adapter.
    ///
    /// # Errors
    ///
    /// Returns an error if a requested feature, parameter value, or part is unsupported.
    pub fn check_request(&self, model: &ModelRef, request: &ModelRequest) -> Result<()> {
        self.check_reasoning(model, request.reasoning)?;
        self.check_generation(model, &request.params)?;
        self.check_tools(model, &request.tools)?;
        self.check_tool_choice(model, &request.tools, request.params.tool_choice.as_ref())?;
        self.check_part_iter(model, request.messages.iter().flat_map(|msg| &msg.parts))
    }

    /// Enforces the host-configured limits for every part. Without configured
    /// limits nothing is rejected, which is the model-agnostic default.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] for an unsupported modality, an unaccepted
    /// MIME type, an oversized payload, or too many parts of one modality.
    pub fn check_parts(&self, model: &ModelRef, parts: &[Part]) -> Result<()> {
        self.check_part_iter(model, parts)
    }

    fn check_part_iter<'a>(
        &self,
        model: &ModelRef,
        parts: impl IntoIterator<Item = &'a Part>,
    ) -> Result<()> {
        let mut counts: BTreeMap<Modality, u32> = BTreeMap::new();
        for part in parts {
            let Part::Media(media) = part else {
                continue;
            };
            let modality = Modality::from(media.kind);
            let Some(limits) = self.modalities().limits(modality) else {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("input modality {modality:?}"),
                });
            };
            if !limits.accepts_mime(&media.mime) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("MIME type {}", media.mime),
                });
            }
            if let Some(max_bytes) = limits.max_bytes() {
                let bytes = media.inline_len() as u64;
                if bytes > max_bytes {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("{modality:?} larger than {max_bytes} bytes"),
                    });
                }
            }
            let count = counts.entry(modality).or_insert(0);
            *count = count.saturating_add(1);
            if limits.max_count().is_some_and(|max| *count > max) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("more than {count} {modality:?} parts"),
                });
            }
        }
        Ok(())
    }
}
