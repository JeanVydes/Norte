//! Incremental component-order traversal. A listing is complete or it fails.
use super::{FileCursor, FileEntry, FileHandle, WalkLimits, active, blocking};
use async_trait::async_trait;
use norte_core::{Error, Result, ToolContext};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

struct Cursor(Option<Walk>);
struct Walk {
    pending: Vec<Step>,
    limits: WalkLimits,
    entries: usize,
    files: usize,
}
enum Step {
    List(PathBuf, String, usize, Metadata),
    Yield(FileEntry),
}
struct Handle(File);

pub(super) async fn walk(
    root: &Path,
    context: &ToolContext,
    limits: WalkLimits,
) -> Result<Box<dyn FileCursor>> {
    active(context)?;
    let root = root.to_owned();
    let first = blocking(move || {
        let path = root.canonicalize()?;
        let meta = fs::metadata(&path)?;
        if !meta.is_dir() {
            return Err(io::Error::from(io::ErrorKind::NotADirectory).into());
        }
        Ok(Step::List(path, String::new(), 0, meta))
    })
    .await?;
    active(context)?;
    Ok(Box::new(Cursor(Some(Walk {
        pending: vec![first],
        limits,
        entries: 0,
        files: 0,
    }))))
}

#[async_trait]
impl FileCursor for Cursor {
    async fn next(&mut self, context: &ToolContext) -> Result<Option<FileEntry>> {
        active(context)?;
        let mut state = self
            .0
            .take()
            .ok_or_else(|| Error::InvalidInput("walk interrupted".into()))?;
        let ctx = context.clone();
        let (state, entry) = blocking(move || {
            let entry = state.advance(&ctx)?;
            Ok((state, entry))
        })
        .await?;
        self.0 = Some(state);
        active(context)?;
        Ok(entry)
    }
    async fn finish(self: Box<Self>, context: &ToolContext) -> Result<()> {
        active(context)
    }
}

fn charge(count: &mut usize, limit: usize, what: &str) -> Result<()> {
    if *count >= limit {
        return Err(Error::LimitExceeded {
            what: what.into(),
            limit,
        });
    }
    *count = count.saturating_add(1);
    Ok(())
}

impl Walk {
    fn advance(&mut self, context: &ToolContext) -> Result<Option<FileEntry>> {
        while let Some(step) = self.pending.pop() {
            active(context)?;
            match step {
                Step::Yield(entry) => return Ok(Some(entry)),
                Step::List(path, prefix, depth, meta) => {
                    self.list(context, &path, &prefix, depth, &meta)?;
                }
            }
        }
        Ok(None)
    }

    fn list(
        &mut self,
        ctx: &ToolContext,
        path: &Path,
        prefix: &str,
        depth: usize,
        expected: &Metadata,
    ) -> Result<()> {
        #[cfg(target_os = "linux")]
        let directory = pin(path)?;
        #[cfg(target_os = "linux")]
        let listing_path = {
            validate(expected, &directory.metadata()?)?;
            descriptor_path(&directory)
        };
        #[cfg(not(target_os = "linux"))]
        let listing_path = {
            validate(expected, &fs::symlink_metadata(path)?)?;
            path.to_owned()
        };
        let mut listing = Vec::new();
        let mut entries = fs::read_dir(listing_path)?;
        loop {
            active(ctx)?;
            let Some(entry) = entries.next() else { break };
            let entry = entry?;
            charge(
                &mut self.entries,
                self.limits.max_entries,
                "filesystem entries",
            )?;
            let meta = entry.metadata()?;
            if meta.is_file() {
                charge(&mut self.files, self.limits.max_files, "filesystem files")?;
            }
            let name = entry.file_name();
            let label = name
                .to_str()
                .filter(|s| !s.contains('\\'))
                .map(|s| format!("{prefix}{s}"))
                .filter(|s| s.len() <= 4096);
            // Deferred subdirectories outlive the listing descriptor.
            let child = if meta.is_dir() {
                path.join(&name)
            } else {
                entry.path()
            };
            let step = self.inspect(child, label, depth, meta)?;
            listing.push((name, step));
        }
        listing.sort_unstable_by(|a, b| a.0.as_encoded_bytes().cmp(b.0.as_encoded_bytes()));
        for (_, step) in listing.into_iter().rev() {
            active(ctx)?;
            if matches!(step, Step::List(..)) {
                self.pending.push(step);
                self.pending.push(Step::Yield(FileEntry::SkipNonFile));
            } else {
                self.pending.push(step);
            }
        }
        Ok(())
    }

    fn inspect(
        &self,
        path: PathBuf,
        label: Option<String>,
        depth: usize,
        meta: Metadata,
    ) -> Result<Step> {
        if meta.is_dir() && depth < self.limits.max_depth {
            let Some(name) = label else {
                return Ok(Step::Yield(FileEntry::SkipNonFile));
            };
            return Ok(Step::List(
                path,
                format!("{name}/"),
                depth.saturating_add(1),
                meta,
            ));
        }
        if !meta.is_file() {
            return Ok(Step::Yield(FileEntry::SkipNonFile));
        }
        let Some(path_label) = label else {
            return Ok(Step::Yield(FileEntry::SkipFile));
        };
        let file = pin(&path)?;
        validate(&meta, &file.metadata()?)?;
        Ok(Step::Yield(FileEntry::File {
            path: path_label,
            file: Box::new(Handle(file)),
        }))
    }
}

#[cfg(target_os = "linux")]
fn descriptor_path(file: &File) -> PathBuf {
    use std::os::fd::AsRawFd;
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn pin(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        #[cfg(target_os = "linux")]
        options.custom_flags(nix::libc::O_PATH | nix::libc::O_NOFOLLOW);
        #[cfg(not(target_os = "linux"))]
        options.custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOFOLLOW | nix::libc::O_NOCTTY);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    Ok(options.open(path)?)
}

fn validate(expected: &Metadata, actual: &Metadata) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (expected.dev(), expected.ino()) != (actual.dev(), actual.ino()) {
            return Err(io::Error::other("filesystem object replaced").into());
        }
    }
    if expected.file_type() != actual.file_type() {
        return Err(io::Error::other("filesystem object changed type").into());
    }
    Ok(())
}

#[async_trait]
impl FileHandle for Handle {
    async fn read(self: Box<Self>, context: &ToolContext, cap: usize) -> Result<Vec<u8>> {
        active(context)?;
        let ctx = context.clone();
        let bytes = blocking(move || {
            let mut bytes = Vec::new();
            #[cfg(target_os = "linux")]
            let mut file = {
                // O_PATH pins the object without activating a device driver.
                File::open(descriptor_path(&self.0))?
            };
            #[cfg(not(target_os = "linux"))]
            let mut file = self.0;
            while bytes.len() < cap {
                active(&ctx)?;
                let room = 8192.min(cap.saturating_sub(bytes.len()));
                let n = (&mut file).take(room as u64).read_to_end(&mut bytes)?;
                if n < room {
                    break;
                }
            }
            Ok(bytes)
        })
        .await?;
        active(context)?;
        Ok(bytes)
    }
}
