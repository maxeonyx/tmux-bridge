//! End-to-end black-box tests for `tb run`
//!
//! These tests verify synchronous command execution through the bridge.

mod common;

use common::{TestSession, tb_cmd, tmux, wait_for_pane_content};
use predicates::prelude::*;
use std::time::Duration;

mod run_session_resolution {
    use super::*;

    #[test]
    fn fails_without_target() {
        tb_cmd()
            .args(["run", "--", "echo", "hello"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("No target specified"))
            .stderr(predicate::str::contains("--target"));
    }

    #[test]
    fn uses_target_flag_with_tb_session_id_fallback() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["run", "--target", session.target(), "--", "echo", "hello"])
            .assert()
            .success()
            .stdout(predicate::str::contains("hello"));
    }

    #[test]
    fn target_flag_works_with_prefixed_tmux_session_name() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                &session.tmux_name(),
                "--",
                "echo",
                "prefix works",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("prefix works"));
    }

    #[test]
    fn fails_with_nonexistent_target() {
        tb_cmd()
            .args(["run", "--target", "nonexistent99", "--", "echo", "hello"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("not found"))
            .stderr(predicate::str::contains("tb start"));
    }

    #[test]
    fn accepts_short_target_flag() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["run", "-t", session.target(), "--", "echo", "short flag"])
            .assert()
            .success()
            .stdout(predicate::str::contains("short flag"));
    }

    #[test]
    fn uses_raw_tmux_session_name_target() {
        let session = TestSession::new();

        tb_cmd()
            .args([
                "run",
                "--target",
                &session.tmux_name(),
                "--",
                "echo",
                "raw target",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("raw target"));
    }

    #[test]
    fn accepts_pane_syntax_target() {
        let session = TestSession::new();
        let pane_target = session.pane_target();

        tb_cmd()
            .args(["run", "-t", &pane_target, "--", "echo", "pane target"])
            .assert()
            .success()
            .stdout(predicate::str::contains("pane target"));
    }
}

mod run_command_execution {
    use super::*;

    #[test]
    fn simple_echo_returns_output() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--",
                "echo",
                "hello world",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("hello world"));
    }

    #[test]
    fn captures_multiline_output() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--",
                "printf",
                "line1\\nline2\\nline3\\n",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("line1"))
            .stdout(predicate::str::contains("line2"))
            .stdout(predicate::str::contains("line3"));
    }

    #[test]
    fn preserves_exit_status_zero() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["run", "--target", session.target(), "--", "true"])
            .assert()
            .success();
    }

    #[test]
    fn preserves_exit_status_nonzero() {
        let session = TestSession::new();

        session
            .tb_command()
            .args(["run", "--target", session.target(), "--", "false"])
            .assert()
            .failure()
            .code(1);
    }

    #[test]
    fn preserves_specific_exit_code() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--",
                "sh",
                "-c",
                "exit 42",
            ])
            .assert()
            .failure()
            .code(42);
    }

    #[test]
    fn handles_command_with_special_characters() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--",
                "echo",
                "hello; world && test | pipe",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("hello; world && test | pipe"));
    }

    #[test]
    fn handles_command_with_quotes() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--",
                "echo",
                "it's a \"quoted\" string",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("it's a \"quoted\" string"));
    }

    #[test]
    fn single_arg_multi_statement_script_runs_as_shell_code() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--timeout",
                "5",
                "--",
                "echo hello; echo world",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("hello"))
            .stdout(predicate::str::contains("world"));
    }
}

mod run_single_arg_shell_quoting {
    use super::*;

    fn assert_single_arg_script_exact(script: &str, expected_stdout: &str) {
        let session = TestSession::new();

        session
            .tb_command()
            .arg("run")
            .arg("--target")
            .arg(session.target())
            .arg("--timeout")
            .arg("5")
            .arg("--")
            .arg(script)
            .assert()
            .success()
            .stdout(predicate::eq(expected_stdout.as_bytes().to_vec()));
    }

    #[test]
    fn simple_script_outputs_exactly() {
        assert_single_arg_script_exact("echo hello", "hello\n");
    }

    #[test]
    fn script_with_double_quotes_outputs_exactly() {
        assert_single_arg_script_exact("echo \"hello world\"", "hello world\n");
    }

