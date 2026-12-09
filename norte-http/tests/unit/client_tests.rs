//! The client's own cases, by domain: the deadlines it enforces, the limits it
//! refuses, and what it reports when a response fails.
//!
//! Every case drives the real client over a loopback socket, so a deadline is a
//! real wait and a broken body is a real read.

use super::super::*;

#[path = "client/deadline_tests.rs"]
mod deadline_tests;
#[path = "client/harness.rs"]
mod harness;
#[path = "client/limits_tests.rs"]
mod limits_tests;
#[path = "client/retry_tests.rs"]
mod retry_tests;
#[path = "client/transport_tests.rs"]
mod transport_tests;
