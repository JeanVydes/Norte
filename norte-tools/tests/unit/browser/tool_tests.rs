use std::sync::Arc;

use norte_http::HttpClient;

use super::BrowserTool;

#[test]
fn the_http_transport_is_built_on_first_use_and_kept() {
    let tool = BrowserTool::new();
    assert!(tool.http.get().is_none());

    let first = tool.http().expect("a transport is built");
    let second = tool.http().expect("and the same one is reused");
    assert!(Arc::ptr_eq(first, second));
}

#[test]
fn a_host_supplied_transport_is_the_one_used() {
    let transport: Arc<dyn norte_http::port::HttpTransport> =
        Arc::new(HttpClient::new().expect("client"));
    let tool = BrowserTool::new().with_http_transport(Arc::clone(&transport));

    let used = tool.http().expect("the host's transport");
    assert!(Arc::ptr_eq(used, &transport));
}
