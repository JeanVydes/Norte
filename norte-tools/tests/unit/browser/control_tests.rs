use std::{sync::Arc, time::Duration};

use serde_json::json;
use tokio::sync::Mutex;

use super::{BrowserLimits, cdp::Tab};

/// A page socket answers initialization and reports its own identity. No browser
/// is involved, and binding port zero keeps parallel tests independent.
async fn page_socket(id: &'static str) -> Tab {
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio_tungstenite::tungstenite::Message;

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        let mut socket = tokio_tungstenite::accept_async(stream)
            .await
            .expect("handshake");
        while let Some(Ok(Message::Text(text))) = socket.next().await {
            let command: serde_json::Value = serde_json::from_str(&text).expect("command");
            let reply = json!({"id": command["id"], "result": {"targetId": id}});
            if socket
                .send(Message::Text(reply.to_string().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });
    Tab {
        id: id.to_owned(),
        title: "Example".to_owned(),
        url: "about:blank".to_owned(),
        ws_url: format!("ws://{address}"),
    }
}

#[tokio::test]
async fn switching_targets_routes_the_next_command_to_the_new_page_socket() {
    let slot = Arc::new(Mutex::new(None));
    let limits = BrowserLimits::default();
    for id in ["first", "second"] {
        let tab = page_socket(id).await;
        let session = super::cdp::connect_to(&slot, &limits, &tab, true)
            .await
            .expect("connect");
        let reply = session
            .send("Target.getTargetInfo", json!({}), Duration::from_secs(2))
            .await
            .expect("reply");
        assert_eq!(reply["targetId"], id);
    }
}

#[tokio::test]
async fn browser_control_checks_status_before_touching_the_body() {
    use norte_http::port::{
        HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, TransportFuture,
    };

    struct Status(u16);
    impl HttpTransport for Status {
        fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
            assert_eq!(request.method, HttpMethod::Get);
            assert_eq!(request.url().path(), "/json/close/first");
            assert_eq!(request.headers.get("authorization"), Some("synthetic"));
            Box::pin(async move {
                Ok(HttpResponse {
                    head: HttpHead {
                        status: self.0,
                        ..HttpHead::default()
                    },
                    body: Box::pin(futures_util::stream::poll_fn(|_| {
                        panic!("status-only call polled its body")
                    })),
                })
            })
        }
    }

    let limits = BrowserLimits {
        authorization: Some("synthetic".to_owned()),
        ..BrowserLimits::default()
    };
    for status in [204, 404] {
        let transport: Arc<dyn HttpTransport> = Arc::new(Status(status));
        let result = super::cdp::close_tab(&transport, &limits, "first").await;
        assert_eq!(result.is_ok(), status == 204);
        if let Err(error) = result {
            assert!(error.to_string().contains("404"));
        }
    }
}
