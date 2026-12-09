//! The request encoder's refusals and invariants: what the wire cannot express
//! faithfully is an error, never a quietly shortened request.

use super::shared::*;

fn request(messages: Vec<Message>) -> Result<ModelRequest> {
    Ok(ModelRequest::new(adapter()?.reference().clone(), messages))
}

#[tokio::test]
async fn an_instruction_after_the_conversation_started_is_refused() -> Result<()> {
    let request = request(vec![
        Message::system("A"),
        Message::user("B"),
        Message::system("C"),
    ])?;
    let error = body(&request).expect_err("a mid-conversation instruction");
    assert!(
        error.to_string().contains("instruction at message 2"),
        "{error}"
    );
    Ok(())
}

#[tokio::test]
async fn leading_instructions_are_the_system_field() -> Result<()> {
    let request = request(vec![
        Message::system("A"),
        Message::developer("B"),
        Message::user("C"),
    ])?;
    let body = body(&request)?;
    assert_eq!(body["system"][0]["text"], "A");
    assert_eq!(body["system"][1]["text"], "B");
    assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
    Ok(())
}

#[tokio::test]
async fn a_genuinely_empty_message_is_skipped() -> Result<()> {
    let request = request(vec![
        Message::new(Role::User, Vec::new()),
        Message::user("hello"),
    ])?;
    let body = body(&request)?;
    assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
    Ok(())
}

#[tokio::test]
async fn an_extension_of_another_vendor_is_not_this_wires() -> Result<()> {
    let request = request(vec![
        Message::new(
            Role::User,
            vec![Part::Extension(norte_core::ExtensionPart {
                namespace: "openai".to_owned(),
                data: serde_json::json!({ "text": "not bedrock's" }),
            })],
        ),
        Message::user("hello"),
    ])?;
    // Another vendor's extension belongs to that vendor's adapter, so it is
    // left out deliberately (the same policy every wire has), and the turn
    // that held nothing else is skipped rather than sent empty.
    let body = body(&request)?;
    assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
    assert!(
        !body.to_string().contains("not bedrock's"),
        "the foreign payload is not sent: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_bedrock_extension_is_sent_verbatim() -> Result<()> {
    let request = request(vec![Message::new(
        Role::User,
        vec![Part::Extension(norte_core::ExtensionPart {
            namespace: "bedrock".to_owned(),
            data: serde_json::json!({ "text": "kept" }),
        })],
    )])?;
    let body = body(&request)?;
    assert_eq!(body["messages"][0]["content"][0]["text"], "kept");
    Ok(())
}

#[tokio::test]
async fn a_namespace_that_merely_starts_with_bedrock_is_another_vendors() -> Result<()> {
    let request = request(vec![
        Message::new(
            Role::User,
            vec![Part::Extension(norte_core::ExtensionPart {
                namespace: "bedrockish".to_owned(),
                data: serde_json::json!({ "text": "not ours" }),
            })],
        ),
        Message::user("hello"),
    ])?;
    let body = body(&request)?;
    assert!(
        !body.to_string().contains("not ours"),
        "a prefix is not an identity: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn reasoning_without_a_token_leaves_no_block_and_no_error() -> Result<()> {
    let request = request(vec![
        Message::user("q"),
        Message::new(
            Role::Assistant,
            vec![Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Full,
                text: "plain".to_owned(),
                continuity: None,
            })],
        ),
    ])?;
    let body = body(&request)?;
    assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
    Ok(())
}
