//! The bounded capture of a command's output: the head, the rolling tail and
//! the shared buffers the streams write into.

mod buffers;
mod decode_types;
pub(crate) mod reader;

pub(super) use buffers::{Captured, SharedCapture};
pub(super) use decode_types::{Decode, Decoded};
pub(super) use reader::{StreamReader, StreamRole};
