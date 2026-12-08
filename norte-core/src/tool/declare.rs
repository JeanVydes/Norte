//! The macros a host uses to declare a typed tool.
//!
//! They are the one way to build a declaration from a type: the arguments and
//! the output are the executor's own, so the schema and the deserialization are
//! derived instead of written.

/// Declares a typed tool as a `FunctionDeclaration`.
#[macro_export]
macro_rules! declare_function {
    ($name:expr, $description:expr, $args:ty, $result:ty, $executor:expr) => {
        $crate::FunctionDeclaration::new($name, $description, ::std::sync::Arc::new($executor))
    };
}

/// Declares a rich tool as a `ToolDeclaration`.
#[macro_export]
macro_rules! declare_tool {
    ($name:expr, $description:expr, $args:ty, $executor:expr) => {
        $crate::ToolDeclaration::new($name, $description, ::std::sync::Arc::new($executor))
    };
}
