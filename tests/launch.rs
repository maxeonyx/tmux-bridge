//! End-to-end black-box tests for `tb launch`
//!
//! These tests verify background task launching in split panes.

mod common;

use common::{TestSession, tb_cmd, tmux};
use predicates::prelude::*;

mod launch_basic {
    use super::*;

    #[test]
    fn returns_task_id() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["launch", "--target", session.target(), "--", "sleep", "60"])
            .assert()
            .success()
            .stdout(predicate::str::is_match(r"Task t\d+ started").unwrap());
    }

    #[test]
    fn output_includes_check_instruction() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["launch", "--target", session.target(), "--", "sleep", "60"])
            .assert()
            .success()
            .stdout(predicate::str::contains("tb check --target"));
    }

    #[test]
    fn creates_new_pane() {
        let session = TestSession::new();

        // Should start with 1 pane (main session)
        assert_eq!(
            session.wait_for_pane_count(1),
            1,
            "Should start with 1 pane"
        );

        session
            .tb_command()
            .args(["launch", "--target", session.target(), "--", "sleep", "60"])
            .assert()
            .success();

        // Should now have 2 panes
        assert_eq!(
            session.wait_for_pane_count(2),
            2,
            "Should have 2 panes after launch"
        );
    }

    #[test]
    fn task_ids_are_sequential() {
        let session = TestSession::new();

        let output1 = session
            .tb_command()
            .args(["launch", "--target", session.target(), "--", "sleep", "60"])
            .output()
            .unwrap();

        let output2 = session
            .tb_command()
            .args(["launch", "--target", session.target(), "--", "sleep", "60"])
            .output()
            .unwrap();

        let stdout1 = String::from_utf8_lossy(&output1.stdout);
        let stdout2 = String::from_utf8_lossy(&output2.stdout);

        assert!(
            stdout1.contains("t1"),
            "First task should be t1: {}",
            stdout1
        );
        assert!(
            stdout2.contains("t2"),
            "Second task should be t2: {}",
            stdout2
        );
    }

    #[test]
    fn ignores_untagged_panes_when_assigning_task_ids() {
        let session = TestSession::new();

        let split = tmux()
            .args(["split-window", "-t", &session.tmux_name(), "-d", "-l", "5"])
            .output()
            .expect("Failed to create extra untagged pane");
        assert!(split.status.success(), "Failed to create extra pane");

        tb_cmd()
            .args(["launch", "-t", &session.pane_target(), "--", "sleep", "60"])
            .assert()
            .success()
            .stdout(predicate::str::contains("Task t1 started."));
    }
}

mod launch_pane_splitting {
    use super::*;

    #[test]
    fn repeated_launches_keep_creating_panes() {
        let session = TestSession::new();

        for i in 1..=3 {
            session
                .tb_command()
                .args(["launch", "--target", session.target(), "--", "sleep", "60"])
                .assert()
                .success();

            assert_eq!(
                session.wait_for_pane_count(i + 1),
                i + 1,
                "Should have {} panes after {} launches",
                i + 1,
                i
            );
        }
    }

    #[test]
    fn can_launch_multiple_tasks() {
        let session = TestSession::new();

        for _ in 1..=4 {
            session
                .tb_command()
                .args(["launch", "--target", session.target(), "--", "sleep", "60"])
                .assert()
                .success();
        }

        assert_eq!(
            session.wait_for_pane_count(5),
            5,
            "Should have 5 panes after 4 launches"
        );
    }

    #[test]
    fn rejects_seventh_tagged_task_even_with_untagged_panes() {
        let session = TestSession::new();

        for index in 1..=6 {
            let split = tmux()
                .args([
                    "split-window",
                    "-t",
                    &session.tmux_name(),
                    "-d",
                    "-l",
                    "1",
                    "-P",
                    "-F",
                    "#{pane_id}",
                ])
                .output()
                .expect("Failed to create tagged task pane");
            assert!(split.status.success(), "Failed to create tagged task pane");

            let pane_id = String::from_utf8_lossy(&split.stdout).trim().to_string();
            let set_tag = tmux()
                .args([
                    "set-option",
                    "-p",
                    "-t",
                    &pane_id,
                    "@tb_task",
                    &format!("t{}", index),
                ])
                .status()
                .expect("Failed to tag pane as task");
            assert!(set_tag.success(), "Failed to tag pane as task");
        }

        session
            .tb_command()
            .args(["launch", "--target", session.target(), "--", "sleep", "60"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("too many"))
            .stderr(predicate::str::contains("tb done"));
    }
}

mod launch_concurrently {
    use super::*;
    use std::thread;

