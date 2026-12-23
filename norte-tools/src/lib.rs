#![forbid(unsafe_code)]
#![doc = "Default `Norte` tool suite: a shell executor and the file executors."]

// The on-disk, process and socket tools need a native target: wasm32 has no
// filesystem, no process and no TCP socket. The text handling and the
// request/limit types stay available everywhere.
#[cfg(not(target_arch = "wasm32"))]
pub mod browser;
#[cfg(not(target_arch = "wasm32"))]
pub mod edit;
/// Where a file tool reads and writes, and the default that uses this host.
///
/// A wasm host has no on-disk tools, but it still implements the port: the
/// trait and its request types are available on every target.
pub mod files;
#[cfg(not(target_arch = "wasm32"))]
mod fs;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(not(target_arch = "wasm32"))]
pub mod read;
#[cfg(not(target_arch = "wasm32"))]
pub mod shell;
#[cfg(not(target_arch = "wasm32"))]
mod text;
#[cfg(not(target_arch = "wasm32"))]
pub mod write;

#[cfg(not(target_arch = "wasm32"))]
pub use browser::{
    BrowserAction, BrowserKey, BrowserLimits, BrowserOutput, BrowserRequest, BrowserScheme,
    BrowserTool, ContentOrigin, InteractiveElement, UrlPolicy, browser_tool,
};

#[cfg(not(target_arch = "wasm32"))]
pub use edit::{
    EditCode, EditFailure, EditFailureReason, EditLimits, EditMatch, EditOutcome, EditRequest,
    EditSpec, EditTool, MatchKind, Snippet, edit_tool,
};
#[cfg(not(target_arch = "wasm32"))]
pub use read::{
    LineRange, ReadLimits, ReadLine, ReadOutput, ReadRequest, ReadTool, TextKind, read_tool,
};
#[cfg(not(target_arch = "wasm32"))]
pub use shell::{
    CommandRunner, LocalRunner, PlainShellRenderer, PtyLimits, PtyOptions, PtySize, ShellCode,
    ShellControlKey, ShellHandle, ShellLimits, ShellMode, ShellOutput, ShellProjection,
    ShellRenderer, ShellRequest, ShellSnapshot, ShellSnapshotReader, ShellStart, ShellTool,
    Spawned, TerminalControl, TerminalControlError, TerminalReader, TerminalView, Terminator,
    shell_tool,
};
#[cfg(not(target_arch = "wasm32"))]
pub use write::{WriteCode, WriteOutput, WriteRequest, WriteTool, write_tool};

pub mod search;
pub use search::{SearchLimits, SearchMatch, SearchOutput, SearchRequest, SearchTool};
