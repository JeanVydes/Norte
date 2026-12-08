//! What each quirk changes in a request body, and what it refuses.
//!
//! Split by the part of the wire it changes: the thinking control
//! (`thinking`) and the rest of the fields (`encoding`).

mod encoding;
mod thinking;