    #[test]
    fn script_with_single_quotes_outputs_exactly() {
        assert_single_arg_script_exact("echo 'hello world'", "hello world\n");
    }

    #[test]
    fn script_with_both_quote_types_outputs_exactly() {
        assert_single_arg_script_exact("printf '%s\\n' \"it's here\"", "it's here\n");
    }

    #[test]
    fn script_with_backslashes_outputs_exactly() {
        assert_single_arg_script_exact("printf '%s\\n' 'back\\slash'", "back\\slash\n");
    }

    #[test]
    fn script_with_literal_dollar_sign_outputs_exactly() {
        assert_single_arg_script_exact("printf '%s\\n' '$HOME'", "$HOME\n");
    }

    #[test]
    fn script_with_literal_backticks_outputs_exactly() {
        assert_single_arg_script_exact("printf '%s\\n' '`date`'", "`date`\n");
    }

    #[test]
    fn nested_sh_c_outputs_exactly() {
        assert_single_arg_script_exact("sh -c 'echo inner'", "inner\n");
    }

    #[test]
    fn nested_sh_c_with_escaped_quotes_outputs_exactly() {
        assert_single_arg_script_exact("sh -c \"echo \\\"inner quotes\\\"\"", "inner quotes\n");
    }

    #[test]
    fn real_world_style_nested_grep_script_outputs_exactly() {
        assert_single_arg_script_exact(
            "printf '%s\n' 'before'; sh -c \"printf '%s\n' \\\"CPU(s): 8\\\" \\\"MemFree: 1234 kB\\\" | grep -E \\\"CPU\\\\(s\\\\)|MemFree:\\\"\"; printf '%s\n' 'after'",
            "before\nCPU(s): 8\nMemFree: 1234 kB\nafter\n",
        );
    }
}

mod run_dry_run_shell_quoting {
    use super::*;

    fn assert_dry_run_exact(args: &[&str], expected_stdout: &str) {
        tb_cmd()
            .arg("run")
            .arg("--dry-run")
            .arg("--")
            .args(args)
            .assert()
            .success()
            .stdout(predicate::eq(expected_stdout.as_bytes().to_vec()));
    }

    fn expected_single_arg_dry_run(script: &str) -> String {
        expected_fallback_dry_run(script)
    }

    fn expected_fallback_dry_run(script: &str) -> String {
        let encoded = script.replace('\\', r"\0134").replace('\'', r"\0047");

        format!(
            "sh -c 'echo ___START_dryrunid___; trap : INT QUIT; sh -c \"$(printf %b \"$1\")\"; echo ___END_dryrunid_$?___' sh '{encoded}'\n"
        )
    }

    fn expected_multi_arg_fallback_dry_run(command_text: &str) -> String {
        expected_fallback_dry_run(command_text)
    }

    fn expected_direct_posix_dry_run(script: &str) -> String {
        format!(
            "echo ___START_dryrunid___; {}; echo ___END_dryrunid_$?___\n",
            script
        )
    }

    fn expected_direct_fish_dry_run(script: &str) -> String {
        format!(
            "echo ___START_dryrunid___; {}; echo ___END_dryrunid_{{$status}}___\n",
            script
        )
    }

    #[test]
    fn single_arg_simple_script_is_preserved_exactly() {
        let script = "echo hi";
        assert_dry_run_exact(&[script], &expected_single_arg_dry_run(script));
    }

    #[test]
    fn single_arg_only_escapes_single_quotes_for_outer_wrapper() {
        let script = r#"printf '%s\n' "$HOME""#;
        assert_dry_run_exact(&[script], &expected_single_arg_dry_run(script));
    }

    #[test]
    fn multi_arg_uses_bare_form_for_safe_characters() {
        assert_dry_run_exact(
            &["echo", "path/to:file@host=1+50%"],
            &expected_multi_arg_fallback_dry_run("echo path/to:file@host=1+50%"),
        );
    }

    #[test]
    fn multi_arg_uses_double_quotes_for_spaces() {
        assert_dry_run_exact(
            &["echo", "two words"],
            &expected_multi_arg_fallback_dry_run("echo \"two words\""),
        );
    }

    #[test]
    fn multi_arg_uses_double_quotes_for_metacharacters_without_symbols() {
        assert_dry_run_exact(
            &["echo", "*.rs"],
            &expected_multi_arg_fallback_dry_run("echo \"*.rs\""),
        );
    }

