use norte_core::{
    ContinuityFragment, ContinuityScope, ContinuitySemantics, EmbeddingInput, EmbeddingModel,
    EmbeddingRequest, Error, Model, ModelRef, Part, ReplayDecision, TextPart,
};

/// The failure a conformance check reports: the first thing the model did that
/// its contract forbids, with what was expected.
#[derive(Debug, thiserror::Error)]
pub enum Violation {
    /// The model reported a different reference than the one it was built with.
    #[error("the model reports {found:?}, not the reference it was built with ({expected:?})")]
    Reference {
        /// The reference the contract expects.
        expected: ModelRef,
        /// The one the model reports.
        found: ModelRef,
    },
    /// The model declares no input modality, so it accepts nothing.
    #[error("the model accepts no input modality")]
    NoInput,
    /// The model declares no output modality, so it produces nothing.
    #[error("the model produces no output modality")]
    NoOutput,
    /// Building a token from the same wire state twice gave two tokens.
    #[error("building a token from the same wire state is not deterministic")]
    TokenNotDeterministic,
    /// A token built for this model is not replayed for it.
    #[error("a token built for this model is {0:?}, not replayed")]
    NotReplayed(ReplayDecision),
    /// Merging the same fragment twice gave two tokens.
    #[error("merging the same fragment is not deterministic")]
    MergeNotDeterministic,
    /// A merged fragment is not in the merged payload.
    #[error("the merged payload does not end with the fragment")]
    MergeLostTheFragment,
    /// The embedding model answered fewer vectors than it was given inputs.
    #[error("the model answered {found} vector(s) for {expected} input(s)")]
    WrongVectorCount {
        /// The number of inputs.
        expected: usize,
        /// The number of vectors.
        found: usize,
    },
    /// The vectors are not the input positions, in order.
    #[error("the vector indices are {0:?}, not the input positions in order")]
    IndicesNotPositions(Vec<u32>),
    /// A vector is empty.
    #[error("a vector is empty")]
    EmptyVector,
    /// The vectors do not all have the same width.
    #[error("the vectors are not all the same width")]
    RaggedWidths,
    /// A vector does not have the width the model declares.
    #[error("a vector is {found} wide, not the declared {expected}")]
    WrongWidth {
        /// The declared width.
        expected: u32,
        /// The vector's.
        found: usize,
    },
    /// The model answered a different provider than it was built for.
    #[error("the answer names provider {found}, not {expected}")]
    WrongProvider {
        /// The expected provider.
        expected: String,
        /// The answer's.
        found: String,
    },
    /// The same request gave two answers.
    #[error("the same request did not give the same answer")]
    NotDeterministic,
    /// The model itself failed.
    #[error(transparent)]
    Failed(#[from] Error),
}

/// Runs the [`Model`] contract every adapter must satisfy (FR-TEST-1).
///
/// The suite is socket-free: it checks the trait surface an adapter reports and
/// the determinism of its [`norte_core::ContinuityAdapter`], so it can run
/// in the hermetic test suite against every wire.
///
/// # Errors
///
/// Returns the first [`Violation`] of the contract, or the model's own failure.
pub fn model_conformance(
    model: &dyn Model,
    expected: &ModelRef,
) -> std::result::Result<(), Violation> {
    if model.reference() != expected {
        return Err(Violation::Reference {
            expected: expected.clone(),
            found: model.reference().clone(),
        });
    }

    let capabilities = model.capabilities();
    if capabilities.modalities().input().is_empty() {
        return Err(Violation::NoInput);
    }
    if capabilities.modalities().output().is_empty() {
        return Err(Violation::NoOutput);
    }

    let continuity = model.continuity();
    let wire = serde_json::json!({ "opaque": "state" });
    let token = continuity.build(&wire)?;
    if token != continuity.build(&wire)? {
        return Err(Violation::TokenNotDeterministic);
    }
    let decision = continuity.replay(expected, &[], &token);
    if decision != ReplayDecision::Replay {
        return Err(Violation::NotReplayed(decision));
    }

    let fragment = ContinuityFragment::new(
        token.family.clone(),
        ContinuityScope::Exact(expected.clone()),
        token.schema_version,
        ContinuitySemantics::Append,
        b"tail".to_vec(),
    );
    let merged = continuity.merge(Some(token.clone()), fragment.clone())?;
    if merged != continuity.merge(Some(token), fragment)? {
        return Err(Violation::MergeNotDeterministic);
    }
    if !merged.payload().ends_with(b"tail") {
        return Err(Violation::MergeLostTheFragment);
    }
    Ok(())
}

/// Runs the [`EmbeddingModel`] contract every embedding adapter must satisfy.
///
/// Socket-free: it checks the trait surface an adapter reports, that every
/// input gets exactly one vector, that the indices are the input positions,
/// and that the vectors come back ordered by them however the vendor sent
/// them.
///
/// # Errors
///
/// Returns the first [`Violation`] of the contract, or the model's own failure.
pub async fn embedding_conformance(
    model: &dyn EmbeddingModel,
    expected: &ModelRef,
) -> std::result::Result<(), Violation> {
    if model.reference() != expected {
        return Err(Violation::Reference {
            expected: expected.clone(),
            found: model.reference().clone(),
        });
    }
    let capabilities = model.capabilities();
    if capabilities.modalities().input().is_empty() {
        return Err(Violation::NoInput);
    }

    let inputs: Vec<EmbeddingInput> = ["first", "second", "third"]
        .into_iter()
        .map(|text| vec![Part::Text(TextPart::new(text))])
        .collect();
    let request = EmbeddingRequest::new(expected.clone(), inputs);
    let answer = model.embed(request.clone()).await?;

    if answer.embeddings.len() != 3 {
        return Err(Violation::WrongVectorCount {
            expected: 3,
            found: answer.embeddings.len(),
        });
    }
    let indices: Vec<u32> = answer.embeddings.iter().map(|entry| entry.index).collect();
    if indices != [0, 1, 2] {
        return Err(Violation::IndicesNotPositions(indices));
    }
    if answer
        .embeddings
        .iter()
        .any(|entry| entry.vector.is_empty())
    {
        return Err(Violation::EmptyVector);
    }
    let widths: std::collections::BTreeSet<usize> = answer
        .embeddings
        .iter()
        .map(|entry| entry.vector.len())
        .collect();
    if widths.len() != 1 {
        return Err(Violation::RaggedWidths);
    }
    if let (Some(fixed), Some(width)) = (capabilities.dimensions(), widths.iter().next()) {
        if usize::try_from(fixed).ok() != Some(*width) {
            return Err(Violation::WrongWidth {
                expected: fixed,
                found: *width,
            });
        }
    }
    if answer.model.provider != expected.provider {
        return Err(Violation::WrongProvider {
            expected: expected.provider.to_string(),
            found: answer.model.provider.to_string(),
        });
    }

    let again = model.embed(request).await?;
    if again.embeddings != answer.embeddings {
        return Err(Violation::NotDeterministic);
    }
    Ok(())
}
