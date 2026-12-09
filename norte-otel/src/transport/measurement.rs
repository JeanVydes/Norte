//! What one HTTP operation measured: the request's endpoint, when each stage
//! happened, and how it ended.
//!
//! One clock runs from the send to the end of the body. The headers and the
//! first body chunk are durations from that same origin, so the time to the
//! first body chunk includes everything before it, the opening call and the
//! headers included; a stage that never happened is `None`, never a zero.
//!
//! The address and the port are read from the final URL and nothing else is:
//! a path may carry a model id or a key, and a query may carry a credential, so
//! telemetry keeps the server and drops the rest.

use norte_core::{Error, ProviderErrorKind};
use norte_http::HttpRequest;
use opentelemetry::KeyValue;
use web_time::Instant;

use crate::semconv::http;
use crate::state::Observation;
use crate::transport::{method_name, status_error};

/// One HTTP operation, from the send to the end of its body.
#[derive(Clone, Debug)]
pub struct Started {
    clock: Instant,
    pub(super) method: &'static str,
    address: String,
    port: u16,
    scheme: &'static str,
    pub(super) status: Option<u16>,
    pub(super) retries: u32,
    pub(super) request_id: Option<String>,
    pub(super) retry_after: Option<std::time::Duration>,
    time_to_headers: Option<std::time::Duration>,
}

/// What one HTTP operation measured, as the metric records it.
#[derive(Clone, Debug)]
pub struct HttpMeasurement {
    /// Time from the send to the end of the operation.
    pub duration: std::time::Duration,
    /// Time from the send to the response headers, if headers arrived.
    pub time_to_headers: Option<std::time::Duration>,
    /// Time from the send to the first non-empty body chunk, if one came.
    pub time_to_first_body_chunk: Option<std::time::Duration>,
    /// The method, uppercase.
    pub method: &'static str,
    /// The server address.
    pub address: String,
    /// The server port.
    pub port: u16,
    /// The scheme.
    pub scheme: &'static str,
    /// The status, when a response carried one.
    pub status: Option<u16>,
    /// The retries the transport reported.
    pub retries: Option<u32>,
    /// The wait the provider asked for, when it asked.
    pub retry_after: Option<std::time::Duration>,
    /// Bytes of body observed.
    pub body_bytes: u64,
    /// The normalized error classification, when it failed.
    pub error: Option<String>,
    /// How the operation ended, a bounded class.
    pub outcome: HttpOutcome,
}

/// How one HTTP operation ended, as the span and the metrics both label it.
///
/// It is the HTTP operation's own outcome, not the model's: a 200 whose body
/// was read to the end is a success even if the model later fails, and an
/// abandoned body is not a provider error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpOutcome {
    /// The body was read to its end.
    Completed,
    /// The body, the send or the status failed.
    Failed,
    /// The body was dropped before its end.
    Abandoned,
    /// The opening future was dropped before a response.
    Cancelled,
}

impl HttpOutcome {
    /// The bounded attribute value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Abandoned => "abandoned",
            Self::Cancelled => "cancelled",
        }
    }
}

impl Started {
    /// The operation of `request`, with its endpoint read and its clock running.
    pub(super) fn of(request: &HttpRequest) -> Self {
        let url = request
            .profile
            .endpoint(&request.path)
            .unwrap_or_else(|_| request.profile.base_url.clone());
        let port = url
            .port_or_known_default()
            .unwrap_or(if url.scheme() == "https" { 443 } else { 80 });
        Self {
            clock: Instant::now(),
            method: method_name(request.method),
            address: url.host_str().unwrap_or_default().to_owned(),
            port,
            scheme: if url.scheme() == "https" {
                "https"
            } else {
                "http"
            },
            status: None,
            retries: 0,
            request_id: None,
            retry_after: None,
            time_to_headers: None,
        }
    }

    /// The origin of this operation, which a second observer of it shares.
    pub(super) fn origin(&self) -> Instant {
        self.clock
    }