    #[test]
    fn multi_arg_uses_single_quotes_for_literal_symbols_without_single_quotes() {
        assert_dry_run_exact(
            &["echo", "$HOME"],
            &expected_multi_arg_fallback_dry_run(r#"echo '$HOME'"#),
        );
    }

    #[test]
    fn multi_arg_falls_back_to_double_quotes_for_single_quote_and_space() {
        assert_dry_run_exact(
            &["echo", "it's ok"],
            &expected_multi_arg_fallback_dry_run(r#"echo "it's ok""#),
        );
    }

    #[test]
    fn multi_arg_falls_back_to_double_quotes_with_symbol_escaping() {
        assert_dry_run_exact(
            &["echo", "it's $HOME"],
            &expected_multi_arg_fallback_dry_run(r#"echo "it's \$HOME""#),
        );
    }

    #[test]
    fn single_arg_real_world_ssh_grep_script_is_preserved_exactly() {
        let script = r#"ssh host "lscpu | grep -E \"Model name|CPU\\(s\\)|Thread|Core\"""#;
        assert_dry_run_exact(&[script], &expected_single_arg_dry_run(script));
    }

    #[test]
    fn single_arg_nested_sh_c_is_preserved_exactly() {
        let script = r#"sh -c "echo inner""#;
        assert_dry_run_exact(&[script], &expected_single_arg_dry_run(script));
    }

    #[test]
    fn single_arg_triply_nested_sh_c_stress_test_is_preserved_exactly() {
        // Verified by running the emitted command via /bin/sh with THREE=3 -> "L3 it's 3".
        let script = r#"sh -c "sh -c \"sh -c \\\"printf '%s\\\\n' \\\\\\\"L3 it's \\\\\\\\$THREE\\\\\\\"\\\"\"""#;
        assert_dry_run_exact(&[script], &expected_single_arg_dry_run(script));
    }

    #[test]
    fn shell_flag_fish_uses_direct_fish_markers_in_dry_run() {
        tb_cmd()
            .args(["run", "--shell", "fish", "--dry-run", "--", "echo hi"])
            .assert()
            .success()
            .stdout(predicate::eq(
                expected_direct_fish_dry_run("echo hi").into_bytes(),
            ));
    }

    #[test]
    fn shell_flag_bash_uses_direct_posix_markers_in_dry_run() {
        tb_cmd()
            .args(["run", "--shell", "bash", "--dry-run", "--", "echo hi"])
            .assert()
            .success()
            .stdout(predicate::eq(
                expected_direct_posix_dry_run("echo hi").into_bytes(),
            ));
    }

    #[test]
    fn shell_flag_sh_uses_direct_posix_markers_in_dry_run() {
        tb_cmd()
            .args(["run", "--shell", "sh", "--dry-run", "--", "echo hi"])
            .assert()
            .success()
            .stdout(predicate::eq(
                expected_direct_posix_dry_run("echo hi").into_bytes(),
            ));
    }

    #[test]
    fn no_shell_uses_sh_c_wrapper_in_dry_run_even_for_fish_target() {
        let session = TestSession::new();
        session.enter_shell("fish");

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--dry-run",
                "--",
                "echo hi",
            ])
            .assert()
            .success()
            .stdout(predicate::eq(
                expected_single_arg_dry_run("echo hi").into_bytes(),
            ));
    }
}

mod run_shell_adaptive_execution {
    use super::*;

