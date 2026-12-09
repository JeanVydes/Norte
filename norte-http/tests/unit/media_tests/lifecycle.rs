//! Independent file-port owners, cancellation, scope, and upload lifetime.
use super::*;
use futures_util::poll;
use tokio::sync::Notify;

#[tokio::test]
async fn cancelling_an_owner_promotes_a_waiter_and_cancelling_a_waiter_leaks_nothing() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"bytes").await.expect("put");
    let proceed = Arc::new(Notify::new());
    let files = Arc::new(FakeFiles::new(b"bytes").paused(proceed.clone()));
    let media = media().with_provider_files(files.clone());
    let part = provider_file("old", Some(expired()), Some(blob));

    let mut owner = media.resolve(part.clone(), &blobs);
    let mut cancelled_waiter = media.resolve(part.clone(), &blobs);
    let mut survivor = media.resolve(part, &blobs);
    assert!(poll!(&mut owner).is_pending());
    assert!(poll!(&mut cancelled_waiter).is_pending());
    assert!(poll!(&mut survivor).is_pending());
    assert_eq!(files.uploads(), 1);
    drop(cancelled_waiter);
    drop(owner);
    assert!(media.revival.gates_empty());
    assert!(poll!(&mut survivor).is_pending());
    assert_eq!(files.uploads(), 2);
    proceed.notify_one();
    survivor.await.expect("the new owner completes the upload");
    assert!(media.revival.gates_empty());
}

#[tokio::test]
async fn two_different_keys_can_upload_before_either_finishes() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"bytes").await.expect("put");
    let proceed = Arc::new(Notify::new());
    let files = Arc::new(FakeFiles::new(b"bytes").paused(proceed.clone()));
    let media = media().with_provider_files(files.clone());
    let mut a = media.resolve(provider_file("a", Some(expired()), Some(blob)), &blobs);
    let mut b = media.resolve(provider_file("b", Some(expired()), Some(blob)), &blobs);
    assert!(poll!(&mut a).is_pending());
    assert!(poll!(&mut b).is_pending());
    assert_eq!(files.uploads(), 2);
    proceed.notify_waiters();
    a.await.expect("first");
    b.await.expect("second");
    assert!(media.revival.gates_empty());
}

#[tokio::test]
async fn rebinding_a_clone_never_reuses_the_former_ports_cache() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"bytes").await.expect("put");
    let first = Arc::new(FakeFiles::new(b"bytes"));
    let other = Arc::new(FakeFiles::new(b"bytes"));
    let media = media().with_provider_files(first.clone());
    let part = provider_file("file-1", Some(expired()), Some(blob));
    media.resolve(part.clone(), &blobs).await.expect("first");
    media
        .clone()
        .with_provider_files(other.clone())
        .resolve(part.clone(), &blobs)
        .await
        .expect("rebound");
    media.resolve(part, &blobs).await.expect("cached original");
    assert_eq!(first.uploads(), 1);
    assert_eq!(other.uploads(), 1);
}

#[tokio::test]
async fn a_port_cannot_revive_a_scoped_file_with_an_unscoped_reference() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"bytes").await.expect("put");
    let files = Arc::new(FakeFiles::new(b"bytes"));
    let media = media().with_provider_files(files.clone());
    let mut part = provider_file("old", Some(expired()), Some(blob));
    if let MediaSource::ProviderFile(file) = &mut part.source {
        file.reference = file.reference.clone().with_scope("work");
    }
    for _ in 0..2 {
        let error = media
            .resolve(part.clone(), &blobs)
            .await
            .expect_err("wrong returned scope");
        assert!(matches!(error, Error::ProviderFileUnavailable { .. }));
    }
    assert_eq!(
        files.uploads(),
        2,
        "a mismatched reference was never cached"
    );
}

#[tokio::test]
async fn a_port_cannot_revive_a_file_with_an_already_expired_reference() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"bytes").await.expect("put");
    let media = media().with_provider_files(Arc::new(ExpiringFiles {
        expires_at: expired(),
    }));
    assert!(matches!(
        media
            .resolve(provider_file("old", Some(expired()), Some(blob)), &blobs)
            .await,
        Err(Error::ProviderFileUnavailable { .. })
    ));
}

#[tokio::test]
async fn a_non_successful_media_url_is_not_persisted_as_a_blob() {
    struct Gone;
    impl HttpTransport for Gone {
        fn send(&self, _request: HttpRequest) -> crate::port::TransportFuture<'_> {
            Box::pin(async {
                Ok(crate::HttpResponse {
                    head: crate::HttpHead {
                        status: 404,
                        retry_count: 0,
                        request_id: None,
                        headers: crate::Headers::new(),
                    },
                    body: Box::pin(futures_util::stream::once(async {
                        Ok(bytes::Bytes::from_static(b"not found"))
                    })),
                })
            })
        }
    }

    let blobs = MemoryBlobs::default();
    let media = HttpMedia::new(Arc::new(Gone));
    let part = MediaPart::new(
        MediaKind::Document,
        MediaSource::Url("https://media.example/deleted".to_owned()),
        mime(),
    );
    assert!(
        matches!(media.ingest(part, &blobs).await, Err(Error::Provider(error)) if error.status == Some(404))
    );
    assert!(
        !blobs
            .contains(BlobId::of(b"not found"))
            .await
            .expect("contains")
    );
}

#[tokio::test]
async fn a_waiter_on_a_successful_upload_observes_the_same_completed_reference() {
    let blobs = MemoryBlobs::default();
    let blob = blobs.put(b"doc").await.expect("put");
    let proceed = Arc::new(Notify::new());
    let files = Arc::new(FakeFiles::new(b"doc").paused(proceed.clone()));
    let media = media().with_provider_files(files.clone());
    let part = provider_file("waiting", Some(expired()), Some(blob));
    let mut owner = media.resolve(part.clone(), &blobs);
    let mut waiter = media.resolve(part, &blobs);
    assert!(poll!(&mut owner).is_pending());
    assert!(poll!(&mut waiter).is_pending());
    proceed.notify_one();
    let first = owner.await.expect("owner");
    let next = waiter.await.expect("waiter");
    assert_eq!(first, next);
    assert_eq!(files.uploads(), 1);
    assert!(media.revival.gates_empty());
}
