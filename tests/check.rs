//! End-to-end black-box tests for `tb check`
//!
//! These tests verify checking task panes and the main session pane.

mod common;

use common::{TestSession, tb_cmd, tmux};
use predicates::prelude::*;

mod check_output {
    use super::*;

    #[test]
    fn shows_task_output() {
        let session = TestSession::new();

        // Launch a task that outputs something
        let task_id = session.launch_task(&["sh", "-c", "echo 'task output here'; sleep 60"]);

        session.wait_for_check_output(&task_id, |stdout| stdout.contains("task output here"));

        session
            .tb_command()
            .args(["check", "--target", session.target(), &task_id])
            .assert()
            .success()
            .stdout(predicate::str::contains("task output here"));
    }

    #[test]
    fn shows_running_status_for_active_task() {
        let session = TestSession::new();

        let task_id = session.launch_task(&["sleep", "60"]);

        session.wait_for_check_output(&task_id, |stdout| !stdout.contains("complete"));

        session
            .tb_command()
            .args(["check", "--target", session.target(), &task_id])
            .assert()
            .success()
            // Should indicate task is still running (no "complete" message)
            .stdout(predicate::str::contains("complete").not());
    }

    #[test]
    fn shows_complete_status_and_done_hint_for_finished_task() {
        let session = TestSession::new();

        // Launch a task that finishes quickly
        let task_id = session.launch_task(&["echo", "done"]);

        session.wait_for_check_output(&task_id, |stdout| {
            (stdout.contains("complete") || stdout.contains("finished"))
                && stdout.contains("tb done")
        });

        session
            .tb_command()
            .args(["check", "--target", session.target(), &task_id])
            .assert()
            .success()
            .stdout(predicate::str::contains("complete").or(predicate::str::contains("finished")))
            .stdout(predicate::str::contains("tb done"));
    }

    #[test]
    fn shows_exit_code_for_finished_task() {
        let session = TestSession::new();

        // Launch a task that exits with specific code
        let task_id = session.launch_task(&["sh", "-c", "exit 42"]);

        session.wait_for_check_output(&task_id, |stdout| {
            stdout.contains("finished with exit code 42")
        });

        session
            .tb_command()
            .args(["check", "--target", session.target(), &task_id])
            .assert()
            .success()
            .stdout(predicate::str::contains("finished with exit code 42"));
    }

    #[test]
    fn ordinary_exit_text_does_not_override_the_real_status() {
        let session = TestSession::new();

        let task_id = session.launch_task(&["echo", "exit 42"]);

        session.wait_for_check_output(&task_id, |stdout| {
            stdout.contains("finished with exit code")
        });

        session
            .tb_command()
            .args(["check", "--target", session.target(), &task_id])
            .assert()
            .success()
            .stdout(predicate::str::contains("finished with exit code 0"))
            .stdout(predicate::str::contains("finished with exit code 42").not());
    }
}

mod check_main_output {
    use super::*;

    #[test]
    fn shows_main_pane_output_without_task_id() {
        let session = TestSession::new();

        session.send_main_pane_command("echo main pane output here");

        session.wait_for_main_check_output(|stdout| stdout.contains("main pane output here"));

        let output = session.check_main_output();
        let stdout = String::from_utf8_lossy(&output.stdout);

        assert!(output.status.success(), "tb check failed: {}", stdout);
        assert!(stdout.contains("main pane output here"));
    }

    #[test]
    fn captures_main_pane_even_when_task_panes_exist() {
        let session = TestSession::new();

        session.launch_task(&["sh", "-c", "echo task pane output; sleep 60"]);
        session.send_main_pane_command("echo main pane stays visible");

        session.wait_for_main_check_output(|stdout| stdout.contains("main pane stays visible"));

        let output = session.check_main_output();
        let stdout = String::from_utf8_lossy(&output.stdout);

        assert!(output.status.success(), "tb check failed: {}", stdout);
        assert!(stdout.contains("main pane stays visible"));
        assert!(!stdout.contains("task pane output"));
    }

    #[test]
    fn does_not_show_task_lifecycle_messages_for_main_pane() {
        let session = TestSession::new();

        session.send_main_pane_command("echo plain main pane snapshot");

        session.wait_for_main_check_output(|stdout| stdout.contains("plain main pane snapshot"));

        let output = session.check_main_output();
        let stdout = String::from_utf8_lossy(&output.stdout);

        assert!(output.status.success(), "tb check failed: {}", stdout);
        assert!(!stdout.contains("appears complete"));
        assert!(!stdout.contains("finished with exit code"));
        assert!(!stdout.contains("Close pane with: tb done"));
    }