    #[test]
    fn shell_flag_fish_single_arg_uses_active_shell_semantics() {
        let session = TestSession::new();
        session.enter_shell("fish");

        session
            .tb_command()
            .args([
                "run",
                "--shell",
                "fish",
                "--target",
                session.target(),
                "--",
                "math 1 + 2",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("3"));
    }

    #[test]
    fn shell_flag_fish_single_arg_allows_explicit_sh_escape_hatch() {
        let session = TestSession::new();
        session.enter_shell("fish");

        session
            .tb_command()
            .args([
                "run",
                "--shell",
                "fish",
                "--target",
                session.target(),
                "--",
                "sh -c 'echo $((1 + 2))'",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("3"));
    }

    #[test]
    fn shell_flag_fish_multi_arg_preserves_argument_boundaries_directly() {
        let session = TestSession::new();
        session.enter_shell("fish");

        session
            .tb_command()
            .args([
                "run",
                "--shell",
                "fish",
                "--target",
                session.target(),
                "--",
                "printf",
                "%s\\n",
                "two words",
                "$HOME",
                "*.rs",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("two words"))
            .stdout(predicate::str::contains("$HOME"))
            .stdout(predicate::str::contains("*.rs"));
    }

    #[test]
    fn shell_flag_bash_direct_path_preserves_output_and_exit_status() {
        let session = TestSession::new();
        session.enter_shell("bash");

        session
            .tb_command()
            .args([
                "run",
                "--shell",
                "bash",
                "--target",
                session.target(),
                "--",
                "printf '%s\\n' bash-direct; bash -c 'exit 17'",
            ])
            .assert()
            .failure()
            .code(17)
            .stdout(predicate::str::contains("bash-direct"));
    }

    #[test]
    fn shell_flag_sh_direct_path_preserves_output_and_exit_status() {
        let session = TestSession::new();
        session.enter_shell("sh");

        session
            .tb_command()
            .args([
                "run",
                "--shell",
                "sh",
                "--target",
                session.target(),
                "--",
                "printf '%s\\n' sh-direct; sh -c 'exit 23'",
            ])
            .assert()
            .failure()
            .code(23)
            .stdout(predicate::str::contains("sh-direct"));
    }

    #[test]
    fn no_shell_fallback_executes_via_sh_c_in_fish_pane() {
        let session = TestSession::new();
        session.enter_shell("fish");

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--",
                "test -z \"$version\"",
            ])
            .assert()
            .success();
    }
}

mod run_timeouts {
    use super::*;

    #[test]
    fn no_output_timeout_triggers() {
        let session = TestSession::new();

        // sleep produces no output, should timeout
        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--timeout",
                "2",
                "--",
                "sleep",
                "30",
            ])
            .timeout(Duration::from_secs(10))
            .assert()
            .failure()
            .code(124)
            .stderr(predicate::str::contains(
                "Timeout: no output for 2 seconds.",
            ))
            .stderr(predicate::str::contains(&format!(
                "tb check -t {}",
                session.target()
            )))
            .stderr(predicate::str::contains(
                "syntax error before markers completed",
            ))
            .stderr(predicate::str::contains("slow/silent command"))
            .stderr(predicate::str::contains(
                "increase --timeout / emit progress output",
            ));
    }

    #[test]
    fn max_time_timeout_triggers() {
        let session = TestSession::new();

        // Command that produces output but runs too long
        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--timeout",
                "60", // long no-output timeout
                "--max-time",
                "2", // short overall timeout
                "--",
                "sh",
                "-c",
                "while true; do echo tick; sleep 1; done",
            ])
            .timeout(Duration::from_secs(10))
            .assert()
            .failure()
            .code(124)
            .stderr(predicate::str::contains("Timeout"));
    }

    #[test]
    fn fast_command_does_not_timeout() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--timeout",
                "2",
                "--",
                "echo",
                "quick",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("quick"));
    }
}

mod run_output_truncation {
    use super::*;

    #[test]
    fn truncates_long_output() {
        let session = TestSession::new();

        // Generate 200 lines, request first 5 and last 5
        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--first",
                "5",
                "--last",
                "5",
                "--",
                "seq",
                "1",
                "200",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("1"))
            .stdout(predicate::str::contains("5"))
            .stdout(predicate::str::contains("truncated"))
            .stdout(predicate::str::contains("196"))
            .stdout(predicate::str::contains("200"));
    }

    #[test]
    fn does_not_truncate_short_output() {
        let session = TestSession::new();

        session
            .tb_command()
            .args([
                "run",
                "--target",
                session.target(),
                "--first",
                "50",
                "--last",
                "50",
                "--",
                "seq",
                "1",
                "10",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("1"))
            .stdout(predicate::str::contains("10"))
            // Should NOT contain truncation message
            .stdout(predicate::str::contains("truncated").not());
    }
}

mod run_with_a_person_at_the_terminal {
    use super::*;
    use std::thread;