    /// The attributes known when the span starts, which are the ones a sampler
    /// may decide on.
    pub(super) fn span_attributes(&self) -> Vec<KeyValue> {
        vec![
            KeyValue::new(http::REQUEST_METHOD, self.method),
            KeyValue::new(http::URL_SCHEME, self.scheme),
            KeyValue::new(http::SERVER_ADDRESS, self.address.clone()),
            KeyValue::new(http::SERVER_PORT, i64::from(self.port)),
        ]
    }

    /// The operation that failed before a response: the duration is what the
    /// send took, and there are no headers, so no header timing is claimed.
    ///
    /// What the error itself knows is kept: the HTTP status it carried and the
    /// retries the transport performed before giving up.
    pub(super) fn failed(self, error: &Error, kind: &str) -> HttpMeasurement {
        let duration = self.clock.elapsed();
        let (status, retries, retry_after) = error_metadata(error);
        HttpMeasurement {
            duration,
            time_to_headers: None,
            time_to_first_body_chunk: None,
            method: self.method,
            address: self.address,
            port: self.port,
            scheme: self.scheme,
            status,
            retries,
            retry_after,
            body_bytes: 0,
            error: Some(kind.to_owned()),
            outcome: HttpOutcome::Failed,
        }
    }

    /// The operation whose future was dropped before it answered: it took
    /// time, and it is not a provider failure.
    pub(super) fn cancelled(self) -> HttpMeasurement {
        HttpMeasurement {
            duration: self.clock.elapsed(),
            time_to_headers: None,
            time_to_first_body_chunk: None,
            method: self.method,
            address: self.address,
            port: self.port,
            scheme: self.scheme,
            status: None,
            retries: None,
            retry_after: None,
            body_bytes: 0,
            error: None,
            outcome: HttpOutcome::Cancelled,
        }
    }

    /// The operation whose response arrived, with its head's metadata.
    pub(super) fn opened(mut self, response: Response) -> Self {
        self.status = Some(response.status);
        self.retries = response.retries;
        self.request_id = response.request_id;
        self.time_to_headers = Some(self.clock.elapsed());
        self
    }

    /// The whole operation, once its body ended or was abandoned.
    pub(super) fn measured(&self, observation: &Observation) -> HttpMeasurement {
        // The status is a failure of the HTTP operation even when the body
        // was read normally and the transport returned it as `Ok`.
        let observed = observation.outcome();
        let error = observed
            .error_type()
            .map(ToOwned::to_owned)
            .or_else(|| self.status.and_then(status_error));
        let outcome = match (error.is_some(), observed) {
            (true, _) => HttpOutcome::Failed,
            (false, crate::state::Outcome::Completed) => HttpOutcome::Completed,
            (false, _) => HttpOutcome::Abandoned,
        };
        HttpMeasurement {
            duration: self.clock.elapsed(),
            time_to_headers: self.time_to_headers,
            time_to_first_body_chunk: observation.first_body_chunk(),
            method: self.method,
            address: self.address.clone(),
            port: self.port,
            scheme: self.scheme,
            status: self.status,
            retries: Some(self.retries),
            retry_after: self.retry_after,
            body_bytes: observation.body_bytes(),
            error,
            outcome,
        }
    }
}

/// The status an error carried, when it is a provider error that knows one.
pub(super) fn error_status(error: &Error) -> Option<u16> {
    match error {
        Error::Provider(provider) => provider.status,
        _ => None,
    }
}

/// The head of an opened response, as the measurement reads it.
pub(super) struct Response {
    pub(super) status: u16,
    pub(super) retries: u32,
    pub(super) request_id: Option<String>,
}

/// The status, retries and retry-after an error carries, when it is a provider
/// error that knows them.
fn error_metadata(error: &Error) -> (Option<u16>, Option<u32>, Option<std::time::Duration>) {
    match error {
        Error::Provider(provider) => (
            provider.status,
            Some(provider.transport_retries),
            provider.retry_after,
        ),
        _ => (None, None, None),
    }
}

/// The error class of a response status, if any, as a bounded value.
pub(super) fn provider_kind_name(kind: ProviderErrorKind) -> String {
    format!("{kind:?}").to_lowercase()
}
