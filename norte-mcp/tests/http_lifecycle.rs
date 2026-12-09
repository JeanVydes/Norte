//! Drive the public client through an in-memory HTTP port. One-shot exchanges
//! make ordering deterministic; the watchdog is only a deadlock detector.
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use norte_http::port::{Body, HttpHead, HttpMethod, HttpRequest, HttpResponse, TransportFuture};
use norte_http::{Headers, HttpTransport as Port};
use norte_mcp::{ClientOptions, HttpTransport, McpClient, McpError, PROTOCOL_VERSION};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

type Fixture<T> = Result<T, Box<dyn std::error::Error>>;
type Exchange = (HttpRequest, oneshot::Sender<HttpResponse>);
struct PortProbe(mpsc::UnboundedSender<Exchange>);

impl Port for PortProbe {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(async move {
            let (send, recv) = oneshot::channel();
            self.0
                .send((request, send))
                .map_err(|_| norte_core::Error::Other("fixture closed".into()))?;
            recv.await
                .map_err(|_| norte_core::Error::Other("fixture response closed".into()))
        })
    }
}

fn response(status: u16, kind: &str, bytes: Bytes) -> HttpResponse {
    let mut headers = Headers::new();
    assert!(
        headers.append("content-type", kind).is_ok(),
        "fixture content type must be valid"
    );
    HttpResponse {
        head: HttpHead {
            status,
            headers,
            retry_count: 0,
            request_id: None,
        },
        body: Box::pin(stream::once(async move { Ok(bytes) })),
    }
}

fn id(request: &HttpRequest) -> Fixture<Value> {
    let Body::Bytes { bytes, .. } = &request.body else {
        return Err("expected fixture JSON".into());
    };
    serde_json::from_slice::<Value>(bytes)?
        .get("id")
        .cloned()
        .ok_or_else(|| "missing request id".into())
}

async fn setup(get: bool) -> Fixture<(McpClient, mpsc::UnboundedReceiver<Exchange>)> {
    let (wire, mut exchanges) = mpsc::unbounded_channel();
    let mut tcp = HttpTransport::new("http://localhost/mcp", Arc::new(PortProbe(wire)))?;
    if get {
        tcp.start_stream();
    }
    let handshake = async {
        let (init, tx) = exchanges.recv().await.ok_or("initialize not sent")?;
        assert!(init.headers.get("mcp-session-id").is_none());
        let body = json!({"jsonrpc":"2.0","id":id(&init)?,"result":{"protocolVersion":PROTOCOL_VERSION,"serverInfo":{"name":"probe","version":"1"},"capabilities":{}}});
        let mut answer = response(200, "application/json", body.to_string().into());
        answer
            .head
            .headers
            .append("mcp-session-id", "fixture-session")?;
        tx.send(answer).map_err(|_| "initialize closed")?;
        let (notice, tx) = exchanges.recv().await.ok_or("initialized not sent")?;
        assert_eq!(
            notice.headers.get("mcp-session-id"),
            Some("fixture-session")
        );
        assert_eq!(
            notice.headers.get("mcp-protocol-version"),
            Some(PROTOCOL_VERSION)
        );
        tx.send(response(202, "text/plain", Bytes::new()))
            .map_err(|_| "initialized closed")?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let (client, handshake) =
        tokio::join!(McpClient::connect(tcp, ClientOptions::default()), handshake);
    handshake?;
    Ok((client?, exchanges))
}

#[tokio::test]
async fn concurrent_posts_with_event_ids_are_independent() {
    let (client, mut exchanges) = setup(false).await.expect("handshake");
    let first = client.request("first", None);
    tokio::pin!(first);
    let (one, tx) = tokio::select! { outcome = &mut first => panic!("{outcome:?}"), sent = exchanges.recv() => sent.expect("first") };
    let (release, hold) = oneshot::channel::<Bytes>();
    let mut first_stream = response(200, "text/event-stream", Bytes::new());
    first_stream.body = Box::pin(stream::iter([Ok(Bytes::from_static(b"id: first-notice\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n"))]).chain(stream::once(async move {Ok(hold.await.expect("release"))})));
    tx.send(first_stream).expect("first head");
    let second = client.request("second", None);
    let server = async {
        let (two, tx) = exchanges.recv().await.expect("second");
        let message = |id: Value, tag: &str| -> Bytes {
            let result = json!({"jsonrpc":"2.0","id":id,"result":tag});
            format!("id: {tag}\ndata: {result}\n\n").into()
        };
        tx.send(response(
            200,
            "text/event-stream",
            message(id(&two).expect("id"), "second"),
        ))
        .expect("second head");
        (message(id(&one).expect("id"), "first"), release)
    };
    let run = async {
        tokio::select! {
            result = &mut first => panic!("first ended before release: {result:?}"),
            (result,(bytes,release)) = async {tokio::join!(second,server)} => {
                assert_eq!(result.expect("independent second"), "second");
                release.send(bytes).expect("release first");
            }
        }
        assert_eq!(first.await.expect("first"), "first");
    };
    tokio::time::timeout(Duration::from_secs(3), run)
        .await
        .expect("no circular wait");
}

async fn expires(get: bool) -> Fixture<()> {
    let (client, mut exchanges) = setup(get).await?;
    let work = async {
        let mut get_tx = None;
        let mut post_tx = None;
        while post_tx.is_none() || (get && get_tx.is_none()) {
            let (req, tx) = exchanges.recv().await.ok_or("exchange not sent")?;
            assert_eq!(req.headers.get("mcp-session-id"), Some("fixture-session"));
            if req.method == HttpMethod::Get {
                get_tx = Some(tx);
            } else {
                post_tx = Some(tx);
            }
        }
        let tx =
            if get { get_tx.take() } else { post_tx.take() }.ok_or("missing expiring request")?;
        tx.send(response(404, "text/plain", Bytes::new()))
            .map_err(|_| "expiration closed")?;
        // Keep any other exchange pending, so release comes only from cancellation.
        Ok::<_, Box<dyn std::error::Error>>((get_tx, post_tx))
    };
    let (result, held) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(client.ping(), work)
    })
    .await?;
    let _hold = held?;
    assert!(matches!(result, Err(McpError::SessionExpired)));
    assert!(matches!(client.ping().await, Err(McpError::SessionExpired)));
    assert!(exchanges.try_recv().is_err(), "no request after expiration");
    Ok(())
}

