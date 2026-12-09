//! Bound both the number and the serialized size of results retained across pages.
use super::McpClient;
use crate::protocol::PaginatedParams;
use crate::{McpError, McpResult};
use serde_json::Value;
use std::io::{self, Write};

struct Remaining(usize);

impl Write for Remaining {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.checked_sub(bytes.len()).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "MCP listing exceeds its aggregate byte bound",
            )
        })?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl McpClient {
    pub(super) async fn paginate<T, F>(&self, method: &str, mut extract: F) -> McpResult<Vec<T>>
    where
        F: FnMut(Value) -> McpResult<(Vec<T>, Option<String>)>,
    {
        let mut items = Vec::new();
        let mut remaining = Remaining(32 * 1024 * 1024);
        let mut cursor: Option<String> = None;
        // Every cursor seen, so a server that repeats one cannot make this
        // loop forever, and the page count bounds a server that mints new
        // ones without end.
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..self.max_pages {
            let params = match &cursor {
                Some(cursor) => Some(serde_json::to_value(PaginatedParams {
                    cursor: Some(cursor.clone()),
                })?),
                None => None,
            };
            let value = self.request(method, params).await?;
            serde_json::to_writer(&mut remaining, &value)?;
            let (mut page, next) = extract(value)?;
            if items.len().saturating_add(page.len()) > 100_000 {
                return Err(McpError::Protocol(format!("{method} exceeds 100000 items")));
            }
            items.append(&mut page);
            match next {
                Some(next) => {
                    if !seen.insert(next.clone()) {
                        return Err(McpError::Protocol(format!("{method} repeated the cursor")));
                    }
                    cursor = Some(next);
                }
                None => return Ok(items),
            }
        }
        Err(McpError::Protocol(format!(
            "{method} did not end after {} pages",
            self.max_pages
        )))
    }
}
