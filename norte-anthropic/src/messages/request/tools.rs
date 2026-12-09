//! How a tool declaration and a tool result become this wire's blocks.

use super::{
    Block, CallIndex, DocumentBlock, DocumentKind, Error, FunctionTool, ImageBlock, ImageKind,
    MediaKind, MediaPart, MediaSource, MediaSourceBlock, ModelRef, Part, Result, Tool, ToolKind,
    ToolResultBlock, ToolResultContent, ToolResultKind, ToolResultPart, ToolSpec, text_block,
    vendor_call,
};

/// # Errors
///
/// Returns [`Error::Capability`] for a provider tool whose declaration the host
/// omitted, so a non-function tool is never silently dropped (Section 12
/// preamble).
pub(super) fn build_tools(model: &ModelRef, tools: &[ToolSpec]) -> Result<Vec<Tool>> {
    let mut out = Vec::with_capacity(tools.len());
    for tool in tools {
        if matches!(tool.kind, ToolKind::Function) {
            out.push(Tool::Function(FunctionTool {
                name: tool.name.as_str().to_owned(),
                description: tool.description.clone(),
                input_schema: tool.parameters.clone(),
            }));
        } else {
            out.push(Tool::Vendor(
                tool.provider_declaration(model, "messages")?.clone(),
            ));
        }
    }
    Ok(out)
}

pub(super) fn tool_result_block(
    calls: &CallIndex,
    result: &ToolResultPart,
    quirks: &norte_http::Quirks,
) -> Result<ToolResultBlock> {
    Ok(ToolResultBlock {
        kind: ToolResultKind::ToolResult,
        tool_use_id: vendor_call(calls, result.call_id),
        content: tool_result_content(result, quirks)?,
        is_error: result.is_error,
        cache_control: None,
    })
}

pub(super) fn tool_result_content(
    result: &ToolResultPart,
    quirks: &norte_http::Quirks,
) -> Result<ToolResultContent> {
    if result.parts.iter().any(|part| part.as_media().is_some()) {
        let mut blocks = Vec::new();
        let mut carries_text = false;
        for part in &result.parts {
            match part {
                Part::Text(text) => {
                    blocks.push(Block::Text(text_block(&text.text)));
                    carries_text = true;
                }
                Part::Refusal(refusal) => {
                    blocks.push(Block::Text(text_block(&refusal.text)));
                    carries_text = true;
                }
                Part::Media(media) => blocks.push(media_block(media, quirks)?),
                _ => {}
            }
        }
        if !carries_text {
            if let Some(structured) = &result.structured {
                blocks.insert(0, Block::Text(text_block(&structured.to_string())));
            }
        }
        return Ok(ToolResultContent::Blocks(blocks));
    }
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    // Text is authoritative (FR-TOOL-BASH-3): the host renders the text the
    // model reads, so structured data only answers for a result that carries no
    // text at all.
    if !carries_text {
        if let Some(structured) = &result.structured {
            return Ok(ToolResultContent::Text(structured.to_string()));
        }
    }
    let text: String = result.parts.iter().filter_map(Part::as_text).collect();
    Ok(ToolResultContent::Text(text))
}

pub(super) fn media_block(media: &MediaPart, quirks: &norte_http::Quirks) -> Result<Block> {
    if quirks.contains(&norte_http::Quirk::MediaByReference)
        && matches!(media.source, MediaSource::Inline(_))
    {
        return Err(Error::InvalidInput(
            "anthropic: this wire takes media by reference, not inline bytes".to_owned(),
        ));
    }
    let source = media_source(media)?;
    Ok(match media.kind {
        MediaKind::Image => Block::Image(ImageBlock {
            kind: ImageKind::Image,
            source,
            cache_control: None,
        }),
        MediaKind::Document => Block::Document(DocumentBlock {
            kind: DocumentKind::Document,
            source,
            cache_control: None,
        }),
        _ => {
            return Err(Error::InvalidInput(
                "anthropic: only image and document media are supported on this wire".to_owned(),
            ));
        }
    })
}

pub(super) fn media_source(media: &MediaPart) -> Result<MediaSourceBlock> {
    match &media.source {
        MediaSource::Inline(bytes) => Ok(MediaSourceBlock::Base64 {
            media_type: media.mime.as_str().to_owned(),
            data: norte_core::wire::base64_encode(bytes),
        }),
        MediaSource::Url(url) => Ok(MediaSourceBlock::Url { url: url.clone() }),
        MediaSource::ProviderFile(reference) => Ok(MediaSourceBlock::File {
            file_id: reference.reference.id.clone(),
        }),
        _ => Err(Error::InvalidInput(
            "anthropic: a media part is still stored as a blob; configure a MediaAdapter"
                .to_owned(),
        )),
    }
}