#[tokio::test]
async fn get_404_releases_a_post_waiting_on_its_head() {
    expires(true).await.expect("GET expiration");
}
#[tokio::test]
async fn post_404_terminates_the_same_connection() {
    expires(false).await.expect("POST expiration");
}

#[tokio::test]
async fn drop_releases_a_live_get_without_spawning_cleanup() {
    let (client, mut exchanges) = setup(true).await.expect("handshake");
    let (get, mut tx) = exchanges.recv().await.expect("GET started");
    assert_eq!(get.method, HttpMethod::Get);
    drop(client);
    tokio::time::timeout(Duration::from_secs(3), tx.closed())
        .await
        .expect("owned GET was dropped");
    assert!(exchanges.recv().await.is_none(), "no detached DELETE");
}

#[tokio::test]
async fn explicit_shutdown_deletes_once() {
    let (client, mut exchanges) = setup(false).await.expect("handshake");
    let server = async {
        let (req, tx) = exchanges.recv().await.expect("DELETE");
        assert_eq!(req.method, HttpMethod::Delete);
        assert_eq!(
            req.headers.get("mcp-protocol-version"),
            Some(PROTOCOL_VERSION)
        );
        tx.send(response(405, "text/plain", Bytes::new()))
            .expect("optional delete");
    };
    let (result, ()) = tokio::join!(client.shutdown(), server);
    result.expect("shutdown");
    client.shutdown().await.expect("idempotent");
    assert!(exchanges.try_recv().is_err());
}

#[tokio::test]
async fn a_get_interruption_resumes_only_its_delivered_cursor() {
    let (client, mut exchanges) = setup(true).await.expect("handshake");
    let (first, tx) = exchanges.recv().await.expect("initial GET");
    assert!(first.headers.get("last-event-id").is_none());
    let mut answer = response(200, "text/event-stream", Bytes::new());
    answer.body = Box::pin(stream::iter([
        Ok(Bytes::from_static(b"id: retained\n\n")),
        Err(norte_core::Error::Other("scripted disconnect".into())),
    ]));
    tx.send(answer).expect("GET head");
    let (next, tx) = tokio::time::timeout(Duration::from_secs(3), exchanges.recv())
        .await
        .expect("retry")
        .expect("GET");
    assert_eq!(next.method, HttpMethod::Get);
    assert_eq!(next.headers.get("last-event-id"), Some("retained"));
    tx.send(response(405, "text/plain", Bytes::new()))
        .expect("stop GET");
    drop(client);
}

#[tokio::test]
async fn explicit_shutdown_releases_an_admitted_request() {
    let (client, mut exchanges) = setup(false).await.expect("handshake");
    let call = client.ping();
    tokio::pin!(call);
    let (_, mut pending_head) = tokio::select! {
        result = &mut call => panic!("unexpected early ping: {result:?}"),
        request = exchanges.recv() => request.expect("admitted"),
    };
    let peer = async {
        let (delete, tx) = exchanges.recv().await.expect("delete");
        assert_eq!(delete.method, HttpMethod::Delete);
        tx.send(response(200, "text/plain", Bytes::new()))
            .expect("acknowledged");
    };
    let (call_result, shutdown, ()) = tokio::join!(call, client.shutdown(), peer);
    assert!(matches!(call_result, Err(McpError::Closed)));
    shutdown.expect("clean shutdown");
    pending_head.closed().await;
}
