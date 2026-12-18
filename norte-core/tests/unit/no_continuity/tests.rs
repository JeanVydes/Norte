//! A continuity that has nothing to interpret refuses every operation, and
//! drops every token it is asked to replay.

use norte_core::ReplayDecision;
use norte_core::domain::continuity::{ContinuityScope, ContinuityToken};
use norte_core::id::{ModelRef, WireFamily};
use norte_core::model::ContinuityAdapter;
use norte_core::no_continuity::NoContinuity;

fn token() -> ContinuityToken {
    ContinuityToken::new(
        WireFamily::new("acme.wire").expect("family"),
        ContinuityScope::Any,
        1,
        b"opaque".to_vec(),
    )
}

#[test]
fn building_a_token_is_refused() {
    let error = NoContinuity
        .build(&serde_json::json!({ "call_id": "x" }))
        .expect_err("no continuity");
    assert!(error.to_string().contains("no continuity"), "{error}");
}

#[test]
fn replaying_drops_the_token() {
    let target = ModelRef::new(
        "acme".parse().expect("provider"),
        "model".parse().expect("model"),
    );
    assert_eq!(
        NoContinuity.replay(&target, &[], &token()),
        ReplayDecision::Drop
    );
}
