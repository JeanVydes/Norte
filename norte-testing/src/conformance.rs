use norte_core::{
    ContinuityFragment, ContinuityScope, ContinuitySemantics, EmbeddingInput, EmbeddingModel,
    EmbeddingRequest, Model, ModelRef, Part, ReplayDecision, TextPart,
};

/// Runs the [`Model`] contract every adapter must satisfy (FR-TEST-1).
///
/// The suite is socket-free: it checks the trait surface an adapter reports and
/// the determinism of its [`norte_core::ContinuityAdapter`], so it can run
/// in the hermetic test suite against every wire.
///
/// # Panics
///
/// Panics when the model violates the contract.
pub fn model_conformance(model: &dyn Model, expected: &ModelRef) {
    assert_eq!(
        model.reference(),
        expected,
        "the model must report the reference it was built with"
    );

    let capabilities = model.capabilities();
    assert!(
        !capabilities.modalities.input.is_empty(),
        "a model must accept at least one input modality"
    );
    assert!(
        !capabilities.modalities.output.is_empty(),
        "a model must produce at least one output modality"
    );

    let continuity = model.continuity();
    let wire = serde_json::json!({ "opaque": "state" });
    let token = continuity.build(&wire).expect("build a continuity token");
    assert_eq!(
        token,
        continuity.build(&wire).expect("build a continuity token"),
        "building a token from the same wire state must be deterministic"
    );
    assert_eq!(
        continuity.replay(expected, &[], &token),
        ReplayDecision::Replay,
        "a token built for this model must replay for it"
    );

    let fragment = ContinuityFragment::new(
        token.family.clone(),
        ContinuityScope::Exact(expected.clone()),
        token.schema_version,
        ContinuitySemantics::Append,
        b"tail".to_vec(),
    );
    let merged = continuity
        .merge(Some(token.clone()), fragment.clone())
        .expect("merge a fragment");
    assert_eq!(
        merged,
        continuity
            .merge(Some(token), fragment)
            .expect("merge a fragment"),
        "merging the same fragment must be deterministic"
    );
    assert!(merged.payload().ends_with(b"tail"));
}

/// Runs the [`EmbeddingModel`] contract every embedding adapter must satisfy.
///
/// Socket-free: it checks the trait surface an adapter reports, that every
/// input gets exactly one vector, that the indices are the input positions,
/// and that the vectors come back ordered by them however the vendor sent
/// them.
///
/// # Panics
///
/// Panics when the model violates the contract.
pub async fn embedding_conformance(model: &dyn EmbeddingModel, expected: &ModelRef) {
    assert_eq!(
        model.reference(),
        expected,
        "the model must report the reference it was built with"
    );
    let capabilities = model.capabilities();
    assert!(
        !capabilities.modalities.input.is_empty(),
        "an embedding model must accept at least one input modality"
    );

    let inputs: Vec<EmbeddingInput> = ["first", "second", "third"]
        .into_iter()
        .map(|text| vec![Part::Text(TextPart::new(text))])
        .collect();
    let request = EmbeddingRequest::new(expected.clone(), inputs);
    let answer = model.embed(request.clone()).await.expect("embed the inputs");

    assert_eq!(
        answer.embeddings.len(),
        3,
        "one vector per input, no more and no fewer"
    );
    let indices: Vec<u32> = answer.embeddings.iter().map(|entry| entry.index).collect();
    assert_eq!(
        indices,
        vec![0, 1, 2],
        "the indices are the input positions, in order"
    );
    assert!(
        answer.embeddings.iter().all(|entry| !entry.vector.is_empty()),
        "an empty vector is not an embedding"
    );
    let widths: std::collections::BTreeSet<usize> = answer
        .embeddings
        .iter()
        .map(|entry| entry.vector.len())
        .collect();
    assert_eq!(widths.len(), 1, "every vector has the same width");
    if let Some(fixed) = capabilities.dimensions {
        assert_eq!(widths.iter().next().copied(), Some(fixed as usize));
    }
    assert_eq!(answer.model.provider, expected.provider);

    // The same request is the same answer, index for index: a stable prefix is
    // what a provider cache and a test both depend on.
    let again = model.embed(request).await.expect("embed again");
    assert_eq!(again.embeddings, answer.embeddings, "embedding must be deterministic");
}
