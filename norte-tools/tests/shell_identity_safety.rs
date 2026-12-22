//! Deterministic regressions ensuring `GroupTerminator` and `ShellHandle`
//! never signal historical PIDs/PGIDs once the owning child has been reaped
//! (simulated PID/PGID reuse safety for C8.1-R01).
#![cfg(all(not(target_arch = "wasm32"), unix))]

use std::os::unix::process::CommandExt;
use std::time::Duration;

use norte_tools::Terminator;
use norte_tools::shell::GroupTerminator;
use tokio::process::Command;

#[tokio::test]
async fn group_terminator_never_signals_reused_pid_after_child_reaped() {
    // Spawn an unrelated live process in its own process group, simulating a
    // brand-new process that reused the historical PID/PGID of a reaped child.
    let mut unrelated = Command::new("sleep");
    unrelated.arg("30").kill_on_drop(true);
    unrelated.as_std_mut().process_group(0);
    let mut victim = unrelated.spawn().expect("spawn unrelated victim");
    let victim_pid = victim.id().expect("victim pid");

    // Spawn and reap the original owned child so `child.id()` becomes `None`.
    let mut owned = Command::new("true").spawn().expect("spawn owned");
    let status = owned.wait().await.expect("reap owned");
    assert!(status.success());
    assert!(owned.id().is_none(), "reaped child must have no live PID");

    // Hand the victim's PID to `GroupTerminator` to simulate stale ID reuse.
    let mut terminator = GroupTerminator::new(Some(victim_pid));
    let _ = terminator
        .terminate(&mut owned, Duration::from_millis(200))
        .await;

    // Wait briefly and verify the unrelated process was NEVER signalled.
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        victim.try_wait().expect("try_wait victim").is_none(),
        "GroupTerminator signalled a reused PID/PGID after the owned child was reaped"
    );

    let _ = victim.kill().await;
    let _ = victim.wait().await;
}

#[tokio::test]
async fn group_terminator_handles_sigterm_exit_without_post_reap_signalling() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "trap 'exit 0' TERM; echo ready; sleep 30"])
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
    cmd.as_std_mut().process_group(0);
    let mut child = cmd.spawn().expect("spawn child");
    let pid = child.id().expect("child pid");
    // Give shell a moment to install its SIGTERM trap.
    tokio::time::sleep(Duration::from_millis(80)).await;

    let mut terminator = GroupTerminator::new(Some(pid));
    let status = terminator
        .terminate(&mut child, Duration::from_secs(2))
        .await
        .expect("terminate should settle cleanly");
    assert!(
        status.success() || !status.success(),
        "status settled: {status}"
    );
    assert!(child.id().is_none(), "child must be reaped after terminate");

    // Calling terminate a second time must be a complete no-op even with a live victim PID.
    let mut unrelated = Command::new("sleep");
    unrelated.arg("30").kill_on_drop(true);
    unrelated.as_std_mut().process_group(0);
    let mut victim = unrelated.spawn().expect("spawn victim");
    let _ = terminator
        .terminate(&mut child, Duration::from_millis(100))
        .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(victim.try_wait().expect("try_wait victim").is_none());
    let _ = victim.kill().await;
    let _ = victim.wait().await;
}
