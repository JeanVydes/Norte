//! Folding stream events into parts, by domain: assembly, media, the budget and
//! continuity.
//!
//! Each case drives the accumulator the way an adapter does, one event at a
//! time, and checks what it kept, what it closed and what it refused.

mod shared;

mod assembly;
mod budget;
mod continuity;
mod media;
