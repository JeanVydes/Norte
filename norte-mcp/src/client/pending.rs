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
use tokio::sync::oneshot;

use crate::error::{McpError, McpResult};
use crate::jsonrpc::RequestId;

/// The state of one connection and its requests in flight.
struct Shared {
    /// Whether the read loop is still running. It is set to false once, by the
    /// loop's own end, and never back to true: a closed connection does not
    /// reopen.
    open: bool,
    pending: HashMap<RequestId, oneshot::Sender<McpResult<Value>>>,
}

/// How many requests one connection may have in flight.
///
/// A peer that never answers would otherwise let a caller that keeps asking
/// grow the map without end: past this bound a request is refused instead of
/// waiting behind the ones that are already there.
const MAX_PENDING: usize = 1024;

/// The connection state, shared by the client and its read loop.
#[derive(Clone)]
pub(crate) struct Lifecycle(Arc<Mutex<Shared>>);

impl Lifecycle {
    /// A lifecycle that is open and waiting for nothing.
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new(Shared {
            open: true,
            pending: HashMap::new(),
        })))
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
        let mut shared = lock_or_recover(&self.0);
        if !shared.open {
            return Err(McpError::Closed);
        }
        if shared.pending.len() >= MAX_PENDING {
            return Err(McpError::Transport(format!(
                "{MAX_PENDING} requests are already waiting for an answer"
            )));
        }
        shared.pending.insert(id.clone(), sender);
        drop(shared);
        let guard = PendingRequest {
            lifecycle: Self(Arc::clone(&self.0)),
            id,
        };
        Ok((guard, receiver))
    }

    /// Hands an answer to the request that waits for it, if it is still there.
    pub(crate) fn answer(&self, id: &RequestId, result: McpResult<Value>) {
        let sender = lock_or_recover(&self.0).pending.remove(id);
        if let Some(sender) = sender {
            let _ = sender.send(result);
        } else {
            tracing::debug!(id = %id, "mcp response for an unknown request");
        }
    }

    /// Ends the connection: no request is admitted after it, and every waiting
    /// one is resolved with [`McpError::Closed`] instead of waiting forever.
    pub(crate) fn close(&self) {
        let mut shared = lock_or_recover(&self.0);
        shared.open = false;
        for (_, sender) in shared.pending.drain() {
            let _ = sender.send(Err(McpError::Closed));
        }
    }
}

/// One registered request, removed when the guard is dropped.
///
/// The guard is what makes cancellation safe: a future that is dropped while
/// waiting never runs its own cleanup code, but its locals are dropped, so the
/// entry leaves the map whether the call finished, failed or was abandoned.
pub(crate) struct PendingRequest {
    lifecycle: Lifecycle,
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
        lock_or_recover(&self.lifecycle.0).pending.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guard_removes_its_entry_when_dropped() {
        let lifecycle = Lifecycle::new();
        let (guard, _receiver) = lifecycle
            .register(RequestId::Number(7))
            .expect("registered");
        assert!(
            lock_or_recover(&lifecycle.0)
                .pending
                .contains_key(&RequestId::Number(7))
        );
        drop(guard);
        assert!(
            !lock_or_recover(&lifecycle.0)
                .pending
                .contains_key(&RequestId::Number(7))
        );
    }

    #[test]
    fn nothing_is_admitted_after_the_connection_ends() {
        let lifecycle = Lifecycle::new();
        lifecycle.close();
        assert!(matches!(
            lifecycle.register(RequestId::Number(1)),
            Err(McpError::Closed)
        ));
    }

    #[test]
    fn closing_resolves_every_waiting_request() {
        let lifecycle = Lifecycle::new();
        let (_guard, mut receiver) = lifecycle
            .register(RequestId::Number(2))
            .expect("registered");
        lifecycle.close();
        assert!(matches!(receiver.try_recv(), Ok(Err(McpError::Closed))));
    }

    #[test]
    fn the_requests_in_flight_are_bounded() {
        let lifecycle = Lifecycle::new();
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
        let lifecycle = Lifecycle::new();
        let (_guard, mut receiver) = lifecycle
            .register(RequestId::Number(3))
            .expect("registered");
        lifecycle.answer(&RequestId::Number(3), Ok(Value::Null));
        assert!(matches!(receiver.try_recv(), Ok(Ok(Value::Null))));
    }
}