    #[test]
    fn captures_exact_target_pane_without_task_id() {
        let session = TestSession::new();

        let split = tmux()
            .args([
                "split-window",
                "-t",
                &session.tmux_name(),
                "-d",
                "-P",
                "-F",
                "#{window_index}.#{pane_index}:#{pane_id}",
            ])
            .output()
            .expect("Failed to split tmux pane");
        assert!(split.status.success(), "Failed to split tmux pane");

        let split_stdout = String::from_utf8_lossy(&split.stdout).trim().to_string();
        let (window_and_pane, pane_id) = split_stdout
            .split_once(':')
            .expect("tmux split output should include pane target and id");
        let pane_target = format!("{}:{}", session.tmux_name(), window_and_pane);

        session.send_main_pane_command("echo original pane marker");

        let send_split = tmux()
            .args([
                "send-keys",
                "-t",
                &pane_id,
                "echo split pane marker",
                "Enter",
            ])
            .status()
            .expect("Failed to send keys to split pane");
        assert!(send_split.success(), "Failed to send keys to split pane");

        common::wait_for_pane_content(
            &pane_target,
            "split pane content",
            std::time::Duration::from_secs(10),
            |content| content.contains("split pane marker"),
        );

        common::wait_for_pane_content(
            &session.tmux_name(),
            "original pane content",
            std::time::Duration::from_secs(10),
            |content| content.contains("original pane marker"),
        );

        tb_cmd()
            .args(["check", "-t", &pane_target])
            .assert()
            .success()
            .stdout(predicate::str::contains("split pane marker"))
            .stdout(predicate::str::contains("original pane marker").not());
    }
}

mod check_truncation {
    use super::*;

    #[test]
    fn respects_first_and_last_flags() {
        let session = TestSession::new();

        // Launch task that outputs many lines
        let task_id = session.launch_task(&["sh", "-c", "seq 1 200; echo READY; sleep 60"]);

        session.wait_for_check_output(&task_id, |stdout| stdout.contains("READY"));

        let stdout = session.wait_for_check_command_output(
            &task_id,
            &["--first", "5", "--last", "5"],
            |stdout| stdout.contains("truncated"),
        );

        assert!(
            stdout.contains("truncated"),
            "Expected truncation output: {}",
            stdout
        );
    }
}

mod check_main_truncation {
    use super::*;

    #[test]
    fn respects_first_and_last_flags_for_main_pane() {
        let session = TestSession::new();

        session.send_main_pane_command("seq 1 200");

        session.wait_for_main_check_output(|stdout| stdout.contains("\n200\n"));

        session
            .tb_command()
            .args([
                "check",
                "--target",
                session.target(),
                "--first",
                "5",
                "--last",
                "5",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("truncated"));
    }
}

mod check_errors {
    use super::*;

    #[test]
    fn fails_for_nonexistent_task() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["check", "--target", session.target(), "t999"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("not found").or(predicate::str::contains("No task")));
    }

    #[test]
    fn fails_without_target() {
        tb_cmd()
            .args(["check", "t1"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("No target specified"));
    }
}

mod check_task_state {
    use super::*;

    #[test]
    fn a_running_task_that_prints_a_prompt_character_is_not_complete() {
        let session = TestSession::new();
        let task_id = session.launch_task(&["sh", "-c", "echo so far 50%; sleep 60"]);

        let stdout = session.wait_for_check_output(&task_id, |stdout| {
            stdout.trim_end().ends_with("so far 50%") || stdout.contains("tb done")
        });
        assert!(!stdout.contains("tb done"), "{stdout}");
    }

    #[test]
    fn a_finished_task_is_reported_whatever_the_prompt() {
        let session = TestSession::new();
        session.tmux(&[
            "set-option",
            "-g",
            "default-command",
            "env PS1='ready: ' sh",
        ]);
        let task_id = session.launch_task(&["true"]);

        session.wait_for_check_output(&task_id, |stdout| {
            stdout.contains("finished with exit code 0")
        });
    }

    #[test]
    fn a_task_the_user_interrupts_is_finished() {
        let session = TestSession::new();
        let task_id = session.launch_task(&["sh", "-c", "echo WAITING; sleep 60"]);
        session.wait_for_check_output(&task_id, |stdout| stdout.contains("WAITING\n"));

        let panes = session.tmux(&[
            "list-panes",
            "-t",
            &session.tmux_name(),
            "-f",
            "#{@tb_task}",
            "-F",
            "#{pane_id}",
        ]);
        session.tmux(&["send-keys", "-t", &panes, "C-c"]);

        session.wait_for_check_output(&task_id, |stdout| {
            stdout.contains("finished with exit code 130")
        });
    }

    #[test]
    fn tasks_are_found_from_another_window() {
        let session = TestSession::new();
        let first = session.launch_task(&["sh", "-c", "echo FIRST; sleep 60"]);
        session.tmux(&["new-window", "-t", &format!("{}:", session.tmux_name())]);
        let second = session.launch_task(&["sh", "-c", "echo SECOND; sleep 60"]);

        assert_ne!(first, second);
        session.wait_for_check_output(&first, |stdout| stdout.contains("FIRST\n"));
        session.wait_for_check_output(&second, |stdout| stdout.contains("SECOND\n"));
    }
}

mod check_blank_lines {
    use super::*;

    #[test]
    fn the_last_lines_are_not_the_blank_ones_below_the_cursor() {
        let session = TestSession::new();
        session.enter_shell("sh");
        session.send_main_pane_command("seq 1 100; clear; echo LATEST");
        // The typed command ends in LATEST too
        session.wait_for_main_check_output(|stdout| stdout.lines().any(|line| line == "LATEST"));

        session
            .tb_command()
            .args(["check", "--target", session.target()])
            .args(["--first", "0", "--last", "2"])
            .assert()
            .success()
            .stdout(predicate::str::contains("LATEST\n"));
    }
}
