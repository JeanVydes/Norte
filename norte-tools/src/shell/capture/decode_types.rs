//! What a decode reads and what it produces: the capture it is handed and the
//! text it hands back.

use super::{Captured, SharedCapture};
use crate::shell::ShellRequest;

/// What one result carries, after the streams are read.
pub(crate) struct Decoded {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) truncated: bool,
    pub(crate) summary: Option<String>,
    pub(crate) bytes_read: usize,
}

/// The inputs of [`crate::shell::decode::decode`].
pub(crate) struct Decode<'a> {
    pub(crate) request: &'a ShellRequest,
    pub(crate) stdout: &'a Captured,
    pub(crate) stderr: &'a Captured,
    /// The merged streams, when the request asked for them.
    pub(crate) merged: Option<&'a SharedCapture>,
    pub(crate) cap: usize,
    pub(crate) budget: usize,
}
