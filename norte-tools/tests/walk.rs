//! Real filesystem traversal through the public SDK.
#![cfg(not(target_arch = "wasm32"))]
use norte_core::{Error, Result, ToolContext};
use norte_tools::files::{FileEntry, FileSystem, LocalFileSystem, WalkLimits};
use norte_tools::{SearchLimits, SearchRequest, SearchTool};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct Tree(PathBuf);
impl Tree {
    fn new() -> Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "norte-walk-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn limits() -> WalkLimits {
    WalkLimits {
        max_depth: 4,
        max_entries: 10,
        max_files: 6,
    }
}
async fn names(path: &Path, limits: SearchLimits) -> Result<Vec<String>> {
    let tool = SearchTool::new(Arc::new(LocalFileSystem), path.into(), limits);
    let result = tool
        .search(
            &ToolContext::new(),
            SearchRequest {
                name: Some("txt$".into()),
                directory: None,
                content: None,
            },
        )
        .await?;
    Ok(result.matches.into_iter().map(|hit| hit.path).collect())
}

#[tokio::test]
async fn nested_order_and_depth() -> Result<()> {
    let tree = Tree::new()?;
    fs::create_dir_all(tree.0.join("a/b"))?;
    for file in ["z.txt", "a-file.txt", "a/z.txt", "a/b/c.txt", "a/é.txt"] {
        fs::write(tree.0.join(file), "")?;
    }
    assert_eq!(
        names(&tree.0, SearchLimits::default()).await?,
        ["a/b/c.txt", "a/z.txt", "a/é.txt", "a-file.txt", "z.txt"]
    );
    assert_eq!(
        names(
            &tree.0,
            SearchLimits {
                max_depth: 1,
                ..SearchLimits::default()
            }
        )
        .await?,
        ["a/z.txt", "a/é.txt", "a-file.txt", "z.txt"]
    );
    assert_eq!(
        names(
            &tree.0,
            SearchLimits {
                max_depth: 0,
                ..SearchLimits::default()
            }
        )
        .await?,
        ["a-file.txt", "z.txt"]
    );
    Ok(())
}

#[tokio::test]
async fn listing_fails_before_disclosing_an_arbitrary_subset() -> Result<()> {
    let tree = Tree::new()?;
    fs::create_dir(tree.0.join("d"))?;
    for i in 0..128 {
        fs::write(tree.0.join(i.to_string()), "")?;
    }
    for budget in [
        SearchLimits {
            max_entries: 3,
            ..SearchLimits::default()
        },
        SearchLimits {
            max_files: 3,
            ..SearchLimits::default()
        },
        SearchLimits {
            max_entries: 128,
            ..SearchLimits::default()
        },
    ] {
        assert!(matches!(
            names(&tree.0, budget).await,
            Err(Error::LimitExceeded { .. })
        ));
    }
    Ok(())
}

#[tokio::test]
async fn handle_keeps_the_original_object_and_caps_reads() -> Result<()> {
    let tree = Tree::new()?;
    let path = tree.0.join("a");
    fs::write(&path, "original")?;
    let ctx = ToolContext::new();
    let mut cursor = LocalFileSystem.walk(&tree.0, &ctx, limits()).await?;
    let Some(FileEntry::File { file, .. }) = cursor.next(&ctx).await? else {
        return Err(Error::InvalidInput("missing file".into()));
    };
    fs::rename(&path, tree.0.join("old"))?;
    fs::write(path, "replacement")?;
    assert_eq!(file.read(&ctx, 4).await?, b"orig");
    cursor.finish(&ctx).await
}

#[tokio::test]
async fn cancellation_blocks_binding_advances_reads_and_finish() -> Result<()> {
    let tree = Tree::new()?;
    fs::write(tree.0.join("a"), "hello")?;
    let ctx = ToolContext::new();
    let mut cursor = LocalFileSystem.walk(&tree.0, &ctx, limits()).await?;
    let Some(FileEntry::File { file, .. }) = cursor.next(&ctx).await? else {
        return Err(Error::InvalidInput("missing file".into()));
    };
    ctx.cancellation().cancel();
    assert!(matches!(file.read(&ctx, 4).await, Err(Error::Cancelled)));
    assert!(matches!(cursor.next(&ctx).await, Err(Error::Cancelled)));
    assert!(matches!(cursor.finish(&ctx).await, Err(Error::Cancelled)));
    assert!(matches!(
        LocalFileSystem.walk(&tree.0, &ctx, limits()).await,
        Err(Error::Cancelled)
    ));
    Ok(())
}

