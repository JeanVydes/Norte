//! The per-part decoding of a Gemini stream event: text, reasoning, tool calls,
//! provider-executed code and media.

use crate::generate::content::{Blob, FileReference, FunctionCall};
use crate::generate::output::parts::{CodeResult, ExecutableCode, Part as NativePart};
use norte_core::wire::base64_decode;
use norte_core::{
    CallId, ExtensionPart, MediaMetadata, MediaPart, MediaSource, MimeType, Part,
    ReasoningVisibility, Result, StreamEvent,
};
use serde_json::{Map, Value};

use super::Decoder;
use super::values::{media_kind, provider_tool};

impl Decoder {
    pub(super) fn part(&mut self, part: &NativePart, events: &mut Vec<StreamEvent>) -> Result<()> {
        if let Some(call) = &part.function_call {
            return self.function_call(part, call, events);
        }
        if let Some(code) = &part.executable_code {
            return self.executable_code(part, code, events);
        }
        if let Some(result) = &part.code_execution_result {
            return self.code_execution_result(part, result, events);
        }
        if let Some(data) = &part.inline_data {
            return self.inline_data(part, data, events);
        }
        if let Some(data) = &part.file_data {
            return self.file_data(part, data, events);
        }
        if let Some(text) = &part.text {
            return self.text(part, text, part.thought.unwrap_or(false), events);
        }
        self.extension(part, events)
    }

    /// A provider-executed `executableCode` block becomes a typed
    /// `ProviderToolCall`, keeping the verbatim part in continuity so replay
    /// stays byte-exact (FR-ADP-3).
    fn executable_code(
        &mut self,
        part: &NativePart,
        code: &ExecutableCode,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = CallId::new();
        self.code_call = Some(call_id);
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(&serde_json::to_value(part)?)?,
        });
        events.push(StreamEvent::ProviderToolCall {
            index,
            call_id,
            tool: provider_tool(),
            input: serde_json::to_value(code)?,
        });
        self.break_text();
        Ok(())
    }

    /// The provider-executed `codeExecutionResult` becomes a typed
    /// `ProviderToolResult`, correlated with the preceding `executableCode`.
    fn code_execution_result(
        &mut self,
        part: &NativePart,
        result: &CodeResult,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = self.code_call.take().unwrap_or_default();
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(&serde_json::to_value(part)?)?,
        });
        events.push(StreamEvent::ProviderToolResult {
            index,
            call_id,
            tool: provider_tool(),
            output: serde_json::to_value(result)?,
            citations: Vec::new(),
        });
        self.break_text();
        Ok(())
    }

    /// Captures any part this decoder does not model — including server-side tool
    /// parts — as an opaque `Extension`, so unknown wire blocks round-trip
    /// unchanged (FR-ADP-3).
    fn extension(&mut self, part: &NativePart, events: &mut Vec<StreamEvent>) -> Result<()> {
        let data = serde_json::to_value(part)?;
        if data.as_object().is_some_and(Map::is_empty) {
            return Ok(());
        }
        let index = self.alloc();
        events.push(StreamEvent::Part {
            index,
            part: Part::Extension(ExtensionPart {
                namespace: "google".into(),
                data,
            }),
        });
        self.break_text();
        Ok(())
    }

    fn text(
        &mut self,
        part: &NativePart,
        text: &str,
        thought: bool,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let signature = part.thought_signature.as_deref();
        if thought {
            let index = self.reasoning_index.unwrap_or_else(|| {
                let index = self.alloc();
                self.reasoning_index = Some(index);
                self.reasoning.clear();
                events.push(StreamEvent::ReasoningStart {
                    index,
                    visibility: ReasoningVisibility::Summary,
                });
                index
            });
            self.reasoning.push_str(text);
            events.push(StreamEvent::ReasoningDelta {
                index,
                text: text.to_owned(),
            });
            if let Some(signature) = signature {
                let wire = signed_text(&self.reasoning, Some(true), signature)?;
                events.push(StreamEvent::Continuity {
                    index,
                    fragment: self.continuity.fragment(&wire)?,
                });
            }
        } else {
            let index = self.text_index.unwrap_or_else(|| {
                let index = self.alloc();
                self.text_index = Some(index);
                self.text.clear();
                index
            });
            self.text.push_str(text);
            events.push(StreamEvent::TextDelta {
                index,
                text: text.to_owned(),
            });
            if let Some(signature) = signature {
                let wire = signed_text(&self.text, None, signature)?;
                events.push(StreamEvent::Continuity {
                    index,
                    fragment: self.continuity.fragment(&wire)?,
                });
            }
        }
        Ok(())
    }

    fn function_call(
        &mut self,
        part: &NativePart,
        call: &FunctionCall<Map<String, Value>>,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = CallId::new();
        let name = call.name.clone();
        let arguments = match &call.args {
            Some(args) => serde_json::to_string(args)?,
            None => "{}".into(),
        };
        self.saw_tool_call = true;
        events.push(StreamEvent::ToolCallStart {
            index,
            call_id,
            name,
        });
        events.push(StreamEvent::ToolCallDelta {
            index,
            call_id,
            name: None,
            arguments,
        });
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(&serde_json::to_value(part)?)?,
        });
        events.push(StreamEvent::ToolCallDone { index });
        self.break_text();
        Ok(())
    }

    fn inline_data(
        &mut self,
        part: &NativePart,
        data: &Blob,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let bytes = base64_decode("gemini", &data.data)?;
        let mime = MimeType::new(&data.mime_type)?;
        let index = self.alloc();
        events.push(StreamEvent::MediaStart {
            index,
            kind: media_kind(mime.as_str()),
            mime,
            metadata: media_metadata(part)?,
        });
        events.push(StreamEvent::MediaChunk {
            index,
            bytes,
            last: true,
        });
        self.break_text();
        Ok(())
    }

    fn file_data(
        &mut self,
        part: &NativePart,
        data: &FileReference,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let uri = data.file_uri.clone();
        let mime = MimeType::new(&data.mime_type)?;
        let index = self.alloc();
        let mut media = MediaPart::new(media_kind(mime.as_str()), MediaSource::Url(uri), mime);
        media.metadata = media_metadata(part)?;
        events.push(StreamEvent::Part {
            index,
            part: Part::Media(media),
        });
        self.break_text();
        Ok(())
    }
}

fn media_metadata(part: &NativePart) -> Result<MediaMetadata> {
    let mut metadata = MediaMetadata::default();
    if let Some(video) = &part.video_metadata {
        metadata
            .extension
            .insert("google.video_metadata".into(), serde_json::to_value(video)?);
    }
    Ok(metadata)
}

fn signed_text(text: &str, thought: Option<bool>, signature: &str) -> Result<Value> {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct SignedText<'a> {
        text: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        thought: Option<bool>,
        thought_signature: &'a str,
    }
    Ok(serde_json::to_value(SignedText {
        text,
        thought,
        thought_signature: signature,
    })?)
}
