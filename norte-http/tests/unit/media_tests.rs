//! The default media port: ingesting output, resolving stored parts, and
//! reviving expired provider files without duplicating uploads.

use std::sync::Arc;

use norte_core::{BlobId, MediaKind, MediaSource, ProviderFileRef};

#[path = "media_tests/support.rs"]
mod support;
use super::*;
use support::{
    ExpiringFiles, FakeFiles, MemoryBlobs, RecordingFiles, expired, media, media_file, mime,
    provider, provider_file,
};

#[tokio::test]
async fn a_provider_file_output_is_ingested_into_a_blob() {
    let blobs = MemoryBlobs::default();
    let media = media().with_provider_files(Arc::new(FakeFiles::new(b"doc")));

    let ingested = media
        .ingest(provider_file("vendor-1", None, None), &blobs)
        .await
        .expect("ingest");

    assert_eq!(ingested.source, MediaSource::Blob(BlobId::of(b"doc")));
}

#[tokio::test]
async fn a_stored_blob_resolves_to_inline_bytes() {
    let blobs = MemoryBlobs::default();
    let id = blobs.put(b"abc").await.expect("put");

    let part = MediaPart::new(MediaKind::Image, MediaSource::Blob(id), mime());
    let resolved = media().resolve(part, &blobs).await.expect("resolve");

    assert_eq!(resolved.source, MediaSource::Inline(b"abc".to_vec()));
}

#[tokio::test]
async fn a_fresh_provider_file_is_forwarded_untouched() {
    let blobs = MemoryBlobs::default();
    let media = media().with_provider_files(Arc::new(FakeFiles::new(b"x")));

    let part = provider_file("fresh", None, None);
    let resolved = media.resolve(part.clone(), &blobs).await.expect("resolve");

    assert_eq!(resolved.source, part.source);
}

#[tokio::test]
async fn an_expired_provider_file_is_revived_from_its_blob_once() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    let files = Arc::new(FakeFiles::new(b"doc"));
    let media = media().with_provider_files(files.clone());

    let part = provider_file("old", Some(expired()), Some(blob));
    let first = media.resolve(part.clone(), &blobs).await.expect("first");
    let second = media.resolve(part, &blobs).await.expect("second");

    assert_eq!(first.source, second.source);
    assert_eq!(files.uploads(), 1);
    let MediaSource::ProviderFile(file) = &first.source else {
        panic!("expected a provider file");
    };
    assert_ne!(file.reference.id, "old");
}

/// A cached reference that has itself expired is not handed back: the
/// provider's expiration is the only thing that says a reference still works.
#[tokio::test]
async fn a_cached_reference_that_expired_is_revived_again() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    let files = Arc::new(FakeFiles::new(b"doc"));
    let media = media().with_provider_files(files.clone());
    let key = ("test".to_owned(), "old".to_owned(), None);
    media.restored.remember(
        key,
        Restored {
            reference: ProviderFileRef::new(provider(), "stale"),
            expires_at: Some(expired()),
        },
    );

    let resolved = media
        .resolve(provider_file("old", Some(expired()), Some(blob)), &blobs)
        .await
        .expect("resolve");

    assert_eq!(files.uploads(), 1);
    let MediaSource::ProviderFile(file) = &resolved.source else {
        panic!("expected a provider file");
    };
    assert_ne!(file.reference.id, "stale");
}

/// A gate is released on the paths that never reach the end: an error and a
/// cancelled revival leave nothing behind in the map.
#[tokio::test]
async fn a_failed_revival_releases_its_gate() {
    let blobs = MemoryBlobs::default();
    // A port with no file capability: the revival fails after taking the gate.
    let media = media();

    let part = provider_file("old", Some(expired()), Some(BlobId::of(b"doc")));
    let error = media
        .resolve(part.clone(), &blobs)
        .await
        .expect_err("no port");
    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
    assert!(
        media.revival.gates_empty(),
        "the gate of a failed revival is released"
    );

    // And the next resolution of the same file takes a fresh gate instead of
    // waiting on one nobody holds.
    let error = media.resolve(part, &blobs).await.expect_err("no port");
    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
}

/// Two resolutions of the same expired file that run at once upload it once.
#[tokio::test]
async fn concurrent_revivals_upload_once() {
    let blobs = Arc::new(MemoryBlobs::default());
    let blob = blobs.put(b"doc").await.expect("put");
    let files = Arc::new(FakeFiles::new(b"doc"));
    let media = media().with_provider_files(files.clone());

    let first = {
        let media = media.clone();
        let blobs = Arc::clone(&blobs);
        tokio::spawn(async move {
            media
                .resolve(provider_file("old", Some(expired()), Some(blob)), &*blobs)
                .await
        })
    };
    let second = {
        let media = media.clone();
        let blobs = Arc::clone(&blobs);
        tokio::spawn(async move {
            media
                .resolve(provider_file("old", Some(expired()), Some(blob)), &*blobs)
                .await
        })
    };
    let (first, second) = tokio::join!(first, second);
    first.expect("task").expect("first");
    second.expect("task").expect("second");

    assert_eq!(files.uploads(), 1);
}

