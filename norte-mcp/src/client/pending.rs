//! Whether a client connection can still carry requests, and the requests it
//! is waiting for.
//!
//! Admission and the pending map are one value under one lock on purpose. A
//! flag checked before the map is inserted into would leave a race: the reader
//! can end between the check and the insert, and the request would then wait
//! for an answer nobody is left to receive.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use norte_core::sync::lock_or_recover;
use serde_json::Value;
use tokio::sync::{oneshot, watch};

use crate::error::{McpError, McpResult};
use crate::jsonrpc::RequestId;

/// The state of one connection and its requests in flight.
struct Shared {
    terminal: Option<Terminal>,
    pending: HashMap<RequestId, oneshot::Sender<McpResult<Value>>>,
}

/// How many requests one connection may have in flight.
///
/// A peer that never answers would otherwise let a caller that keeps asking
/// grow the map without end: past this bound a request is refused instead of
/// waiting behind the ones that are already there.
const MAX_PENDING: usize = 1024;

/// The first terminal transition of one connection. Reconnecting creates another connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Terminal {
    /// The peer or the owner closed this connection.
    Closed,
    /// The peer revoked its session.
    SessionExpired,
    /// The transport cannot carry more messages.
    Failed,
    /// The connection cannot safely enqueue another server response.
    Saturated,
}

impl Terminal {
    pub(crate) fn error(self) -> McpError {
        match self {
            Self::Closed => McpError::Closed,
            Self::SessionExpired => McpError::SessionExpired,
            Self::Failed => McpError::Transport("the connection failed".into()),
            Self::Saturated => McpError::Overloaded,
        }
    }
}

/// Admission, cancellation and terminal cause shared by the halves of one transport.
#[derive(Clone)]
pub struct Connection {
    state: Arc<Mutex<Shared>>,
    terminal: watch::Sender<Option<Terminal>>,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(Shared {
                terminal: None,
                pending: HashMap::new(),
            })),
            terminal: watch::channel(None).0,
        }
    }
}

impl Connection {
    /// Records the first terminal cause and releases every waiter. Idempotent.
    pub fn finish(&self, cause: Terminal) {
        let mut shared = lock_or_recover(&self.state);
        if shared.terminal.is_some() {
            return;
        }
        shared.terminal = Some(cause);
        self.terminal.send_replace(Some(cause));
        for (_, waiter) in shared.pending.drain() {
            let _ = waiter.send(Err(cause.error()));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn if_open<T>(&self, change: impl FnOnce() -> McpResult<T>) -> McpResult<T> {
        let shared = lock_or_recover(&self.state);
        if let Some(cause) = shared.terminal {
            return Err(cause.error());
        }
        change()
    }

    /// Runs work only while the connection is open, including blocked reads and writes.
    ///
    /// # Errors
    /// Returns the terminal cause or the operation's own error.
    pub async fn while_open<T>(&self, work: impl Future<Output = McpResult<T>>) -> McpResult<T> {
        let mut ended = self.terminal.subscribe();
        tokio::select! {
            biased;
            cause = ended.wait_for(Option::is_some) => Err(cause.ok().and_then(|v| *v).unwrap_or(Terminal::Closed).error()),
            result = work => result,
        }
    }

    /// Registers `id` and returns the guard that unregisters it and the
    /// receiver its answer will arrive on.
    ///
    /// # Errors
    ///
    /// Returns [`McpError::Closed`] when the connection has already ended, so
    /// a request is never registered on a connection with no reader, and
    /// [`McpError::Transport`] when too many are already in flight.
    pub(crate) fn register(
        &self,
        id: RequestId,
    ) -> McpResult<(PendingRequest, oneshot::Receiver<McpResult<Value>>)> {
        let (sender, receiver) = oneshot::channel();
        let mut shared = lock_or_recover(&self.state);
        if let Some(cause) = shared.terminal {
            return Err(cause.error());
        }
        if shared.pending.len() >= MAX_PENDING {
            return Err(McpError::Transport(format!(
                "{MAX_PENDING} requests are already waiting for an answer"
            )));
        }
        shared.pending.insert(id.clone(), sender);
        drop(shared);
        let guard = PendingRequest {
            lifecycle: self.clone(),
            id,
        };
        Ok((guard, receiver))
    }

    /// Hands an answer to the request that waits for it, if it is still there.
    pub(crate) fn answer(&self, id: &RequestId, result: McpResult<Value>) {
        let sender = lock_or_recover(&self.state).pending.remove(id);
        if let Some(sender) = sender {
            let _ = sender.send(result);
        } else {
            tracing::debug!(id = %id, "mcp response for an unknown request");
        }
    }
}

/// One registered request, removed when the guard is dropped.
///
/// The guard is what makes cancellation safe: a future that is dropped while
/// waiting never runs its own cleanup code, but its locals are dropped, so the
/// entry leaves the map whether the call finished, failed or was abandoned.
pub(crate) struct PendingRequest {
    lifecycle: Connection,
    id: RequestId,
}

impl PendingRequest {
    /// The id this request was registered under.
    pub(crate) fn id(&self) -> &RequestId {
        &self.id
    }
}

impl Drop for PendingRequest {
    fn drop(&mut self) {
        lock_or_recover(&self.lifecycle.state)
            .pending
            .remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guard_removes_its_entry_when_dropped() {
        let lifecycle = Connection::default();
        let (guard, _receiver) = lifecycle
            .register(RequestId::Number(7))
            .expect("registered");
        assert!(
            lock_or_recover(&lifecycle.state)
                .pending
                .contains_key(&RequestId::Number(7))
        );
        drop(guard);
        assert!(
            !lock_or_recover(&lifecycle.state)
                .pending
                .contains_key(&RequestId::Number(7))
        );
    }

    #[test]
    fn nothing_is_admitted_after_the_connection_ends() {
        let lifecycle = Connection::default();
        lifecycle.finish(Terminal::Closed);
        assert!(matches!(
            lifecycle.register(RequestId::Number(1)),
            Err(McpError::Closed)
        ));
    }

    #[test]
    fn closing_resolves_every_waiting_request() {
        let lifecycle = Connection::default();
        let (_guard, mut receiver) = lifecycle
            .register(RequestId::Number(2))
            .expect("registered");
        lifecycle.finish(Terminal::Closed);
        assert!(matches!(receiver.try_recv(), Ok(Err(McpError::Closed))));
    }

    #[test]
    fn the_requests_in_flight_are_bounded() {
        let lifecycle = Connection::default();
        let mut guards = Vec::new();
        for id in 0..MAX_PENDING {
            let (guard, _receiver) = lifecycle
                .register(RequestId::Number(i64::try_from(id).expect("small")))
                .expect("registered");
            guards.push(guard);
        }
        assert!(matches!(
            lifecycle.register(RequestId::Number(-1)),
            Err(McpError::Transport(_))
        ));
        // One answer frees its place.
        lifecycle.answer(&RequestId::Number(0), Ok(Value::Null));
        guards.remove(0);
        assert!(lifecycle.register(RequestId::Number(-2)).is_ok());
    }

    #[test]
    fn an_answer_reaches_its_request() {
        let lifecycle = Connection::default();
        let (_guard, mut receiver) = lifecycle
            .register(RequestId::Number(3))
            .expect("registered");
        lifecycle.answer(&RequestId::Number(3), Ok(Value::Null));
        assert!(matches!(receiver.try_recv(), Ok(Ok(Value::Null))));
    }
}
