//! The per-part decoding of a Gemini stream event: text, reasoning, tool calls,
//! provider-executed code and media.

use norte_core::wire::{base64_decode, opt_str};
use norte_core::{
    CallId, ExtensionPart, MediaPart, MediaSource, Part, ReasoningVisibility, Result, StreamEvent,
};
use serde_json::{Value, json};

use super::Decoder;
use super::values::{media_kind, media_metadata, mime_of, provider_tool};

impl Decoder {
    pub(super) fn part(&mut self, part: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        if let Some(call) = part.get("functionCall").filter(|call| !call.is_null()) {
            return self.function_call(part, call, events);
        }
        if let Some(code) = part.get("executableCode").filter(|code| !code.is_null()) {
            return self.executable_code(part, code, events);
        }
        if let Some(result) = part
            .get("codeExecutionResult")
            .filter(|result| !result.is_null())
        {
            return self.code_execution_result(part, result, events);
        }
        if let Some(data) = part.get("inlineData").filter(|data| !data.is_null()) {
            return self.inline_data(part, data, events);
        }
        if let Some(data) = part.get("fileData").filter(|data| !data.is_null()) {
            return self.file_data(part, data, events);
        }
        if let Some(text) = opt_str(part, "text") {
            let thought = part
                .get("thought")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            return self.text(part, text, thought, events);
        }
        self.extension(part, events);
        Ok(())
    }

    /// A provider-executed `executableCode` block becomes a typed
    /// `ProviderToolCall`, keeping the verbatim part in continuity so replay
    /// stays byte-exact (FR-ADP-3).
    fn executable_code(
        &mut self,
        part: &Value,
        code: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = CallId::new();
        self.code_call = Some(call_id);
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(part)?,
        });
        events.push(StreamEvent::ProviderToolCall {
            index,
            call_id,
            tool: provider_tool(),
            input: code.clone(),
        });
        self.break_text();
        Ok(())
    }

    /// The provider-executed `codeExecutionResult` becomes a typed
    /// `ProviderToolResult`, correlated with the preceding `executableCode`.
    fn code_execution_result(
        &mut self,
        part: &Value,
        result: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = self.code_call.take().unwrap_or_default();
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(part)?,
        });
        events.push(StreamEvent::ProviderToolResult {
            index,
            call_id,
            tool: provider_tool(),
            output: result.clone(),
            citations: Vec::new(),
        });
        self.break_text();
        Ok(())
    }

    /// Captures any part this decoder does not model — including server-side tool
    /// parts — as an opaque `Extension`, so unknown wire blocks round-trip
    /// unchanged (FR-ADP-3).
    fn extension(&mut self, part: &Value, events: &mut Vec<StreamEvent>) {
        if part.as_object().is_none_or(serde_json::Map::is_empty) {
            return;
        }
        let index = self.alloc();
        events.push(StreamEvent::Part {
            index,
            part: Part::Extension(ExtensionPart {
                namespace: "google".to_owned(),
                data: part.clone(),
            }),
        });
        self.break_text();
    }

    fn text(
        &mut self,
        part: &Value,
        text: &str,
        thought: bool,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let signature = opt_str(part, "thoughtSignature");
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
                let wire = json!({
                    "text": self.reasoning,
                    "thought": true,
                    "thoughtSignature": signature,
                });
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
                let wire = json!({ "text": self.text, "thoughtSignature": signature });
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
        part: &Value,
        call: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = CallId::new();
        let name = opt_str(call, "name").unwrap_or_default().to_owned();
        let arguments = call.get("args").cloned().unwrap_or_else(|| json!({}));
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
            arguments: arguments.to_string(),
        });
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(part)?,
        });
        events.push(StreamEvent::ToolCallDone { index });
        self.break_text();
        Ok(())
    }

    fn inline_data(
        &mut self,
        part: &Value,
        data: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let bytes = base64_decode("gemini", opt_str(data, "data").unwrap_or_default())?;
        let mime = mime_of(data)?;
        let index = self.alloc();
        events.push(StreamEvent::MediaStart {
            index,
            kind: media_kind(mime.as_str()),
            mime,
            metadata: media_metadata(part),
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
        part: &Value,
        data: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let uri = opt_str(data, "fileUri").unwrap_or_default().to_owned();
        let mime = mime_of(data)?;
        let index = self.alloc();
        let mut media = MediaPart::new(media_kind(mime.as_str()), MediaSource::Url(uri), mime);
        media.metadata = media_metadata(part);
        events.push(StreamEvent::Part {
            index,
            part: Part::Media(media),
        });
        self.break_text();
        Ok(())
    }
}
