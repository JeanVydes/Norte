//! Host-supplied scoped file submissions.
use crate::ProviderFileRef;
/// Semantic operation already encoded in every row of a file.
#[derive(Clone, Copy)]
pub enum FileOperation {
    /// Chat turn.
    Chat,
    /// Text embeddings.
    Embeddings,
    /// Contextualized chunk embeddings.
    ContextualizedEmbeddings,
    /// Query-relative ordering.
    Rerank,
    /// Safety classification.
    Moderations,
}
/// Provider-agnostic, file-backed input; the adapter checks cardinality and supported operation.
pub struct Submission {
    /// Operation common to every record.
    pub operation: FileOperation,
    /// Scoped, previously uploaded JSONL inputs. Some wires accept exactly one.
    pub files: Vec<ProviderFileRef>,
}
