//! The optional GET has one receiver-owned future and one local replay cursor.
use std::sync::Arc;
use std::time::Duration;

use norte_core::sync::lock_or_recover;

use super::limits::{ACCEPT_STREAM, LAST_EVENT_HEADER};
use super::{HttpMethod, Wire, post};

impl Wire {
    pub(super) async fn stream(self: Arc<Self>) {
        let mut ready = self.ready.subscribe();
        if ready.wait_for(|v| *v).await.is_err() {
            return;
        }
        let mut cursor = None;
        let mut delay = Duration::from_millis(500);
        loop {
            let session = lock_or_recover(&self.session).clone();
            let Ok(mut req) = self.request(HttpMethod::Get, session.as_deref(), true) else {
                return;
            };
            ACCEPT_STREAM.clone_into(&mut req.accept);
            if let Some(id) = cursor.as_ref() {
                if req.headers.append(LAST_EVENT_HEADER, id).is_err() {
                    return;
                }
            }
            if let Ok(Ok(response)) =
                tokio::time::timeout(self.deadline(), self.port.send(req)).await
            {
                match response.head.status {
                    405 => return,
                    404 if session.is_some() => {
                        self.expire();
                        return;
                    }
                    200 if post::content_type(&response, "text/event-stream") => {
                        if self.read_sse(response, None, &mut cursor).await.is_err() {
                            self.connection.finish(super::Terminal::Failed);
                            return;
                        }
                    }
                    429 | 500..=599 => {}
                    _ => {
                        self.connection.finish(super::Terminal::Failed);
                        return;
                    }
                }
            }
            tokio::time::sleep(delay).await;
            delay = delay.saturating_mul(2).min(Duration::from_secs(15));
        }
    }
}
