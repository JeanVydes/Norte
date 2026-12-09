//! The browser transport, in a real browser.
//!
//! The browser runner serves this page on loopback. Fetching the same page is
//! a real HTTP GET requiring neither a provider nor a special test server.

#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

use futures_util::StreamExt;
use wasm_bindgen_test::wasm_bindgen_test;

use norte_http::port::{HttpMethod, HttpRequest, HttpTransport};
use norte_http::transports::fetch::FetchTransport;

fn request() -> HttpRequest {
    let location = web_sys::window()
        .expect("browser window")
        .location()
        .href()
        .expect("page URL");
    HttpRequest::to(url::Url::parse(&location).expect("URL"), HttpMethod::Get)
}

#[wasm_bindgen_test]
async fn a_browser_fetch_streams_its_body() {
    let response = FetchTransport::new().send(request()).await.expect("fetch");

    assert_eq!(response.head.status, 200);
    let chunks: Vec<bytes::Bytes> = response
        .body
        .map(|chunk| chunk.expect("chunk"))
        .collect()
        .await;
    let body: Vec<u8> = chunks.concat();
    assert!(
        !body.is_empty(),
        "the page's body arrived through the stream"
    );
}

// Real browser primitives, with an instrumented response producer so waiting
// for headers and a silent reader do not depend on timing a network server.
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
export function fixture() {
    const original = window.fetch;
    let calls = 0, aborted = false, cancelled = false;
    window.fetch = function(request, ...args) {
        const mode = new URL(request.url ?? request, location.href).searchParams.get('norte-fixture');
        if (!mode) return original.call(window, request, ...args);
        calls++;
        if (mode === 'opening') return new Promise((_, reject) => {
            request.signal.addEventListener('abort', () => { aborted = true; reject(new DOMException('Cancelled', 'AbortError')); });
        });
        if (mode === 'empty') return Promise.resolve(new Response(null, {status:204}));
        return Promise.resolve(new Response(new ReadableStream({
            start(control) {
                if (mode === 'error') {control.error(new Error('fixture read failed')); return;}
                control.enqueue(new Uint8Array([4, 2]));
            },
            cancel() { cancelled = true; }
        })));
    };
    return (key) => {
        if (key === 'restore') window.fetch = original;
        return ({calls, aborted, cancelled})[key];
    };
}
export async function tick() { await new Promise(resolve => setTimeout(resolve, 0)); }
"#)]
extern "C" {
    fn fixture() -> js_sys::Function;
    async fn tick();
}

struct Fixture(js_sys::Function);

impl Fixture {
    fn state(&self, name: &str) -> wasm_bindgen::JsValue {
        self.0
            .call1(&wasm_bindgen::JsValue::UNDEFINED, &name.into())
            .expect("fixture")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.state("restore");
    }
}

fn controlled(mode: &str) -> HttpRequest {
    let mut url = request().url().clone();
    url.query_pairs_mut().append_pair("norte-fixture", mode);
    HttpRequest::to(url, HttpMethod::Get)
}

#[wasm_bindgen_test]
async fn fetch_cancellation_and_terminal_states() {
    let state = Fixture(fixture());
    let transport = FetchTransport::new();
    drop(transport.send(controlled("opening")));
    tick().await;
    assert_eq!(state.state("calls").as_f64(), Some(0.0));

    let mut opening = transport.send(controlled("opening"));
    assert!(futures_util::poll!(&mut opening).is_pending());
    tick().await;
    assert_eq!(state.state("calls").as_f64(), Some(1.0));
    drop(opening);
    tick().await;
    assert_eq!(state.state("aborted").as_bool(), Some(true));

    let mut body = transport
        .send(controlled("silent"))
        .await
        .expect("headers")
        .body;
    assert_eq!(
        body.next()
            .await
            .expect("first chunk")
            .expect("bytes")
            .as_ref(),
        &[4, 2]
    );
    drop(body);
    tick().await;
    assert_eq!(state.state("cancelled").as_bool(), Some(true));

    let mut errored = transport
        .send(controlled("error"))
        .await
        .expect("headers")
        .body;
    assert!(errored.next().await.expect("one error").is_err());
    assert!(errored.next().await.is_none());

    let mut empty = transport
        .send(controlled("empty"))
        .await
        .expect("empty response");
    assert_eq!(empty.head.status, 204);
    assert!(empty.body.next().await.is_none());
}
