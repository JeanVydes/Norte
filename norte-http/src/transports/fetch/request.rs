//! Turning a port request into a browser `Request`: its headers, its body, and
//! the authentication that has to be computed over the final shape.
//!
//! It is split from the transport because it is the part that decides what goes
//! on the wire, and it is the part a host reads when it asks why a header was
//! refused.

use js_sys::Uint8Array;
use norte_core::{Error, Result};
use web_sys::{AbortSignal, Headers, Request, RequestInit};

use super::helpers::{js, method};
use crate::port::HttpRequest;
use crate::prepared::{Prepared, PreparedBody};

/// The `fetch` request for one port request, carrying `signal` so the host can
/// abort it.
///
/// # Errors
///
/// Returns an input error when a body cannot be sent as it is (a multipart
/// boundary is the browser's, and a streamed body needs `duplex`), and when the
/// browser refuses a header.
pub(super) fn request_with(request: HttpRequest, signal: Option<&AbortSignal>) -> Result<Request> {
    let prepared = Prepared::new(request)?;
    let init = RequestInit::new();
    init.set_method(method(prepared.method));
    init.set_redirect(web_sys::RequestRedirect::Error);
    let headers = Headers::new().map_err(js)?;
    // Every header the preparation decided, in its order, each value of a
    // repeated name kept: the browser merges what it must, but it is not this
    // layer that drops one.
    for (name, value) in prepared.header_pairs() {
        headers.append(&name, &value).map_err(js)?;
    }
    init.set_headers(&headers);
    if let Some(signal) = signal {
        init.set_signal(Some(signal));
    }
    match prepared.body {
        PreparedBody::Empty => {}
        PreparedBody::Bytes(bytes) => init.set_body(&Uint8Array::from(bytes.as_ref())),
        PreparedBody::Multipart(_) => {
            return Err(Error::InvalidInput(
                "a multipart body through fetch: the browser sets the boundary".to_owned(),
            ));
        }
        PreparedBody::Stream { .. } => {
            // `fetch` only takes a streaming request body with
            // `duplex: "half"`, which needs an origin trial: rather than buffer
            // the whole file to hide that, the port refuses it.
            return Err(Error::InvalidInput(
                "a streamed request body through fetch: the browser needs duplex support"
                    .to_owned(),
            ));
        }
    }
    Request::new_with_str_and_init(prepared.url.as_str(), &init).map_err(js)
}
