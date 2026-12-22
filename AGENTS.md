# Agent Instructions

This repository is self-contained for development. A standalone clone must build, test, and release without an `agent-tools` checkout.

## TDD ratchet — read before testing

Run `cargo ratchet`, not plain `cargo test`. A new test must be red when first introduced and committed as `pending`; that expected red test keeps CI green. A new test must not pass when first introduced—doing so makes the ratchet and CI red. Push the red implementation commit, then wait for the trusted ledger workflow's ledger-only bot commit before implementing the fix. After implementation, rerun the ratchet, push the green commit, and again wait for the bot commit that records the promotion to `passing`.

`.test-status.json` is that bot's output. Never edit it by hand: the trusted ledger workflow rejects any pull request whose ledger changes come from an ordinary commit.

## Integration workflow

Run `devenv test` before committing and pushing; it includes `actionlint`, so workflow syntax is checked offline. Source CI does not run on push. Open a pull request, merge current `main` into the feature branch, then explicitly dispatch:

```bash
gh workflow run ci.yml --ref <feature-branch> -f pr_number=<number>
```

The repository-serialized run records the required `Ready` check, builds the release artifacts, auto-merges the pull request, publishes those same artifacts, and records `integrated-ci` on the exact merge commit.

## Project Overview

`tb` is a Rust CLI allowing AI agents to inject commands into an interactive terminal session controlled by a human user. Built on tmux.

## Commands

| Command | Purpose |
| --- | --- |
| `tb start` | Human starts session, displays ID like `a7x` |
| `tb info` | Agent probes pane to identify shell via observable behavior |
| `tb run` | Agent runs synchronous command, waits for output |
| `tb run --dry-run` | Agent prints the exact `tmux send-keys` string without running it |
| `tb launch` | Agent starts background task in split pane |
| `tb check` | Agent checks background task status/output, or captures main pane |
| `tb done` | Agent closes background task pane |

## Fundamental Constraints

`tb` operates on tmux panes whose foreground program may be an SSH client connected to a remote shell. The primary use case is a local tmux pane showing a remote shell over SSH.

The only reliable signal is **pane content** — what the human sees. tmux's local process metadata cannot see through SSH and only reflects the local client process, not the remote shell. Therefore:

- All pane interaction uses only `tmux send-keys` and `tmux capture-pane`, plus what tmux knows of the pane itself: its cursor, and whether it is dead or in copy mode
- Detection and probing must work through SSH — if it fails when the pane is an SSH session, it's broken
- Treat tmux as a transport to the pane, not a source of truth about what's running in it

## Key Design Decisions

1. **tmux is the foundation** - don't reinvent tmux
2. **Pane content is the source of truth** - `tb` must work through SSH, so shell detection uses only observable pane behavior (`send-keys` + `capture-pane`), never local process metadata
3. **Human terminal is primary** - agent is a guest, not the owner
4. **`tb run` behaves like a command wrapper** - stdout/exit status work normally
5. **Progressive disclosure** - each command only hints at the next logical step
6. **Multi-session support** - session IDs like `a7x` allow multiple bridges
7. **Background tasks** - up to 6 concurrent tasks in split panes

## Building and Testing

```bash
# Build
cargo build

# Run tests (they define the behavior)
cargo ratchet

# Run specific test file
cargo nextest run --test start
cargo nextest run --test info
cargo nextest run --test run
cargo nextest run --test launch
cargo nextest run --test check
cargo nextest run --test done

# Run with release optimizations
cargo build --release

# Stress test for flakiness (run N times, report pass rate)
./scripts/stress-test.sh 20
```

### Test Architecture

Tests are real E2E tests using real tmux sessions. The key principle: **never use fixed sleeps — always poll for observable state.** The test helpers in `tests/common/mod.rs` provide polling primitives:

- `wait_until(description, timeout, poll_interval, probe)` — generic polling
- `wait_for_pane_content(session, predicate, timeout)` — poll tmux pane capture
- `wait_for_pane_count(session, expected, timeout)` — poll pane count
- `wait_for_session_exists(prefix, id, timeout)` — poll session existence
- `TestSession::wait_for_check_output(task_id, predicate)` — poll `tb check` output
- `TestSession::wait_for_main_check_output(predicate)` — poll `tb check` (main pane)

When adding new tests: use these helpers instead of `thread::sleep`. If a new wait pattern is needed, add it to `tests/common/mod.rs`.

Each test process gets a tmux server of its own from `tests/common/mod.rs`, and a small `sh` process stops that server when the test process ends, even if it is killed. So reach tmux only through the helpers there (`tmux()`, `tb_cmd()`, `TestSession`): a plain `Command::new("tmux")` talks to the user's server. `cargo ratchet` and `cargo nextest` run each test in its own process; under `cargo test`, the tests in one file share a server.

## Releasing

The dispatched integration run releases. It tags the merge commit and attaches the artifacts it already built, so a tag never exists before the code it names is on `main`.

Bump `Cargo.toml`, `Cargo.lock` and `docs/version.json` together in the pull request; the Ready job rejects a version whose release tag already exists. Every integration run releases, so every pull request carries a version bump.

