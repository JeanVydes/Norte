//! Unix pseudoterminal (PTY) backend over `pty-process` (Tokio `AsyncFd`).
//! Non-Unix targets fail explicitly with [`super::ShellCode::Unsupported`].

#[cfg(unix)]
use std::sync::atomic::AtomicUsize;
#[cfg(unix)]
use std::sync::{Arc, Mutex};

#[cfg(unix)]
use norte_core::sync::lock_or_recover;
use norte_core::{Cancellation, ToolContext};
#[cfg(unix)]
use tokio::sync::mpsc;

use super::decode::Clock;
use super::handle::ShellStart;
use super::{ShellCode, ShellRequest, ShellTool};

#[cfg(unix)]
use super::capture::Captured;
#[cfg(unix)]
use super::handle::ShellHandle;
#[cfg(unix)]
use super::pty_control::{MAX_PENDING_COMMANDS, PtyController};
#[cfg(unix)]
use super::pty_io::{spawn_reader, spawn_writer};
#[cfg(unix)]
use super::runner::GroupTerminator;
#[cfg(unix)]
use super::terminal::{TerminalReader, TerminalState};
#[cfg(unix)]
use super::waiting::Streams;

#[cfg(unix)]
pub(super) fn start_pty(
    tool: &ShellTool,
    request: &ShellRequest,
    context: &ToolContext,
    cancellation: Cancellation,
    clock: Clock,
    command_line: String,
    initial_stdin: Vec<u8>,
) -> ShellStart {
    if cancellation.is_cancelled() {
        return ShellStart::Failed(
            clock.failed(ShellCode::Cancelled, "cancelled before the process started"),
        );
    }
    let pty_limits = tool.limits.pty;
    let initial_limit = pty_limits
        .max_write_bytes
        .min(pty_limits.max_pending_write_bytes);
    if initial_stdin.len() > initial_limit {
        return ShellStart::Failed(clock.failed(
            ShellCode::InvalidInput,
            format!(
                "initial PTY stdin exceeds configured write limit ({} > {initial_limit} bytes)",
                initial_stdin.len()
            ),
        ));
    }
    let initial_size = request
        .pty
        .as_ref()
        .and_then(|opts| opts.size)
        .unwrap_or(pty_limits.default_size)
        .clamp_to(pty_limits.max_rows, pty_limits.max_cols);
    let (pty, child) = match open_and_spawn(tool, request, initial_size, &command_line) {
        Ok(pair) => pair,
        Err(message) => return ShellStart::Failed(clock.failed(ShellCode::SpawnFailed, message)),
    };
    let pid = child.id();
    let cap = tool.output_cap(request);
    let (read_half, write_half) = pty.into_split();
    let terminal = TerminalState::new(
        cap,
        pty_limits.max_read_chunk_bytes,
        Some((initial_size, pty_limits.max_scrollback)),
    );
    let (tx, rx) = mpsc::channel(MAX_PENDING_COMMANDS);
    let pending_bytes = Arc::new(AtomicUsize::new(0));
    let stop_writer = Cancellation::new();
    let controller = PtyController::new(
        tx,
        Arc::clone(&pending_bytes),
        stop_writer.clone(),
        pty_limits,
    );
    if !initial_stdin.is_empty() {
        if let Err(error) = controller.write_bytes(initial_stdin) {
            return ShellStart::Failed(clock.failed(
                ShellCode::InvalidInput,
                format!("could not enqueue initial PTY stdin: {error}"),
            ));
        }
    }
    let writer_task = spawn_writer(
        write_half,
        rx,
        pending_bytes,
        stop_writer,
        Arc::clone(&terminal),
    );
    let capture = Arc::new(Mutex::new(Captured::new(cap, tool.limits.tail_bytes)));
    let errors = Arc::new(Mutex::new(Captured::new(cap, tool.limits.tail_bytes)));
    lock_or_recover(&errors).finished = true;
    let reader_task = spawn_reader(
        read_half,
        context.clone(),
        tool.secrets.clone(),
        cap,
        Arc::clone(&capture),
        Arc::clone(&terminal),
    );
    let idle_stderr = tokio::spawn(async {});
    let snapshot = (Arc::clone(&capture), Arc::clone(&errors), None);
    let streams = Streams {
        stdout: capture,
        stderr: errors,
        merged: None,
        stdout_task: reader_task,
        stderr_task: idle_stderr,
    };
    ShellStart::Started(ShellHandle {
        child: Some(child),
        pid,
        pidfd: super::process::ProcessFd::open(pid),
        terminator: Some(Box::new(GroupTerminator::new(pid))),
        stdin_task: Some(writer_task),
        streams: Some(streams),
        snapshot,
        pty: Some(controller),
        terminal: Some(TerminalReader::new(terminal)),
        request: request.clone(),
        limits: tool.limits,
        renderer: Arc::clone(&tool.renderer),
        context: context.clone(),
        clock,
        command_line,
        cap,
        timeout: tool.timeout(request),
        cancellation,
    })
}

#[cfg(unix)]
fn open_and_spawn(
    tool: &ShellTool,
    request: &ShellRequest,
    initial_size: super::pty_types::PtySize,
    command_line: &str,
) -> std::result::Result<(pty_process::Pty, tokio::process::Child), String> {
    let (pty, pts) = pty_process::open().map_err(|error| format!("could not open PTY: {error}"))?;
    pty.resize(pty_process::Size::new(initial_size.rows, initial_size.cols))
        .map_err(|error| format!("could not size PTY: {error}"))?;
    let cmd = build_pty_command(tool, request).kill_on_drop(true);
    let child = cmd
        .spawn(pts)
        .map_err(|error| format!("could not start PTY `{command_line}`: {error}"))?;
    Ok((pty, child))
}

#[cfg(unix)]
fn build_pty_command(tool: &ShellTool, request: &ShellRequest) -> pty_process::Command {
    let mut cmd = pty_process::Command::new(&request.shell);
    cmd = cmd.arg("-c").arg(&request.script).env_clear();
    let term = request
        .pty
        .as_ref()
        .and_then(|opts| opts.term.as_deref())
        .filter(|value| !value.is_empty())
        .unwrap_or("xterm-256color");
    cmd = cmd.env("TERM", term);
    for (key, value) in &tool.env {
        cmd = cmd.env(key, value);
    }
    for (key, value) in &request.env {
        if !tool.env.contains_key(key) {
            cmd = cmd.env(key, value);
        }
    }
    if let Some(cwd) = &request.cwd {
        cmd = cmd.current_dir(cwd);
    }
    cmd
}

#[cfg(not(unix))]
pub(super) fn start_pty(
    _tool: &ShellTool,
    _request: &ShellRequest,
    _context: &ToolContext,
    _cancellation: Cancellation,
    clock: Clock,
    _command_line: String,
    _initial_stdin: Vec<u8>,
) -> ShellStart {
    ShellStart::Failed(clock.failed(
        ShellCode::Unsupported,
        "interactive PTY mode is not supported on this platform",
    ))
}
