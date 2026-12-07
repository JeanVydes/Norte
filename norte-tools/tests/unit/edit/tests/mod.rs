//! The edit executor's tests, split by what they pin.
//!
//! `shared` is the setup every case uses; each other file is one behaviour.
mod applying;
mod batches;
mod failures;
mod files;
mod limits;
mod occurrences;
mod shared;
mod thresholds;
mod units;
