//! A test run must not touch the user's tmux server, and must leave nothing
//! behind, even when it is killed.

mod common;

use common::{TestSession, WaitStatus, wait_until};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Set in the copy of this test binary that the killed-run test starts and kills.
const REPORT_TMUX_TO: &str = "TB_ISOLATION_REPORT_TMUX_TO";

#[test]
fn test_sessions_stay_off_the_users_tmux_server() {
    let session = TestSession::new();

    let on_users_server = Command::new("tmux")
        .args(["has-session", "-t", &session.tmux_name()])
        .stderr(Stdio::null())
        .status()
        .expect("tmux should run")
        .success();

    assert!(!on_users_server, "{} is there", session.tmux_name());
}

#[test]
fn a_killed_test_run_leaves_no_tmux_server() {
    if let Some(report) = std::env::var_os(REPORT_TMUX_TO) {
        let session = TestSession::new();
        session.send_main_pane_command(&format!("echo \"$TMUX\" > '{}'", report.display()));
        loop {
            std::thread::park();
        }
    }

    let dir = tempfile::tempdir().expect("tempdir should be created");
    let report = dir.path().join("tmux");
    let mut run = Command::new(std::env::current_exe().expect("test binary should have a path"))
        .args(["--exact", "a_killed_test_run_leaves_no_tmux_server"])
        .env(REPORT_TMUX_TO, &report)
        .stdout(Stdio::null())
        .spawn()
        .expect("test binary should start");

    let timeout = Duration::from_secs(15);
    let poll = Duration::from_millis(100);
    let socket = wait_until("the run's tmux server", timeout, poll, || {
        let tmux = std::fs::read_to_string(&report).unwrap_or_default();
        match tmux.split_once(',') {
            Some((socket, _)) => WaitStatus::ready(socket.to_string(), tmux.clone()),
            None => WaitStatus::pending(tmux),
        }
    });

    run.kill().expect("the run should be killed");
    run.wait().expect("the run should be reaped");

    wait_until("the killed run's server to go", timeout, poll, || {
        let sessions = Command::new("tmux")
            .args(["-S", &socket, "list-sessions"])
            .output()
            .expect("tmux should run");
        let observed = String::from_utf8_lossy(&sessions.stdout).into_owned();
        if sessions.status.success() || Path::new(&socket).exists() {
            WaitStatus::pending(observed)
        } else {
            WaitStatus::ready((), observed)
        }
    });
}