    #[test]
    fn a_person_can_answer_a_prompt() {
        let session = TestSession::new();
        let mut run = session.tb_command();
        run.args(["run", "--target", session.target(), "--"])
            .arg("printf 'Go %s? ' on; read answer; echo \"said $answer\"");

        let output = thread::scope(|scope| {
            let run = scope.spawn(move || run.output().expect("tb run should run"));
            wait_for_pane_content(
                &session.tmux_name(),
                "the command's prompt",
                Duration::from_secs(10),
                |content| content.contains("Go on?"),
            );
            session.send_main_pane_command("maybe");
            run.join().expect("tb run should finish")
        });

        assert!(output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stdout).ends_with("said maybe\n"),
            "{output:?}"
        );
    }

    /// The demo that opens the site is a real run, with `a7x` in place of this
    /// session's random name.
    #[test]
    fn site_opens_with_an_answered_prompt() {
        let script = r#"printf "Go on? "; read word; echo "said $word""#;
        let session = TestSession::new();
        let mut run = session.tb_command();
        run.args(["run", "-t", session.target()]);
        run.args(["--timeout", "120", "--", script]);

        let output = thread::scope(|scope| {
            let run = scope.spawn(move || run.output().expect("tb run should run"));
            wait_for_pane_content(
                &session.tmux_name(),
                "the command's prompt, below the typed command that also has its words",
                Duration::from_secs(10),
                |content| content.trim_end().ends_with("\nGo on?"),
            );
            session.send_main_pane_command("maybe");
            run.join().expect("tb run should finish")
        });
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let shown = String::from_utf8(output.stdout).expect("output should be UTF-8");
        let shown = shown.trim_end().replace('&', "&amp;").replace('<', "&lt;");

        let command = format!("tb run -t a7x --timeout 120 -- '{script}'");
        let demo = format!("<pre><span class=\"cmd\">$ {command}</span>\n{shown}</pre>");
        let site = include_str!("../docs/index.html");
        let first_block = site.find("<pre").map_or("", |start| &site[start..]);
        assert!(
            first_block.starts_with(&demo),
            "the first code block in docs/index.html must be this real run:\n{demo}"
        );
    }

    #[test]
    fn half_typed_text_is_not_run_and_is_put_back() {
        let session = TestSession::new();
        session.enter_shell("bash");
        session.tmux(&["send-keys", "-t", &session.tmux_name(), "echo HALF TYPED"]);
        wait_for_pane_content(
            &session.tmux_name(),
            "half-typed text",
            Duration::from_secs(10),
            |content| content.contains("HALF TYPED"),
        );

        session
            .tb_command()
            .args(["run", "--target", session.target(), "--", "echo", "hi"])
            .assert()
            .success()
            .stdout("hi\n");

        let content = wait_for_pane_content(
            &session.tmux_name(),
            "half-typed text put back",
            Duration::from_secs(10),
            |content| content.trim_end().ends_with("echo HALF TYPED"),
        );
        assert!(
            !content
                .lines()
                .any(|line| line.trim_start().starts_with("HALF TYPED")),
            "the half-typed text was run:\n{content}"
        );
    }

    #[test]
    fn a_pane_in_copy_mode_is_left_as_it_is() {
        let session = TestSession::new();
        session.wait_for_shell_ready();
        session.tmux(&["copy-mode", "-t", &session.tmux_name()]);

        session
            .tb_command()
            .args(["run", "--target", session.target(), "--timeout", "2"])
            .args(["--", "echo", "hi"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("copy mode"));

        let mode = ["display-message", "-p", "-t", &session.tmux_name()];
        assert_eq!(
            session.tmux(&[&mode[..], &["#{pane_in_mode}"]].concat()),
            "1"
        );
    }

    #[test]
    fn a_program_already_running_is_not_interrupted() {
        let session = TestSession::new();
        session.enter_shell("sh");
        session.send_main_pane_command("sleep 5; echo program finished with $?");

        session
            .tb_command()
            .args(["run", "--target", session.target(), "--timeout", "2"])
            .args(["--", "echo", "hi"])
            .assert()
            .code(124)
            .stderr(predicate::str::contains("has not started"));

        wait_for_pane_content(
            &session.tmux_name(),
            "the program's own end",
            Duration::from_secs(10),
            |content| content.contains("program finished with 0"),
        );
    }

    #[test]
    fn another_pane_becoming_active_changes_nothing() {
        let session = TestSession::new();
        session.wait_for_shell_ready();
        let other = session.tmux(&[
            "split-window",
            "-d",
            "-P",
            "-F",
            "#{pane_id}",
            "-t",
            &session.tmux_name(),
            "sleep 100",
        ]);

        // The command itself moves the user to the other pane
        session
            .tb_command()
            .args(["run", "--target", session.target(), "--"])
            .arg(format!("tmux select-pane -t {other}; sleep 1; echo hi"))
            .assert()
            .success()
            .stdout("hi\n");
        session.wait_for_pane_count(2);
    }

    #[test]
    fn a_closed_pane_ends_the_wait() {
        let session = TestSession::new();
        session.enter_shell("bash");

        session
            .tb_command()
            .args(["run", "--shell", "bash", "--target", session.target()])
            .args(["--", "tmux kill-pane"])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("pane closed"));
    }

    #[test]
    fn a_dead_pane_is_refused() {
        let session = TestSession::new();
        session.tmux(&[
            "set-option",
            "-w",
            "-t",
            &session.tmux_name(),
            "remain-on-exit",
            "on",
        ]);
        session.tmux(&["respawn-pane", "-k", "-t", &session.tmux_name(), "true"]);
        wait_for_pane_content(
            &session.tmux_name(),
            "the pane to be dead",
            Duration::from_secs(10),
            |content| content.contains("Pane is dead"),
        );

        session
            .tb_command()
            .args(["run", "--target", session.target(), "--timeout", "2"])
            .args(["--", "echo", "hi"])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("has exited"));
    }
}

