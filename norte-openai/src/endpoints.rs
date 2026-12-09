//! Native resources with two representations: a default transport path and an
//! immutable, versioned selector inside Batch records. A profile may override
//! the former without altering the latter.
pub(crate) struct V1Resource {
    pub(crate) relative: &'static str,
    pub(crate) batch_selector: &'static str,
}
macro_rules! resource {
    ($path:literal) => {
        V1Resource {
            relative: $path,
            batch_selector: concat!("/v1/", $path),
        }
    };
}
pub(crate) const CHAT: V1Resource = resource!("chat/completions");
pub(crate) const RESPONSES: V1Resource = resource!("responses");
pub(crate) const EMBEDDINGS: V1Resource = resource!("embeddings");
pub(crate) const MODERATIONS: V1Resource = resource!("moderations");
