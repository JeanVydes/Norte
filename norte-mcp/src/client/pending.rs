//! The requests a client is waiting for, and the guard that unregisters one.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use norte_core::sync::lock_or_recover;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::error::McpResult;
use crate::jsonrpc::RequestId;

/// The requests in flight, by id, each with the channel its answer is sent to.
///
/// It is a synchronous mutex on purpose: every critical section is one map
/// operation that never spans an `await`, so an async mutex would only add a
/// poll and a future, and the guard could not be released from `Drop`.
pub(crate) type Pending = Arc<Mutex<HashMap<RequestId, oneshot::Sender<McpResult<Value>>>>>;

/// One registered request, removed when the guard is dropped.
///
/// The guard is what makes cancellation safe: a future that is dropped while
/// waiting never runs its own cleanup code, but its locals are dropped, so the
/// entry leaves the map whether the call finished, failed or was abandoned.
pub(crate) struct PendingRequest {
    pending: Pending,
    id: RequestId,
}

impl PendingRequest {
    /// Registers `id` and returns the receiver its answer will arrive on.
    pub(crate) fn register(
        pending: &Pending,
        id: RequestId,
    ) -> (Self, oneshot::Receiver<McpResult<Value>>) {
        let (sender, receiver) = oneshot::channel();
        lock_or_recover(pending).insert(id.clone(), sender);
        (
            Self {
                pending: Arc::clone(pending),
                id,
            },
            receiver,
        )
    }

    /// The id this request was registered under.
    pub(crate) fn id(&self) -> &RequestId {
        &self.id
    }
}

impl Drop for PendingRequest {
    fn drop(&mut self) {
        lock_or_recover(&self.pending).remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guard_removes_its_entry_when_dropped() {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let (guard, _receiver) = PendingRequest::register(&pending, RequestId::Number(7));
        assert!(lock_or_recover(&pending).contains_key(&RequestId::Number(7)));
        drop(guard);
        assert!(!lock_or_recover(&pending).contains_key(&RequestId::Number(7)));
    }
}