#[tokio::test]
async fn missing_and_disappearing_directories_fail() -> Result<()> {
    let tree = Tree::new()?;
    let dir = tree.0.join("dir");
    assert!(matches!(
        names(&dir, SearchLimits::default()).await,
        Err(Error::Io(_))
    ));
    fs::create_dir(&dir)?;
    let ctx = ToolContext::new();
    let mut cursor = LocalFileSystem.walk(&tree.0, &ctx, limits()).await?;
    assert!(matches!(
        cursor.next(&ctx).await?,
        Some(FileEntry::SkipNonFile)
    ));
    fs::remove_dir(dir)?;
    assert!(matches!(cursor.next(&ctx).await, Err(Error::Io(_))));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn links_cycles_sockets_and_pipes_are_charged_but_never_read() -> Result<()> {
    use std::os::unix::{fs::symlink, net::UnixListener};
    let tree = Tree::new()?;
    symlink(&tree.0, tree.0.join("cycle"))?;
    let _socket = UnixListener::bind(tree.0.join("socket.txt"))?;
    assert!(
        std::process::Command::new("mkfifo")
            .arg(tree.0.join("pipe.txt"))
            .status()?
            .success()
    );
    fs::write(tree.0.join("real.txt"), "text")?;
    symlink("real.txt", tree.0.join("alias.txt"))?;
    assert_eq!(names(&tree.0, SearchLimits::default()).await?, ["real.txt"]);
    assert!(matches!(
        names(
            &tree.0,
            SearchLimits {
                max_entries: 4,
                ..SearchLimits::default()
            }
        )
        .await,
        Err(Error::LimitExceeded { .. })
    ));
    Ok(())
}

#[tokio::test]
async fn binary_and_invalid_text_do_not_match() -> Result<()> {
    let tree = Tree::new()?;
    for (file, bytes) in [("binary", b"x\0"), ("invalid", b"x\xff"), ("text", b"x\n")] {
        fs::write(tree.0.join(file), bytes)?;
    }
    let tool = SearchTool::new(
        Arc::new(LocalFileSystem),
        tree.0.clone(),
        SearchLimits::default(),
    );
    let output = tool
        .search(
            &ToolContext::new(),
            SearchRequest {
                name: None,
                directory: None,
                content: Some("x".into()),
            },
        )
        .await?;
    assert_eq!(output.matches.len(), 1);
    assert_eq!(
        output.matches.first().map(|m| m.path.as_str()),
        Some("text")
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn unrepresentable_file_names_charge_the_file_budget() -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let tree = Tree::new()?;
    fs::write(tree.0.join(std::ffi::OsStr::from_bytes(b"\xff")), "x")?;
    let ctx = ToolContext::new();
    let mut cursor = LocalFileSystem.walk(&tree.0, &ctx, limits()).await?;
    assert!(matches!(
        cursor.next(&ctx).await?,
        Some(FileEntry::SkipFile)
    ));
    cursor.finish(&ctx).await?;
    fs::write(tree.0.join("a.txt"), "x")?;
    assert!(matches!(
        names(
            &tree.0,
            SearchLimits {
                max_files: 1,
                ..SearchLimits::default()
            }
        )
        .await,
        Err(Error::LimitExceeded { .. })
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn permissions_are_propagated_when_enforced() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let tree = Tree::new()?;
    let old = fs::metadata(&tree.0)?.permissions();
    fs::set_permissions(&tree.0, fs::Permissions::from_mode(0o000))?;
    let denied = fs::read_dir(&tree.0).is_err();
    let result = names(&tree.0, SearchLimits::default()).await;
    fs::set_permissions(&tree.0, old)?;
    if denied {
        assert!(
            matches!(result,Err(Error::Io(e)) if e.kind()==std::io::ErrorKind::PermissionDenied)
        );
    }
    Ok(())
}