mod run_reports_what_happened {
    use super::*;

    fn run_script(session: &TestSession, script: &str) -> assert_cmd::assert::Assert {
        session
            .tb_command()
            .args(["run", "--target", session.target(), "--"])
            .arg(script)
            .assert()
    }

    #[test]
    fn exit_in_a_script_is_its_exit_status() {
        run_script(&TestSession::new(), "echo leaving; exit 3; echo no")
            .code(3)
            .stdout("leaving\n");
    }

    #[test]
    fn a_syntax_error_is_reported_at_once() {
        run_script(&TestSession::new(), "echo 'unclosed")
            .code(2)
            .stdout(predicate::str::contains("nterminated").or(predicate::str::contains("EOF")));
    }

    #[test]
    fn scripts_that_end_in_an_operator_finish() {
        let session = TestSession::new();
        run_script(&session, "echo one;").success().stdout("one\n");
        run_script(&session, "sleep 1 &").success().stdout("");
    }

    #[test]
    fn output_without_a_final_newline_is_exact() {
        run_script(&TestSession::new(), "printf hello")
            .success()
            .stdout("hello");
    }

    #[test]
    fn no_output_is_empty() {
        run_script(&TestSession::new(), "true").success().stdout("");
    }

    #[test]
    fn a_line_wider_than_the_pane_is_one_line() {
        let line = "0123456789".repeat(50);
        run_script(&TestSession::new(), &format!("echo {line}"))
            .success()
            .stdout(format!("{line}\n"));
    }

    #[test]
    fn a_pane_narrower_than_the_markers_works() {
        let session = TestSession::new();
        session.enter_shell("sh");
        session.tmux(&["resize-window", "-t", &session.tmux_name(), "-x", "15"]);
        run_script(&session, "echo hi").success().stdout("hi\n");
    }

    #[test]
    fn output_longer_than_the_scrollback_keeps_its_end() {
        let limit = tmux()
            .args(["set-option", "-g", "history-limit", "100"])
            .status()
            .expect("tmux should run");
        assert!(limit.success());

        run_script(&TestSession::new(), "seq 1 3000")
            .success()
            .stdout(predicate::str::ends_with("2999\n3000\n"))
            .stderr(predicate::str::contains("start of this output is gone"));
    }

    #[test]
    fn output_after_clearing_the_screen_is_kept() {
        run_script(&TestSession::new(), "echo before; clear; echo after")
            .success()
            .stdout(predicate::str::ends_with("after\n"));
    }

    #[test]
    fn progress_on_one_line_is_output() {
        let session = TestSession::new();
        session.wait_for_shell_ready();
        session
            .tb_command()
            .args(["run", "--target", session.target(), "--timeout", "4", "--"])
            .arg("for i in 1 2 3 4 5 6; do printf '\\r%d' $i; sleep 1; done; echo")
            .assert()
            .success()
            .stdout("6\n");
    }