### After Release

Update the skill file in your opencode config if needed:

```bash
curl -sLo ~/.config/opencode/skills/tmux-bridge/SKILL.md \
     https://maxeonyx.github.io/tmux-bridge/SKILL.md
```

## Project Structure

```
src/
  main.rs         # CLI setup with clap, dispatch to commands
tests/
  start.rs        # E2E tests for tb start
  info.rs         # E2E tests for tb info
  run.rs          # E2E tests for tb run
  launch.rs       # E2E tests for tb launch
  check.rs        # E2E tests for tb check
  done.rs         # E2E tests for tb done
```

## Implementation Details

### Session naming

Sessions are named `tb-{id}` where id is `{letter}{random}{random}` (e.g., `tb-a7x`).

### Session resolution

Commands use `--target TARGET` / `-t`. Simple names first try a literal tmux session, then fall back to `tb-{name}` for `tb start` compatibility. Targets containing tmux syntax (`:`, `.`, `%`) pass through unchanged.

### Command markers

Format: `___START_$id___` and `___END_${id}_$exit_status___` where `$id` is random.

### Shell-adaptive wrappers

`tb run` uses direct marker wrappers only when the agent explicitly declares the shell with `--shell`:

- fish: `echo ___START_xxx___; <cmd>; echo ___END_xxx_{$status}___`
- bash / `sh`: `echo ___START_xxx___; <cmd>; echo ___END_xxx_$?___`
- unknown / not confident: `sh -c 'echo ___START_xxx___; trap : INT QUIT; sh -c "$(printf %b "$1")"; echo ___END_xxx_$?___' sh '<cmd>'`

The fallback reads the same in every shell. The command keeps the terminal as its stdin, so the user can answer its prompts. It runs in a `sh` of its own, so `exit`, a syntax error or Ctrl+C still reaches the end marker. `tb launch` uses the same wrapper with a marker of its own.

`<cmd>` is escaped for `printf %b` only where a shell, a line editor or a non-UTF-8 terminal would change it. With `--shell`, a command that can't be typed on one line before a `;` (it has a newline, a tab, a comment, `!`, or ends in an operator) goes the same way, through `eval`.

The agent learns the shell from `tb info` (which probes via observable pane behavior only), then passes `--shell fish` (or `bash`, `sh`) to `tb run`. Without `--shell`, `tb run` uses the conservative `sh -c` fallback.

### Sharing the pane with the user

- A target is resolved to a pane ID once, so the user can move to another pane while a command runs. A session name must match exactly.
- Text the user has half typed is cut before the command is sent (`C-k C-u`), and put back afterwards (`C-y`). A shell without a line editor can't put it back.
- A pane in copy mode, or whose program has exited, is refused.
- Wrapped lines are joined again when the pane is read, so a narrow pane doesn't split markers or output.

### Quoting principles

The human sees every command typed into their terminal. Quoting must be **correct** and **minimal** — only add quotes/escapes that are strictly necessary.

- **Single-arg mode (shell script):** A single argument after `--` is treated as shell code for the declared shell when `--shell` is given; otherwise it falls back to `sh -c '...'`. **Never** add your own `bash -c` wrapper just to get a shell script mode — that creates a redundant quoting layer. If you specifically want POSIX semantics in a fish pane, send `sh -c '...'` explicitly.
  - ✅ `tb run -- 'echo "hello"; ls -la'`
  - ❌ `tb run -- bash -c 'echo "hello"; ls -la'`
- **Multi-arg mode:** Multiple arguments after `--` are each quoted individually with smart per-arg quoting — bare for shell-safe text, double quotes for whitespace/metacharacters, single quotes for literal shell symbols (`\ $ \` " !`). This also goes direct when `--shell`is given, and falls back to`sh -c` otherwise.
- Markers (`___START_xxx___`) are alphanumeric + underscores — never quote them

### Timeout behavior

1. No-output timeout (default 10s) - no new output for N seconds
2. Overall timeout (default 120s) - total elapsed time
3. Two-phase kill: SIGINT, wait up to 3s, SIGQUIT if the command hasn't ended
4. A command that is typed but not started is left alone, because the program in the foreground belongs to the user or to another agent. The message says that the command may still run

### Background task layout

- `tb launch` splits the targeted pane directly
- Task accounting uses `@tb_task`-tagged panes only
- Maximum 6 concurrent background tasks per session, each with a name that no other task in the session has, in any window
- `tb check` reports a task as finished only from its completion marker, never from what the pane looks like

## Error Messages

Error messages should be self-documenting and guide the agent to the next action:

```
Error: No target specified.

Use --target TARGET.
Ask the user which tmux target to use.
```

## Code Style

- Rust, idiomatic
- Use `clap` derive macros for CLI parsing
- Shell out to `tmux` via `std::process::Command`
- Minimal dependencies - this is a simple tool
- Comments explain "why", not "what"

## What Not To Do

- Don't hide markers from the human terminal yet (future possibility)
- Don't add features without updating VISION.md
- Don't implement REPL support - it was removed in favor of simpler design
