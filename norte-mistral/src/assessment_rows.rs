//! Native classifier request/response envelopes. Dynamic labels are user/model-defined.
use norte_core::{Error, Result};
use serde::{Deserialize, Serialize};
#[derive(Serialize)]
pub(crate) struct Request<'a, T> {
    pub model: &'a str,
    pub input: T,
}
#[derive(Deserialize)]
pub(crate) struct Rows<R> {
    pub id: String,
    pub model: String,
    pub results: Vec<R>,
    pub usage: Option<crate::assessment_usage::Counts>,
}
impl<R> Rows<R> {
    pub(crate) fn check(&self, n: usize) -> Result<()> {
        if self.results.len() == n {
            Ok(())
        } else {
            Err(Error::Codec(
                "response cardinality does not match inputs".into(),
            ))
        }
    }
}
