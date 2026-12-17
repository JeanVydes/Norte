//! The `Chat Completions` stream mapping: text, reasoning, tool calls, legacy
//! calls, media, citations, logprobs and usage.
//!
//! They drive the public [`decode_stream`](norte_openai::OpenAiChat::decode_stream),
//! the same mapping `Model::stream` feeds once a stream is opened.

mod shared;

mod ending;
mod reasoning;
mod text;
mod tools;
