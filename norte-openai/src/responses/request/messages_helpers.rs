//! Content-block, tool-output, and cache-breakpoint helpers for `Responses` requests.

use norte_core::{Part, Result, ToolResultPart};
use serde_json::Value;

use super::super::types::{CacheBreakpoint, CacheMode, ContentBlock, InputItem, MessageBlock};
use super::media::media_block;

pub(super) fn tool_output(result: &ToolResultPart) -> Result<Value> {
    if result.parts.iter().any(|part| part.as_media().is_some()) {
        return Ok(serde_json::to_value(tool_output_blocks(result)?)?);
    }
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    if !carries_text {
        if let Some(structured) = &result.structured {
            return Ok(Value::String(structured.to_string()));
        }
    }
    let text: String = result
        .parts
        .iter()
        .filter_map(|part| part.as_text())
        .collect();
    Ok(Value::String(text))
}

pub(super) fn content_blocks(parts: &[Part]) -> Result<Vec<ContentBlock>> {
    let mut blocks = Vec::new();
    for part in parts {
        match part {
            Part::Text(text) => blocks.push(ContentBlock::Input(
                super::super::types::InputBlock::InputText {
                    text: text.text.clone(),
                },
            )),
            Part::Refusal(refusal) => {
                blocks.push(ContentBlock::Input(
                    super::super::types::InputBlock::InputText {
                        text: refusal.text.clone(),
                    },
                ));
            }
            Part::Media(media) => blocks.push(media_block(media)?),
            _ => {}
        }
    }
    Ok(blocks)
}

pub(super) fn tool_output_blocks(result: &ToolResultPart) -> Result<Vec<ContentBlock>> {
    let mut blocks = content_blocks(&result.parts)?;
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    if !carries_text {
        if let Some(structured) = &result.structured {
            blocks.insert(
                0,
                ContentBlock::Input(super::super::types::InputBlock::InputText {
                    text: structured.to_string(),
                }),
            );
        }
    }
    Ok(blocks)
}

pub(super) fn last_content_in_slice(items: &[InputItem], start: usize) -> Option<(usize, usize)> {
    let tail = items.get(start..)?;
    let mut last = None;
    for (offset, item) in tail.iter().enumerate() {
        let InputItem::Message(message) = item else {
            continue;
        };
        if !message.content.is_empty() {
            let block = message.content.len().saturating_sub(1);
            last = Some((start.saturating_add(offset), block));
        }
    }
    last
}

pub(super) fn wrap(content: Vec<ContentBlock>) -> Vec<MessageBlock> {
    content
        .into_iter()
        .map(|block| MessageBlock {
            block,
            prompt_cache_breakpoint: None,
        })
        .collect()
}

pub(super) fn set_breakpoint(items: &mut [InputItem], item: usize, block: usize) {
    let Some(InputItem::Message(message)) = items.get_mut(item) else {
        return;
    };
    if let Some(target) = message.content.get_mut(block) {
        target.prompt_cache_breakpoint = Some(CacheBreakpoint {
            mode: CacheMode::Explicit,
        });
    }
}
