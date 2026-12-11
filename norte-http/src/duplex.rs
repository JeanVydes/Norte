//! Native WebSocket transport for bidirectional protocols. The HTTP handshake
//! uses the ordinary origin checks and credential preparation. Redirects are
//! never followed, and a peer's headers, reason, and URL are not error messages.
use crate::{Body, HttpMethod, HttpRequest, prepared::Prepared};
use futures_util::{SinkExt, StreamExt};
use norte_core::{Error, Result};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{
    self,
    client::IntoClientRequest,
    protocol::{Message, WebSocketConfig},
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

/// A complete application message. Only the selected protocol decides whether
/// binary bytes encode text, audio, or something else.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum SocketMessage {
    /// A WebSocket text message.
    Text(String),
    /// A WebSocket binary message; not necessarily UTF-8.
    Binary(bytes::Bytes),
}
impl SocketMessage {
    /// Borrow either kind as UTF-8 when the consuming wire uses a text encoding.
    ///
    /// # Errors
    /// Returns a codec error if a binary message does not contain valid UTF-8.
    pub fn utf8(&self) -> Result<&str> {
        match self {
            Self::Text(s) => Ok(s),
            Self::Binary(bytes) => std::str::from_utf8(bytes)
                .map_err(|_| Error::Codec("socket message is not UTF-8".into())),
        }
    }

    fn check_limit(&self, limit: usize) -> Result<()> {
        let length = match self {
            Self::Text(s) => s.len(),
            Self::Binary(b) => b.len(),
        };
        if length > limit {
            return Err(Error::LimitExceeded {
                what: "WebSocket message".into(),
                limit,
            });
        }
        Ok(())
    }
}

/// A single full-duplex message stream. A caller must retain exclusive
/// ownership of this receiver; the type does not spawn tasks or buffer queues.
pub struct NativeSocket {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
    limit: usize,
}
impl NativeSocket {
    /// Negotiate a WebSocket upgrade using one unsigned GET prepared for its
    /// configured HTTP origin. Cleartext is allowed only for loopback fixtures.
    ///
    /// # Errors
    ///
    /// Rejects non-GETs, bodies, signatures over the non-upgraded request,
    /// conflicting handshake headers, excessive limits and failed upgrades.
    pub async fn connect(request: HttpRequest, max_message_bytes: usize) -> Result<Self> {
        if request.method != HttpMethod::Get
            || !matches!(request.body, Body::Empty)
            || !(1..=16 * 1024 * 1024).contains(&max_message_bytes)
        {
            return Err(Error::InvalidInput(
                "invalid WebSocket handshake or message budget".into(),
            ));
        }
        let prepared = Prepared::new(request)?;
        if prepared.is_signed() {
            return Err(Error::InvalidInput(
                "this WebSocket handshake does not support HTTP request signing".into(),
            ));
        }
        let mut endpoint = prepared.url.clone();
        let scheme = match endpoint.scheme() {
            "https" => "wss",
            "http"
                if endpoint.host().is_some_and(|host| match host {
                    url::Host::Ipv4(addr) => addr.is_loopback(),
                    url::Host::Ipv6(addr) => addr.is_loopback(),
                    url::Host::Domain(_) => false,
                }) =>
            {
                "ws"
            }
            _ => {
                return Err(Error::InvalidInput(
                    "WebSocket requires TLS off loopback".into(),
                ));
            }
        };
        endpoint
            .set_scheme(scheme)
            .map_err(|()| Error::InvalidInput("invalid upgrade scheme".into()))?;
        let mut handshake = endpoint
            .as_str()
            .into_client_request()
            .map_err(|_| Error::InvalidInput("invalid WebSocket endpoint".into()))?;
        for (name, value) in prepared.header_pairs() {
            if name == "host" {
                continue;
            }
            if name.starts_with("sec-websocket-")
                || matches!(
                    name.as_str(),
                    "connection" | "upgrade" | "content-length" | "transfer-encoding"
                )
            {
                return Err(Error::InvalidInput(
                    "profile overrides a WebSocket protocol header".into(),
                ));
            }
            let key = tungstenite::http::HeaderName::try_from(name)
                .map_err(|_| Error::InvalidInput("invalid upgrade header name".into()))?;
            let value = tungstenite::http::HeaderValue::try_from(value)
                .map_err(|_| Error::InvalidInput("invalid upgrade header value".into()))?;
            handshake.headers_mut().append(key, value);
        }
        let config = WebSocketConfig::default()
            .max_frame_size(Some(max_message_bytes))
            .max_message_size(Some(max_message_bytes))
            .write_buffer_size(0)
            .max_write_buffer_size(max_message_bytes.saturating_add(1024));
        let (stream, _) = connect_async_with_config(handshake, Some(config), true)
            .await
            .map_err(map_error)?;
        Ok(Self {
            stream,
            limit: max_message_bytes,
        })
    }
    /// Send one text or binary message under the negotiated local budget.
    ///
    /// # Errors
    /// Returns a limit or transport error. Do not retry a cancelled write.
    pub async fn send(&mut self, message: SocketMessage) -> Result<()> {
        message.check_limit(self.limit)?;
        let message = match message {
            SocketMessage::Text(text) => Message::Text(text.into()),
            SocketMessage::Binary(bytes) => Message::Binary(bytes),
        };
        self.stream.send(message).await.map_err(map_error)
    }
    /// Receive a complete message, preserving its text or binary opcode. The framer
    /// owns incomplete messages across cancelled reads. A close without a
    /// normal status is an error, not a clean end.
    ///
    /// # Errors
    /// Rejects invalid text frames, abnormal closes, over-budget frames and transport errors.
    pub async fn receive(&mut self) -> Result<Option<SocketMessage>> {
        loop {
            match self.stream.next().await.transpose().map_err(map_error)? {
                None | Some(Message::Close(None)) => return Ok(None),
                Some(Message::Close(Some(frame)))
                    if frame.code == tungstenite::protocol::frame::coding::CloseCode::Normal =>
                {
                    return Ok(None);
                }
                Some(Message::Close(Some(_))) => {
                    return Err(Error::Other("abnormal WebSocket close".into()));
                }
                Some(Message::Text(text)) => {
                    return Ok(Some(SocketMessage::Text(text.to_string())));
                }
                Some(Message::Binary(bytes)) => return Ok(Some(SocketMessage::Binary(bytes))),
                Some(Message::Ping(_)) => self.stream.flush().await.map_err(map_error)?,
                Some(Message::Pong(_) | Message::Frame(_)) => {}
            }
        }
    }
}
fn map_error(error: tungstenite::Error) -> Error {
    match error {
        tungstenite::Error::Http(response) => {
            crate::status::status_error(response.status().as_u16(), "", None)
        }
        tungstenite::Error::Io(e) => Error::Io(std::io::Error::from(e.kind())),
        _ => Error::Other("WebSocket transport or protocol error".into()),
    }
}

impl NativeSocket {
    /// Initiates a normal close without awaiting another application message.
    ///
    /// # Errors
    /// Reports a transport error if the close frame cannot be written.
    pub async fn close(&mut self) -> Result<()> {
        self.stream.close(None).await.map_err(map_error)
    }
}

/// Exclusive socket ownership and bounded protocol sessions.
pub mod session;
