//! How a message's parts become `Converse` content blocks, and where the
//! `system` field goes.
//!
//! The role policy is in [`body`], with the wire's rules about instructions and
//! what a turn may contribute.

mod body;

pub(super) use body::{
    Boundaries, build_messages, check_instruction_order, system_blocks, system_messages,
};