    #[test]
    fn simultaneous_launches_get_different_names_and_stop_at_six() {
        let session = TestSession::new();

        let outputs: Vec<_> = thread::scope(|scope| {
            let launches: Vec<_> = (0..7)
                .map(|_| {
                    let mut launch = session.tb_command();
                    launch.args(["launch", "--target", session.target(), "--", "sleep", "60"]);
                    scope.spawn(move || launch.output().expect("tb launch should run"))
                })
                .collect();
            launches
                .into_iter()
                .map(|launch| launch.join().expect("launch thread should finish"))
                .collect()
        });

        let mut started: Vec<_> = outputs
            .iter()
            .filter_map(|output| {
                let stdout = String::from_utf8_lossy(&output.stdout);
                stdout.lines().next().map(str::to_string)
            })
            .collect();
        started.sort();
        let expected: Vec<_> = (1..=6).map(|n| format!("Task t{n} started.")).collect();
        assert_eq!(started, expected, "{outputs:#?}");

        let refused = outputs
            .iter()
            .find(|output| !output.status.success())
            .expect("one launch should be refused");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("too many"),
            "{refused:?}"
        );

        session.wait_for_pane_count(7);
    }
}

mod launch_failure {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Launch with a `tmux` that fails any call whose arguments contain `text`.
    fn assert_no_pane_is_left_when_tmux_fails_on(text: &str) {
        let session = TestSession::new();
        let bin = tempfile::tempdir().expect("tempdir should be created");
        let path = std::env::var("PATH").expect("PATH should be set");
        let tmux = bin.path().join("tmux");
        std::fs::write(
            &tmux,
            format!(
                "#!/bin/sh\ncase \"$*\" in *'{text}'*) exit 1 ;; esac\nPATH='{path}' exec tmux \"$@\"\n"
            ),
        )
        .expect("tmux wrapper should be written");
        std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755))
            .expect("tmux wrapper should be executable");

        session
            .tb_command()
            .env("PATH", format!("{}:{path}", bin.path().display()))
            .args(["launch", "--target", session.target(), "--", "sleep", "60"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("task pane"));

        session.wait_for_pane_count(1);
    }

    #[test]
    fn leaves_no_pane_when_the_name_cannot_be_set() {
        assert_no_pane_is_left_when_tmux_fails_on("@tb_task ");
    }

    #[test]
    fn leaves_no_pane_when_the_marker_cannot_be_set() {
        assert_no_pane_is_left_when_tmux_fails_on("@tb_task_marker ");
    }

    #[test]
    fn leaves_no_pane_when_the_command_cannot_be_sent() {
        assert_no_pane_is_left_when_tmux_fails_on("send-keys");
    }
}

mod launch_session_resolution {
    use super::*;

    #[test]
    fn fails_without_target() {
        tb_cmd()
            .args(["launch", "--", "sleep", "60"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("No target specified"));
    }

    #[test]
    fn uses_target_flag_with_tb_session_id_fallback() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["launch", "--target", session.target(), "--", "echo", "test"])
            .assert()
            .success();
    }
}

mod launch_in_the_users_layout {
    use super::*;

    #[test]
    fn launching_and_closing_keep_the_users_zoom() {
        let session = TestSession::new();
        let name = session.tmux_name();
        session.tmux(&["split-window", "-d", "-t", &name]);
        session.tmux(&["resize-pane", "-Z", "-t", &name]);
        let zoomed = [
            "display-message",
            "-p",
            "-t",
            &name,
            "#{window_zoomed_flag}",
        ];

        let task_id = session.launch_task(&["true"]);
        assert_eq!(session.tmux(&zoomed), "1", "after tb launch");

        session
            .tb_command()
            .args(["done", "--target", session.target(), &task_id])
            .assert()
            .success();
        assert_eq!(session.tmux(&zoomed), "1", "after tb done");
    }

    #[test]
    fn synchronised_panes_do_not_all_run_the_task() {
        let session = TestSession::new();
        let name = session.tmux_name();
        session.wait_for_shell_ready();
        session.tmux(&["set-option", "-w", "-t", &name, "synchronize-panes", "on"]);

        let task_id = session.launch_task(&["echo", "ONCE"]);
        session.wait_for_check_output(&task_id, |stdout| stdout.contains("finished"));

        let main = session.check_main_output();
        assert!(
            !String::from_utf8_lossy(&main.stdout).contains("ONCE"),
            "{main:?}"
        );
    }
}

mod launch_sends_the_command_unchanged {
    use super::*;

    #[test]
    fn a_long_command_arrives_whole() {
        let session = TestSession::new();
        let text = "0123456789".repeat(40);
        let task_id = session.launch_task(&["sh", "-c", &format!("echo {text} | wc -c")]);

        session.wait_for_check_output(&task_id, |stdout| {
            stdout.contains("401") && stdout.contains("finished with exit code 0")
        });
    }

    #[test]
    fn a_person_can_answer_a_tasks_prompt() {
        let session = TestSession::new();
        let task_id =
            session.launch_task(&["printf 'Go %s? ' on; read answer; echo \"said $answer\""]);
        session.wait_for_check_output(&task_id, |stdout| {
            stdout.contains("Go on?") || stdout.contains("finished")
        });

        let pane = session.tmux(&[
            "list-panes",
            "-t",
            &session.tmux_name(),
            "-f",
            "#{@tb_task}",
            "-F",
            "#{pane_id}",
        ]);
        session.tmux(&["send-keys", "-t", &pane, "maybe", "Enter"]);

        let stdout = session.wait_for_check_output(&task_id, |stdout| stdout.contains("finished"));
        assert!(stdout.contains("said maybe"), "{stdout}");
    }
}
