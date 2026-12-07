use super::*;
use crate::files::{FileKind, FileSystem, LocalFileSystem};

fn scratch(name: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let ticket = COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory =
        std::env::temp_dir().join(format!("norte-fs-{name}-{}-{ticket}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("scratch");
    directory
}

#[tokio::test]
async fn a_file_over_the_limit_is_refused_by_name() {
    let directory = scratch("limit");
    let path = directory.join("big.txt");
    std::fs::write(&path, "0123456789").expect("write");
    let error = LocalFileSystem
        .read(&path, 4)
        .await
        .expect_err("over the limit");
    assert!(matches!(error, Error::LimitExceeded { limit: 4, .. }));
}

#[tokio::test]
async fn a_missing_file_names_the_path_in_the_error() {
    let directory = scratch("missing");
    let path = directory.join("absent.txt");
    assert_eq!(
        LocalFileSystem.kind(&path).await.expect("kind"),
        FileKind::Missing
    );
    let error = LocalFileSystem
        .read(&path, 1024)
        .await
        .expect_err("missing");
    assert!(error.to_string().contains("absent.txt"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_fifo_is_refused_instead_of_blocking_the_read() {
    let directory = scratch("fifo");
    let path = directory.join("pipe");
    let status = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .expect("mkfifo");
    assert!(status.success());
    assert_eq!(
        LocalFileSystem.kind(&path).await.expect("kind"),
        FileKind::Other
    );
    let error = LocalFileSystem
        .read(&path, 1024)
        .await
        .expect_err("a FIFO must be refused");
    assert!(error.to_string().contains("not a regular file"), "{error}");
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn an_atomic_write_leaves_no_temporary_behind() {
    let directory = scratch("atomic");
    let path = directory.join("kept.txt");
    write_atomic(&path, b"first").expect("write");
    write_atomic(&path, b"second").expect("rewrite");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "second");
    let entries: Vec<String> = std::fs::read_dir(&directory)
        .expect("dir")
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["kept.txt".to_owned()]);
}

#[test]
fn a_plain_path_is_its_own_target() {
    let directory = scratch("plain");
    let path = directory.join("main.rs");
    std::fs::write(&path, "one\n").expect("seed");
    assert_eq!(followed(&path).expect("followed"), path);
    assert_eq!(
        followed(&directory.join("absent.rs")).expect("followed"),
        directory.join("absent.rs")
    );
}

#[cfg(unix)]
#[test]
fn a_write_follows_a_symbolic_link_instead_of_replacing_it() {
    let directory = scratch("symlink");
    let target = directory.join("real.rs");
    std::fs::write(&target, "old\n").expect("seed");
    let link = directory.join("link.rs");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    write_atomic(&link, b"new\n").expect("write");
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "new\n");
    assert!(
        std::fs::symlink_metadata(&link)
            .expect("metadata")
            .file_type()
            .is_symlink(),
        "the link is still a link"
    );
}

#[cfg(unix)]
#[test]
fn a_creation_through_a_link_makes_its_target() {
    let directory = scratch("symlink-create");
    let target = directory.join("made.rs");
    let link = directory.join("link.rs");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    assert!(write_new(&link, b"made\n").expect("create"));
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "made\n");
    assert!(
        std::fs::symlink_metadata(&link)
            .expect("metadata")
            .file_type()
            .is_symlink(),
        "the link is still a link"
    );
}

#[cfg(unix)]
#[test]
fn a_chain_of_links_is_followed_to_its_end() {
    let directory = scratch("chain");
    let target = directory.join("real.rs");
    std::fs::write(&target, "old\n").expect("seed");
    let middle = directory.join("middle.rs");
    std::os::unix::fs::symlink("real.rs", &middle).expect("symlink");
    let first = directory.join("first.rs");
    std::os::unix::fs::symlink("middle.rs", &first).expect("symlink");
    write_atomic(&first, b"new\n").expect("write");
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "new\n");
    for link in [&middle, &first] {
        assert!(
            std::fs::symlink_metadata(link)
                .expect("metadata")
                .file_type()
                .is_symlink(),
            "{} is still a link",
            link.display()
        );
    }
}

#[cfg(unix)]
#[test]
fn a_chain_that_never_ends_is_refused() {
    let directory = scratch("loop");
    let mut previous = directory.join("end.rs");
    std::fs::write(&previous, "old\n").expect("seed");
    for step in 0..MAX_LINK_HOPS {
        let link = directory.join(format!("link-{step}.rs"));
        std::os::unix::fs::symlink(&previous, &link).expect("symlink");
        previous = link;
    }
    let error = write_atomic(&previous, b"new\n").expect_err("a loop");
    assert!(
        error.to_string().contains("too many symbolic links"),
        "{error}"
    );
    assert_eq!(
        std::fs::read_to_string(directory.join("end.rs")).expect("read"),
        "old\n"
    );
}

#[test]
fn a_write_creates_the_parent_directories() {
    let directory = scratch("parents");
    let path = directory.join("a").join("b").join("file.txt");
    write_atomic(&path, b"nested").expect("write");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "nested");
}

#[test]
fn a_creation_writes_when_nothing_is_there() {
    let directory = scratch("new");
    let path = directory.join("fresh.txt");
    let created = write_new(&path, b"first").expect("write");
    assert!(created);
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "first");
    let entries: Vec<String> = std::fs::read_dir(&directory)
        .expect("dir")
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["fresh.txt".to_owned()], "no temporary");
}

#[test]
fn a_creation_that_loses_the_race_leaves_the_winner_alone() {
    let directory = scratch("race");
    let path = directory.join("contested.txt");
    std::fs::write(&path, "the winner\n").expect("seed");

    let created = write_new(&path, b"the loser\n").expect("write");

    assert!(!created, "the file was already there");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "the winner\n",
        "a creation never replaces, even when it decides after the fact"
    );
}

#[cfg(unix)]
#[test]
fn a_staged_temporary_is_never_written_through_an_existing_name() {
    let directory = scratch("symlink");
    let temporary = directory.join("planted.norte-tmp");
    let victim = directory.join("victim.txt");
    std::fs::write(&victim, "untouched\n").expect("victim");
    std::os::unix::fs::symlink(&victim, &temporary).expect("planted link");

    let error = place(&temporary, &victim, b"payload").expect_err("refused");

    assert_eq!(
        error.kind(),
        std::io::ErrorKind::AlreadyExists,
        "the name is claimed with create_new, not opened through"
    );
    assert_eq!(
        std::fs::read_to_string(&victim).expect("read"),
        "untouched\n",
        "whatever a planted link pointed at is still there"
    );
}

#[test]
fn the_temporary_name_is_not_the_target_and_is_not_a_counter() {
    let directory = scratch("names");
    let path = directory.join("file.txt");
    let first = temporary_path(&path);
    let second = temporary_path(&path);

    assert_eq!(first.parent(), path.parent());
    assert_ne!(first, path);
    assert_ne!(first, second, "two names in a row differ");
    assert!(
        first.to_string_lossy().contains(".norte-tmp"),
        "a leftover is recognizable: {}",
        first.display()
    );
}