#[tokio::test]
async fn an_expired_provider_file_without_a_blob_is_a_typed_error() {
    let blobs = MemoryBlobs::default();
    let media = media().with_provider_files(Arc::new(FakeFiles::new(b"x")));

    let error = media
        .resolve(provider_file("gone", Some(expired()), None), &blobs)
        .await
        .expect_err("typed error");

    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
}

#[tokio::test]
async fn an_expired_provider_file_whose_blob_is_gone_is_a_typed_error() {
    let blobs = MemoryBlobs::default();
    let media = media().with_provider_files(Arc::new(FakeFiles::new(b"x")));

    let error = media
        .resolve(
            provider_file("gone", Some(expired()), Some(BlobId::of(b"never stored"))),
            &blobs,
        )
        .await
        .expect_err("typed error");

    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
}

#[tokio::test]
async fn an_expired_provider_file_without_a_port_is_a_typed_error() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    // A vendor with no file API: the host wires no port at all.
    let media = media();

    let error = media
        .resolve(provider_file("old", Some(expired()), Some(blob)), &blobs)
        .await
        .expect_err("typed error");

    assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
}

/// The upload a revival sends carries the media's own type and a filename
/// derived from it: the port knows nothing about media kinds.
#[tokio::test]
async fn a_revival_uploads_with_the_media_type() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    let files = Arc::new(RecordingFiles::default());
    let media = media().with_provider_files(files.clone());

    media
        .resolve(provider_file("old", Some(expired()), Some(blob)), &blobs)
        .await
        .expect("resolve");

    let requests = files.requests.lock().expect("lock");
    let request = requests.first().expect("one upload");
    assert_eq!(request.mime, mime());
    assert_eq!(request.filename, "media.pdf");
}

/// A persisted reference written before the field names changed still reads:
/// `file_id` is the id it always was, and `scope` is simply absent.
#[test]
fn an_old_persisted_reference_still_reads() {
    // The shape a store wrote: the media part carries its kind, its type and the
    // source, and the source is adjacently tagged.
    let json = r#"{"kind":"document","source":{"source":"provider_file","value":{"reference":{"provider":"openai","id":"file-abc"},"expires_at":null,"blob":null}},"mime":"application/pdf","metadata":{}}"#;
    let part: MediaPart = serde_json::from_str(json).expect("reads");
    let MediaSource::ProviderFile(file) = &part.source else {
        panic!("expected a provider file");
    };
    assert_eq!(file.reference.id, "file-abc");
    assert_eq!(file.reference.scope, None);
    assert_eq!(file.expires_at, None);
    assert_eq!(file.blob, None);
}

/// The provider's expiration of the fresh reference is kept on the resolved
/// media, instead of being dropped: it is the only thing that says when it
/// stops working, and a later turn must be able to revive it again.
#[tokio::test]
async fn a_revived_reference_keeps_its_provider_expiration() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    let expires = chrono::Utc::now() + chrono::Duration::hours(1);
    let files = Arc::new(ExpiringFiles {
        expires_at: expires,
    });
    let media = media().with_provider_files(files);

    let resolved = media
        .resolve(provider_file("old", Some(expired()), Some(blob)), &blobs)
        .await
        .expect("resolve");

    let MediaSource::ProviderFile(file) = &resolved.source else {
        panic!("expected a provider file");
    };
    assert_eq!(file.expires_at, Some(expires));
}

/// Two references that share a provider and an id but not a scope are two
/// different files: each is revived on its own.
#[tokio::test]
async fn references_in_different_scopes_do_not_share_a_revived_id() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    let files = Arc::new(FakeFiles::new(b"doc"));
    let media = media().with_provider_files(files.clone());

    let scoped = |scope: &str| {
        let mut part = provider_file("old", Some(expired()), Some(blob));
        if let MediaSource::ProviderFile(file) = &mut part.source {
            file.reference = file.reference.clone().with_scope(scope);
        }
        part
    };
    let first = media.resolve(scoped("project-a"), &blobs).await.expect("a");
    let second = media.resolve(scoped("project-b"), &blobs).await.expect("b");

    assert_eq!(files.uploads(), 2);
    assert_ne!(first.source, second.source);
}

#[test]
fn a_media_file_round_trips() {
    let file = media_file("file-1", Some(expired()), Some(BlobId::of(b"bytes")));
    let json = serde_json::to_string(&file).expect("serializes");
    let back: norte_core::MediaFile = serde_json::from_str(&json).expect("reads");
    assert_eq!(back, file);
}
