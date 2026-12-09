//! The reader must never wait for a worker that cannot write until more input
//! is consumed. A controlled sender exposes blocking and cancellation directly.
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use norte_mcp::transport::{Connection, MessageSender, Transport};
use norte_mcp::{
    ClientOptions, McpClient, McpError, McpResult, Message, PROTOCOL_VERSION, Request, RequestId,
    Response,
};
use serde_json::json;
use tokio::sync::{mpsc, oneshot};

struct Writer {
    inbound: mpsc::Sender<Message>,
    blocked: mpsc::UnboundedSender<oneshot::Sender<()>>,
}
#[async_trait]
impl MessageSender for Writer {
    async fn send(&self, msg: Message) -> McpResult<()> {
        match msg {
            Message::Request(r) if r.method == "initialize" => {
                let response = Response::success(
                    r.id,
                    json!({"protocolVersion":PROTOCOL_VERSION,"capabilities":{},"serverInfo":{"name":"fixture","version":"1"}}),
                );
                self.inbound
                    .send(response.into())
                    .await
                    .map_err(|_| McpError::Closed)?;
            }
            Message::Response(_) => {
                let (started, wait) = oneshot::channel();
                self.blocked.send(started).map_err(|_| McpError::Closed)?;
                wait.await.map_err(|_| McpError::Closed)?;
            }
            _ => {}
        }
        Ok(())
    }
}

struct Peer {
    writer: Arc<Writer>,
    reader: mpsc::Receiver<Message>,
    state: Connection,
}
#[async_trait]
impl Transport for Peer {
    fn sender(&self) -> Arc<dyn MessageSender> {
        self.writer.clone()
    }
    fn connection(&self) -> Connection {
        self.state.clone()
    }
    async fn recv(&mut self) -> McpResult<Option<Message>> {
        Ok(self.reader.recv().await)
    }
}

async fn setup() -> McpResult<(
    McpClient,
    mpsc::Sender<Message>,
    mpsc::UnboundedReceiver<oneshot::Sender<()>>,
)> {
    let (tx, reader) = mpsc::channel(4);
    let (blocked, workers) = mpsc::unbounded_channel();
    let peer = Peer {
        writer: Arc::new(Writer {
            inbound: tx.clone(),
            blocked,
        }),
        reader,
        state: Connection::default(),
    };
    Ok((
        McpClient::connect(peer, ClientOptions::default()).await?,
        tx,
        workers,
    ))
}
fn question(id: i64) -> Message {
    Request::new(RequestId::Number(id), "sample", None).into()
}

#[tokio::test]
async fn saturation_is_terminal_instead_of_stalling_the_reader() {
    let (client, tx, mut workers) = setup().await.expect("handshake");
    let run = async {
        let mut held = Vec::new();
        for id in 0..8 {
            tx.send(question(id)).await.expect("received");
            held.push(workers.recv().await.expect("worker blocked"));
        }
        tx.send(question(9)).await.expect("saturation");
        assert!(matches!(client.ping().await, Err(McpError::Overloaded)));
        for mut guard in held {
            guard.closed().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(3), run)
        .await
        .expect("reader kept draining");
}

#[tokio::test]
async fn aborting_the_reader_cancels_its_in_flight_answer() {
    let (client, tx, mut workers) = setup().await.expect("handshake");
    tx.send(question(1)).await.expect("server request");
    let mut task = workers.recv().await.expect("started");
    drop(client);
    tokio::time::timeout(Duration::from_secs(3), task.closed())
        .await
        .expect("no detached write");
}
