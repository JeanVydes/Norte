use std::error::Error;

use norte_core::Usage;
use norte_http::{HttpClient, HttpMethod, HttpRequest};

pub(super) fn safe_conversation_id(id: &str) -> bool {
    id.starts_with("conv_")
        && id.len() < 160
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

pub(super) async fn delete_conversations(
    profile: &norte_http::VendorProfile,
    ids: &[String],
) -> Result<(), Box<dyn Error>> {
    let client = HttpClient::new()?;
    let mut all_deleted = true;
    for id in ids {
        if client
            .send_json(HttpRequest::on(
                profile,
                HttpMethod::Delete,
                &format!("conversations/{id}"),
            )?)
            .await
            .is_err()
        {
            all_deleted = false;
        }
    }
    if all_deleted {
        Ok(())
    } else {
        Err("failed to delete one or more synthetic SubQ conversations".into())
    }
}

pub(super) fn track_conversation(ids: &mut Vec<String>, id: &str) {
    if safe_conversation_id(id) && !ids.iter().any(|existing| existing == id) {
        ids.push(id.to_owned());
    }
}

pub(super) struct Turn {
    pub(super) text: String,
    pub(super) usage: Usage,
    pub(super) response_id: Option<String>,
}
