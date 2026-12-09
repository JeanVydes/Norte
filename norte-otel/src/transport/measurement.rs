//! What one HTTP operation measured: the request's endpoint, when each stage
//! happened, and how it ended.
//!
//! The address and the port are read from the final URL and nothing else is:
//! a path may carry a model id or a key, and a query may carry a credential, so
//! telemetry keeps the server and drops the rest.

use norte_core::Error;
use norte_http::HttpRequest;
use opentelemetry::KeyValue;
use web_time::Instant;

use crate::semconv::http;
use crate::state::Observation;
use crate::transport::method_name;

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
    time_to_headers: std::time::Duration,
}

/// What one HTTP operation measured, as the metric records it.
#[derive(Clone, Debug)]
pub struct HttpMeasurement {
    /// Time from the send to the end of the operation.
    pub duration: std::time::Duration,
    /// Time from the send to the response headers.
    pub time_to_headers: std::time::Duration,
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
    /// Bytes of body observed.
    pub body_bytes: u64,
    /// The normalized error classification, when it failed.
    pub error: Option<String>,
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
            time_to_headers: std::time::Duration::ZERO,
        }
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
    /// send took, and there are no headers.
    pub(super) fn failed(self, error: &Error, kind: &str) -> HttpMeasurement {
        let duration = self.clock.elapsed();
        let _ = error;
        HttpMeasurement {
            duration,
            time_to_headers: duration,
            time_to_first_body_chunk: None,
            method: self.method,
            address: self.address,
            port: self.port,
            scheme: self.scheme,
            status: None,
            retries: None,
            body_bytes: 0,
            error: Some(kind.to_owned()),
        }
    }

    /// The operation whose response arrived, with its head's metadata.
    pub(super) fn opened(mut self, status: u16, retries: u32, request_id: Option<String>) -> Self {
        self.status = Some(status);
        self.retries = retries;
        self.request_id = request_id;
        self.time_to_headers = self.clock.elapsed();
        self
    }

    /// The whole operation, once its body ended or was abandoned.
    pub(super) fn measured(&self, observation: &Observation) -> HttpMeasurement {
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
            body_bytes: observation.body_bytes(),
            error: observation.outcome().error_type().map(ToOwned::to_owned),
        }
    }
}
