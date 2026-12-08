//! The `Responses` stream mapping, by domain: text, reasoning, tool calls,
//! media, citations, provider tools, logprobs and the transport metadata.
//!
//! They drive the public
//! [`decode_stream`](norte_openai::responses::OpenAiResponses::decode_stream), the
//! same mapping `Model::stream` feeds once a stream is opened.

mod shared;

mod items;
mod logprobs;
mod media;
mod reasoning;
mod text;
