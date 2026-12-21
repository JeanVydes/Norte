//! Hard traversal, read and serialized result budgets.
use super::{
    Error, Regex, Result, SearchMatch, SearchOutput, SearchRequest, SearchTool, ToolContext,
    active, compile,
};
use crate::files::{FileCursor, FileEntry, FileHandle, WalkLimits};

struct Scan {
    name: Option<Regex>,
    directory: Option<Regex>,
    content: Option<Regex>,
    previous: Option<String>,
    files: usize,
    bytes: usize,
    matches: usize,
    room: usize,
    output: SearchOutput,
}

impl SearchTool {
    /// Search the explicitly granted source. Content search skips binary and
    /// non-UTF-8 files. Limits yield a conservative truncated prefix.
    ///
    /// # Errors
    /// Invalid filters or source responses, cancellation, authorization or I/O failures.
    pub async fn search(
        &self,
        context: &ToolContext,
        request: SearchRequest,
    ) -> Result<SearchOutput> {
        let (result, cursor) = self.scan(context, request).await?;
        cursor.finish(context).await?;
        active(context)?;
        Ok(result)
    }

    pub(super) async fn scan(
        &self,
        context: &ToolContext,
        request: SearchRequest,
    ) -> Result<(SearchOutput, Box<dyn FileCursor>)> {
        active(context)?;
        let limits = self.limits;
        let output = SearchOutput {
            truncated: false,
            matches: Vec::new(),
        };
        let room = limits
            .max_output_bytes
            .checked_sub(serde_json::to_vec(&output)?.len())
            .ok_or_else(|| Error::LimitExceeded {
                what: "search envelope".into(),
                limit: limits.max_output_bytes,
            })?;
        let mut scan = Scan {
            name: compile(request.name.as_deref())?,
            directory: compile(request.directory.as_deref())?,
            content: compile(request.content.as_deref())?,
            previous: None,
            files: limits.max_files,
            bytes: limits.max_total_bytes,
            matches: limits.max_matches,
            room,
            output,
        };
        let mut cursor = self
            .files
            .walk(
                &self.root,
                context,
                WalkLimits {
                    max_depth: limits.max_depth,
                    max_entries: limits.max_entries,
                    max_files: limits.max_files,
                },
            )
            .await?;
        let mut entries = limits.max_entries;
        loop {
            active(context)?;
            if entries == 0
                || scan.files == 0
                || scan.matches == 0
                || scan.room == 0
                || (scan.content.is_some() && scan.bytes == 0)
            {
                scan.output.truncated = true;
                break;
            }
            entries = entries.saturating_sub(1);
            let entry = cursor.next(context).await?;
            active(context)?;
            match entry {
                None => break,
                Some(FileEntry::SkipNonFile) => (),
                Some(FileEntry::SkipFile) => scan.files = scan.files.saturating_sub(1),
                Some(FileEntry::File { path, file }) => {
                    scan.files = scan.files.saturating_sub(1);
                    if scan.accepts(&path, limits.max_depth)? {
                        scan.visit(context, &path, file, limits.max_file_bytes)
                            .await?;
                    }
                    scan.previous = Some(path);
                }
            }
        }
        active(context)?;
        Ok((scan.output, cursor))
    }
}

impl Scan {
    fn accepts(&self, path: &str, depth: usize) -> Result<bool> {
        if path.len() > 4096
            || path.contains(['\\', '\0'])
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
            || path.matches('/').count() > depth
            || self
                .previous
                .as_deref()
                .is_some_and(|last| path.split('/').cmp(last.split('/')).is_le())
        {
            return Err(Error::InvalidInput(
                "search: invalid or unordered source entry".into(),
            ));
        }
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        Ok(self.name.as_ref().is_none_or(|r| r.is_match(name))
            && self
                .directory
                .as_ref()
                .is_none_or(|r| r.is_match(directory)))
    }

    async fn visit(
        &mut self,
        context: &ToolContext,
        path: &str,
        file: Box<dyn FileHandle>,
        max: usize,
    ) -> Result<()> {
        let Some(pattern) = self.content.clone() else {
            return self.record(path, None);
        };
        let cap = max.saturating_add(1).min(self.bytes);
        active(context)?;
        let data = file.read(context, cap).await?;
        active(context)?;
        if data.len() > cap {
            return Err(Error::LimitExceeded {
                what: "search source bytes".into(),
                limit: cap,
            });
        }
        self.bytes = self.bytes.saturating_sub(data.len());
        if data.len() == cap {
            self.output.truncated = true;
            return Ok(());
        }
        let Ok(text) = std::str::from_utf8(&data) else {
            return Ok(());
        };
        if text.contains('\0') {
            return Ok(());
        }
        for (index, line) in text.lines().enumerate() {
            active(context)?;
            if pattern.is_match(line) {
                self.record(path, Some(index.saturating_add(1)))?;
                if self.room == 0 || self.matches == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    fn record(&mut self, path: &str, line: Option<usize>) -> Result<()> {
        let item = SearchMatch {
            path: path.into(),
            line,
        };
        let cost = serde_json::to_vec(&item)?
            .len()
            .saturating_add(usize::from(!self.output.matches.is_empty()));
        if let Some(remaining) = self.room.checked_sub(cost) {
            self.room = remaining;
            self.matches = self.matches.saturating_sub(1);
            self.output.matches.push(item);
        } else {
            self.room = 0;
        }
        Ok(())
    }
}
