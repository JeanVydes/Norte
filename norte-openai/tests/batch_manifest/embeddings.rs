use super::*;

fn embedding(profile: VendorProfile) -> Result<OpenAiEmbeddings> {
    let caps = EmbeddingCapabilities::builder()
        .input_limits(Modality::Text, ModalityLimits::default())
        .supports_dimensions(true)
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model("host-selected")?;
    OpenAiEmbeddings::new(binding, caps)
}

#[tokio::test]
async fn embeddings_match_the_real_post_with_multiple_inputs_and_dimensions() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"data":[{"index":0,"embedding":[1.0]},{"index":1,"embedding":[0.5]}]}"#,
    )]);
    let profile = embeddings_profile()?
        .into_builder()
        .endpoint(Endpoint::Embedding, "custom/embedding")
        .base_url(&server.base)
        .build()?;
    let port = embedding(profile)?;
    let mut request = EmbeddingRequest::new(
        port.reference().clone(),
        vec![vec![Part::text("one")], vec![Part::text("two")]],
    );
    request.dimensions = Some(1);
    let body = row(
        &embeddings_manifest(&port, vec![item("row", request.clone())?])?,
        "/v1/embeddings",
    )?;
    assert_eq!(port.embed(request).await?.embeddings.len(), 2);
    let actual = server.one();
    assert_eq!(actual.path(), "/custom/embedding");
    assert_eq!(body, serde_json::from_slice::<Value>(&actual.body)?);
    assert_eq!(
        body,
        json!({"input":["one","two"],"model":"host-selected","dimensions":1})
    );
    Ok(())
}

#[test]
fn embedding_cap_is_total_inputs_not_rows_and_extensions_cannot_restore_streaming() -> Result<()> {
    let port = embedding(embeddings_profile()?)?;
    let first = EmbeddingRequest::new(port.reference().clone(), vec![vec![Part::text("ok")]]);
    assert_eq!(
        row(
            &embeddings_manifest(&port, vec![item("row", first.clone())?])?,
            "/v1/embeddings"
        )?["input"],
        "ok"
    );
    // Every individual row has valid text and stays within the native per-request array width.
    let batch = |extra: bool| -> Result<Vec<BatchItem<EmbeddingRequest>>> {
        let mut items = Vec::new();
        for i in 0..50 {
            let request =
                EmbeddingRequest::new(port.reference().clone(), vec![vec![Part::text("x")]; 1000]);
            items.push(item(&format!("row-{i}"), request)?);
        }
        if extra {
            items.push(item("overflow", first.clone())?);
        }
        Ok(items)
    };
    assert!(embeddings_manifest(&port, batch(false)?).is_ok());
    assert!(matches!(
        embeddings_manifest(&port, batch(true)?),
        Err(Error::LimitExceeded { limit: 50_000, .. })
    ));
    let mut rejected = first;
    rejected.extensions.insert(
        "openai.embeddings:stream_options.include_usage".parse()?,
        json!(false),
    );
    assert!(matches!(
        embeddings_manifest(&port, vec![item("row", rejected)?]),
        Err(Error::Capability { .. })
    ));
    Ok(())
}
