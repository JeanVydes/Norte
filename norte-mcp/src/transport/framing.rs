//! The newline-delimited `JSON` framing of a stdio pipe, and the drain of a
//! child's stderr.
//!
//! Both are bounded: a frame and a stderr line are limited, so a peer that
//! writes without a delimiter cannot grow a buffer without end.

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::ChildStderr;

use crate::error::McpError;
use crate::jsonrpc::Message;

/// The largest frame a transport will read before refusing it.
///
/// A tool result can be large, but not unbounded: the cap is what keeps a
/// hostile or broken peer from exhausting the client's memory with one line.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Reads one newline-delimited `JSON-RPC` frame, skipping blank keep-alive lines.
///
/// # Errors
///
/// Returns [`McpError::Io`] on a read failure, [`McpError::Transport`] when a
/// frame passes the bound, and a `JSON` or protocol error when the frame is not
/// a valid `JSON-RPC` message.
pub async fn read_framed<R>(reader: &mut R) -> crate::error::McpResult<Option<Message>>
where
    R: AsyncBufRead + Unpin,
{
    loop {
        let mut line = String::new();
        let mut bounded = tokio::io::AsyncReadExt::take(&mut *reader, MAX_FRAME_BYTES as u64);
        let read = AsyncBufReadExt::read_line(&mut bounded, &mut line).await?;
        if read == 0 {
            return Ok(None);
        }
        if !line.ends_with('\n') && read >= MAX_FRAME_BYTES {
            return Err(McpError::Transport(format!(
                "a frame exceeds the {MAX_FRAME_BYTES} byte limit"
            )));
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(trimmed)?;
        return Message::from_value(value).map(Some);
    }
}

/// Writes one message followed by a newline.
///
/// # Errors
///
/// Returns an error when the message cannot be encoded or the write fails.
///
/// It is not cancellation-safe: a caller cancelled mid-write leaves a partial
/// frame in the pipe, so the only correct reaction to such a cancellation is to
/// discard the transport.
pub async fn write_framed<W>(writer: &mut W, message: &Message) -> crate::error::McpResult<()>
where
    W: AsyncWrite + Unpin,
{
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

/// Drains a child's stderr into the `tracing` log, one bounded line at a time.
pub async fn drain_stderr(stderr: ChildStderr) {
    let mut reader = BufReader::new(stderr);
    // A line is bounded like a frame: a child that writes without a newline
    // cannot grow this buffer without end, and the rest of its output is still
    // drained so it never blocks on a full pipe.
    let mut line: Vec<u8> = Vec::new();
    loop {
        line.clear();
        let mut bounded = tokio::io::AsyncReadExt::take(&mut reader, MAX_FRAME_BYTES as u64);
        match AsyncBufReadExt::read_until(&mut bounded, b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                // The child's own diagnostics, at debug: they can hold anything
                // it prints, a credential included, so they are never promoted
                // to a higher level by this crate.
                tracing::debug!(
                    target: "norte_mcp::stderr",
                    "{}",
                    String::from_utf8_lossy(&line).trim_end()
                );
            }
        }
    }
}
