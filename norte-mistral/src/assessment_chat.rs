//! Mistral accepts native role-aware message content; unsupported message parts are never flattened.
use norte_core::domain::media::UrlSource;
use norte_core::{Error, Message, Part, Result, Role};
use norte_http::ported::binding::JsonBinding;
use serde::Serialize;
#[derive(Serialize)]
pub(crate) struct NativeMessage<'a> {
    role: ChatRole,
    content: Vec<Block<'a>>,
}
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum ChatRole {
    System,
    User,
    Assistant,
}
#[derive(Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
enum Block<'a> {
    Text { text: &'a str },
    ImageUrl { image_url: String },
}

pub(crate) fn messages<'a>(
    b: &JsonBinding,
    chats: &'a [Vec<Message>],
) -> Result<Vec<Vec<NativeMessage<'a>>>> {
    if chats.is_empty() || chats.iter().any(Vec::is_empty) {
        return Err(Error::InvalidInput("empty chat input".into()));
    }
    let mut budget = chats.len();
    let mut out = Vec::new();
    for chat in chats {
        let mut messages = Vec::new();
        for msg in chat {
            let role = match msg.role {
                Role::System => ChatRole::System,
                Role::User => ChatRole::User,
                Role::Assistant => ChatRole::Assistant,
                _ => return Err(b.unsupported("chat assessment role")),
            };
            if msg.parts.is_empty() {
                return Err(Error::InvalidInput("empty chat message".into()));
            }
            let mut content = Vec::new();
            for part in &msg.parts {
                let chunk = match part {
                    Part::Text(t) if t.citations.is_empty() && t.continuity.is_none() => {
                        budget = budget.saturating_add(t.text.len()).saturating_add(1);
                        b.bound(budget)?;
                        Block::Text { text: &t.text }
                    }
                    Part::Media(m) if msg.role == Role::User => {
                        let image_url =
                            b.reference_url(UrlSource::image(m, &b.reference().provider)?, budget)?;
                        budget = budget.saturating_add(image_url.len());
                        Block::ImageUrl { image_url }
                    }
                    _ => {
                        return Err(b.unsupported(
                            "chat assessment part: supply plain text or a user image",
                        ));
                    }
                };
                content.push(chunk);
            }
            messages.push(NativeMessage { role, content });
        }
        out.push(messages);
    }
    Ok(out)
}