    #[test]
    fn a_reader_that_stops_early_is_not_a_failure() {
        let session = TestSession::new();
        let mut command = std::process::Command::new("sh");
        command
            .args(["-c", "\"$0\" run -t \"$1\" -- 'sleep 1; seq 1 90' | true"])
            .arg(assert_cmd::cargo::cargo_bin("tb"))
            .arg(session.tmux_name())
            .env("TMUX_TMPDIR", common::tmux_dir())
            .env_remove("TMUX");
        let output = command.output().expect("sh should run");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    }
}

mod run_sends_the_command_unchanged {
    use super::*;

    const SCRIPT: &str =
        "printf '%s\\n' \"it's\" 'a \"b\" \\n $HOME `x` !y é 日本' \"back\\\\slash\"
cat <<END
second $((1 + 1))
END
exit 4 # done";
    const OUTPUT: &str = "it's\na \"b\" \\n $HOME `x` !y é 日本\nback\\slash\nsecond 2\n";

    #[test]
    fn a_script_is_the_same_in_every_shell() {
        for shell in ["bash", "fish", "sh"] {
            let session = TestSession::new();
            session.enter_shell(shell);
            session
                .tb_command()
                .args(["run", "--target", session.target(), "--"])
                .arg(SCRIPT)
                .assert()
                .code(4)
                .stdout(OUTPUT);
        }
    }

    #[test]
    fn a_direct_script_keeps_its_tabs_newlines_bangs_and_comments() {
        for shell in ["bash", "fish", "sh"] {
            let session = TestSession::new();
            session.enter_shell(shell);
            session
                .tb_command()
                .args(["run", "--shell", shell, "--target", session.target()])
                .arg("--")
                .arg("printf '%s\\n' \"a\tb!c\" | tr '\\t' T\necho second # comment")
                .assert()
                .success()
                .stdout("aTb!c\nsecond\n");
        }
    }

    #[test]
    fn arguments_keep_their_backslashes_quotes_and_bangs() {
        let arguments = [r"\\server\share", "it's `x`", "it's great!", r"it's \n"];
        for shell in [None, Some("bash"), Some("fish")] {
            let session = TestSession::new();
            session.enter_shell(shell.unwrap_or("sh"));
            let mut command = session.tb_command();
            command.args(["run", "--target", session.target()]);
            if let Some(shell) = shell {
                command.args(["--shell", shell]);
            }
            command
                .args(["--", "printf", "%s\\n"])
                .args(arguments)
                .assert()
                .success()
                .stdout(format!("{}\n", arguments.join("\n")));
        }
    }
}

mod run_in_the_named_pane {
    use super::*;

    fn new_session(name: &str) -> String {
        let output = tmux()
            .args(["new-session", "-d", "-P", "-F", "#{pane_id}", "-s", name])
            .output()
            .expect("tmux should run");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn assert_runs_in(target: &str, pane: &str) {
        tb_cmd()
            .args(["run", "-t", target, "--"])
            .arg("echo $TMUX_PANE")
            .assert()
            .success()
            .stdout(format!("{pane}\n"));
    }

    #[test]
    fn a_session_whose_name_is_a_number() {
        let numbered = new_session("0");
        new_session("later");
        assert_runs_in("0", &numbered);
    }

    #[test]
    fn a_session_named_like_another_sessions_window() {
        let named = new_session("work");
        new_session("later");
        let window = tmux()
            .args(["new-window", "-t", "later:", "-n", "work"])
            .status()
            .expect("tmux should run");
        assert!(window.success());
        assert_runs_in("work", &named);
    }

    #[test]
    fn a_pane_target_prints_only_the_output() {
        let session = TestSession::new();
        assert_runs_in(&session.pane_target(), "%0");
    }

    #[test]
    fn a_window_that_does_not_exist_is_not_found() {
        let session = TestSession::new();
        tb_cmd()
            .args(["launch", "-t", &format!("{}:99", session.tmux_name())])
            .args(["--", "true"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("not found"));
        session.wait_for_pane_count(1);
    }

    #[test]
    fn a_locale_without_utf8_finds_sessions_and_tasks() {
        new_session("café");
        for args in [
            &["launch", "-t", "café", "--", "true"][..],
            &["done", "-t", "café", "t1"],
        ] {
            tb_cmd().env("LC_ALL", "C").args(args).assert().success();
        }
    }
}
