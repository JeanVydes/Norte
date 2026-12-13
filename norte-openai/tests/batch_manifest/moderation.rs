use super::*;

fn binding(profile: VendorProfile, limit: usize) -> Result<JsonBinding> {
    Ok(JsonBinding::new(
        ServiceBinding::builder(profile)
            .transport(Arc::new(HttpClient::new()?))
            .build()?
            .bind_model("host-selected")?,
        NonZeroUsize::new(limit).ok_or_else(|| Error::InvalidInput("zero fixture bound".into()))?,
    ))
}

#[tokio::test]
async fn moderation_matches_the_real_post_with_joint_evidence() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"id":"assessment","model":"host-selected","results":[{"flagged":false,"categories":{},"category_scores":{}}]}"#,
    )]);
    let profile = chat_profile()?
        .into_builder()
        .wire(norte_openai::WIRE_MODERATION)
        .endpoint(Endpoint::Moderation, "custom/moderation")
        .base_url(&server.base)
        .build()?;
    let port = OpenAiModerator::new(binding(profile, 4096)?)?;
    let request = || {
        ModerationInput::Multimodal(vec![
            ModerationPart::Text("alpha".into()),
            ModerationPart::Text("beta".into()),
        ])
    };
    let body = row(
        &moderation_manifest(&port, vec![item("row", request())?])?,
        "/v1/moderations",
    )?;
    assert_eq!(port.moderate(request()).await?.results.len(), 1);
    let actual = server.one();
    assert_eq!(actual.path(), "/custom/moderation");
    assert_eq!(body, serde_json::from_slice::<Value>(&actual.body)?);
    assert_eq!(
        body["input"],
        json!([{"type":"text","text":"alpha"},{"type":"text","text":"beta"}])
    );
    Ok(())
}

#[test]
fn moderation_retains_adapter_policy_and_both_size_budgets() -> Result<()> {
    let profile = chat_profile()?
        .into_builder()
        .wire(norte_openai::WIRE_MODERATION)
        .endpoint(Endpoint::Moderation, "custom/moderation")
        .build()?;
    let port = OpenAiModerator::text_only(binding(profile, 256)?)?;
    let texts = || ModerationInput::Texts(vec!["hello".into()]);
    assert!(
        moderation_manifest(
            &port,
            vec![item(
                "row",
                ModerationInput::Multimodal(vec![ModerationPart::Text("x".into())])
            )?]
        )
        .is_err()
    );
    assert!(
        moderation_manifest(&port, vec![item("row", ModerationInput::Chats(vec![]))?]).is_err()
    );
    assert!(matches!(
        moderation_manifest(
            &port,
            vec![item("row", ModerationInput::Texts(vec!["x".repeat(257)]))?]
        ),
        Err(Error::LimitExceeded { .. })
    ));
    // The evidence itself fits; JSON escaping makes the bound adapter's POST exceed 256.
    assert!(matches!(
        moderation_manifest(
            &port,
            vec![item("row", ModerationInput::Texts(vec!["\n".repeat(150)]))?]
        ),
        Err(Error::LimitExceeded { .. })
    ));
    let exact = moderation_manifest(&port, vec![item("row", texts())?])?;
    assert_eq!(
        exact,
        moderation_manifest_with_limit(&port, vec![item("row", texts())?], exact.len())?
    );
    assert!(matches!(
        moderation_manifest_with_limit(
            &port,
            vec![item("row", texts())?],
            exact.len().saturating_sub(1)
        ),
        Err(Error::LimitExceeded { .. })
    ));
    Ok(())
}
