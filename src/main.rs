//! tb - tmux bridge for AI agents
//!
//! A CLI tool that allows AI agents to inject commands into interactive
//! terminal sessions controlled by humans.

use clap::{Parser, Subcommand, ValueEnum};
use rand::Rng;
use std::collections::HashSet;
use std::env;
use std::process::Command;

const TOP_LEVEL_LONG_ABOUT: &str = "A tmux bridge for AI agents to run commands in interactive terminals\n\nWorkflow: human runs `tb start`, agent uses `tb info` -> `tb run` / `tb launch` / `tb check` / `tb done`.";

const RUN_AFTER_HELP: &str = "Examples:\n  $ tb run --target a7x -- ls -la\n  $ tb run --target a7x --shell bash -- 'echo hello && pwd'";

const LAUNCH_AFTER_HELP: &str = "Examples:\n  $ tb launch --target a7x -- npm run dev";

const MAX_TASKS: usize = 6;

const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Run tmux, whether or not it succeeds.
///
/// Without `-u`, and in an agent's non-UTF-8 locale, tmux prints tabs and every
/// non-ASCII character as `_`.
fn tmux_output(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("tmux")
        .arg("-u")
        .args(args)
        .output()
        .map_err(|e| format!("Failed to run tmux: {}", e))
}

/// Run tmux and return what it prints, or what it says went wrong.
fn tmux(args: &[&str]) -> Result<String, String> {
    let output = tmux_output(args)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Returns the tmux session prefix for this process.
///
/// TB_SESSION_PREFIX is primarily for test isolation. TB_TEST_MODE keeps tests
/// away from real tb-* sessions when no explicit prefix override is set.
fn session_prefix() -> String {
    if let Ok(prefix) = std::env::var("TB_SESSION_PREFIX") {
        return prefix;
    }

    if std::env::var("TB_TEST_MODE").is_ok() {
        "tbtest-".to_string()
    } else {
        "tb-".to_string()
    }
}

/// Format a full tmux session name from a session ID.
/// Idempotent: if session_id already has the prefix, returns it unchanged.
fn tmux_session_name(session_id: &str) -> String {
    let prefix = session_prefix();
    if session_id.starts_with(&prefix) {
        session_id.to_string()
    } else {
        format!("{}{}", prefix, session_id)
    }
}

#[derive(Parser)]
#[command(name = "tb")]
#[command(about = "A tmux bridge for AI agents to run commands in interactive terminals")]
#[command(long_about = TOP_LEVEL_LONG_ABOUT)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start a new tmux-bridge session (human runs this)
    Start {
        /// Use a specific session ID instead of auto-generating
        #[arg(short, long)]
        session: Option<String>,
    },

    /// Run a command synchronously and wait for output (agent uses this)
    #[command(after_help = RUN_AFTER_HELP)]
    Run {
        /// Tmux target, required (session, session:window.pane, or %pane)
        #[arg(short, long)]
        target: Option<String>,

        /// Run in the pane's own shell (`tb info` identifies it), so `cd` and variables persist but `exit` closes it; without this, the command runs in a separate `sh`
        #[arg(long, value_enum)]
        shell: Option<RunShell>,

        /// Print the exact command sent to tmux and exit
        #[arg(long)]
        dry_run: bool,

        /// Interrupt the command (exit 124) after this many seconds without output; raise it for prompts and quiet commands
        #[arg(long, default_value = "10")]
        timeout: u64,

        /// Interrupt the command (exit 124) after this many seconds in total, however long --timeout is
        #[arg(long, default_value = "120")]
        max_time: u64,

        /// Lines to show from start of output
        #[arg(long, default_value = "50")]
        first: usize,

        /// Lines to show from end of output
        #[arg(long, default_value = "50")]
        last: usize,

        /// The command to run
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },

    /// Identify the pane's shell by typing a probe command into it; use only at a shell prompt (`tb check` looks without typing)
    Info {
        /// Tmux target, required (session, session:window.pane, or %pane)
        #[arg(short, long)]
        target: Option<String>,
    },

    /// Launch a background task in a split pane (agent uses this)
    #[command(after_help = LAUNCH_AFTER_HELP)]
    Launch {
        /// Tmux target, required (session, session:window.pane, or %pane)
        #[arg(short, long)]
        target: Option<String>,

        /// The command to run
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },

    /// Check a task's status or capture the main pane
    Check {
        /// Optional task ID (e.g., t1); omit to capture the main pane
        task: Option<String>,

        /// Tmux target, required (session, session:window.pane, or %pane)
        #[arg(short, long)]
        target: Option<String>,

        /// Lines to show from start of output
        #[arg(long, default_value = "50")]
        first: usize,

        /// Lines to show from end of output
        #[arg(long, default_value = "50")]
        last: usize,
    },

    /// Close a background task's pane
    Done {
        /// The task ID (e.g., t1, t2)
        task: String,

        /// Tmux target, required (session, session:window.pane, or %pane)
        #[arg(short, long)]
        target: Option<String>,
    },
}

fn main() {
    if try_handle_version_request() {
        return;
    }

    let cli = Cli::parse();

    let result = match cli.command {
        Commands::Start { session } => cmd_start(session),
        Commands::Run {
            target,
            shell,
            dry_run,
            timeout,
            max_time,
            first,
            last,
            command,
        } => cmd_run(RunOptions {
            target,
            shell,
            dry_run,
            timeout,
            max_time,
            first,
            last,
            command,
        }),
        Commands::Info { target } => cmd_info(target),
        Commands::Launch { target, command } => cmd_launch(target, command),
        Commands::Check {
            task,
            target,
            first,
            last,
        } => cmd_check(task, target, first, last),
        Commands::Done { task, target } => cmd_done(task, target),
    };

    if let Err(e) = result {
        eprintln!("{}", e);
        std::process::exit(1);
    }
}

fn try_handle_version_request() -> bool {
    let args: Vec<String> = env::args().skip(1).collect();

    if is_version_json_request(&args) {
        println!(
            "{{\"package\":\"tb\",\"binary\":\"tb\",\"version\":\"{}\"}}",
            env!("CARGO_PKG_VERSION")
        );
        return true;
    }

    if is_version_request(&args) {
        println!("tb {}", env!("CARGO_PKG_VERSION"));
        return true;
    }

    false
}

fn is_version_request(args: &[String]) -> bool {
    args.len() == 1 && matches!(args[0].as_str(), "--version" | "-V")
}

fn is_version_json_request(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "--version" | "-V"))
        && args.iter().any(|arg| arg == "--json")
        && args
            .iter()
            .all(|arg| matches!(arg.as_str(), "--version" | "-V" | "--json"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ShellKind {
    Fish,
    Bash,
    Sh,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum RunShell {
    Fish,
    Bash,
    Sh,
}

impl From<RunShell> for ShellKind {
    fn from(value: RunShell) -> Self {
        match value {
            RunShell::Fish => ShellKind::Fish,
            RunShell::Bash => ShellKind::Bash,
            RunShell::Sh => ShellKind::Sh,
        }
    }
}

impl ShellKind {
    fn label(self) -> &'static str {
        match self {
            Self::Fish => "fish",
            Self::Bash => "bash",
            Self::Sh => "sh",
            Self::Unknown => "unknown",
        }
    }
}

struct ShellAssessment {
    kind: ShellKind,
}

struct RunOptions {
    target: Option<String>,
    shell: Option<RunShell>,
    dry_run: bool,
    timeout: u64,
    max_time: u64,
    first: usize,
    last: usize,
    command: Vec<String>,
}

impl ShellAssessment {
    fn confident(kind: ShellKind) -> Self {
        Self { kind }
    }

    fn unknown() -> Self {
        Self {
            kind: ShellKind::Unknown,
        }
    }

    fn describe(&self) -> String {
        match self.kind {
            ShellKind::Fish | ShellKind::Bash | ShellKind::Sh => {
                format!("Shell assessment: {} (confident)", self.kind.label())
            }
            ShellKind::Unknown => {
                "Shell assessment: unknown (direct shell-specific execution unsafe).".to_string()
            }
        }
    }
}

fn cmd_start(session: Option<String>) -> Result<(), String> {
    // tb start is for humans only - must be run interactively
    use std::io::IsTerminal;
    if !std::io::stdout().is_terminal() {
        return Err("tb start must be run in an interactive terminal.\n\n\
             Ask the user to run: tb start"
            .to_string());
    }

    let session_id = match session {
        Some(explicit_id) => {
            if find_session(&tmux_session_name(&explicit_id))?.is_some() {
                return Err(format!("Session '{}' already exists.", explicit_id));
            }
            explicit_id
        }
        None => generate_session_id()?,
    };

    let requested_name = tmux_session_name(&session_id);
    let created = tmux(&[
        "new-session",
        "-d",
        "-s",
        &requested_name,
        "-P",
        "-F",
        "#{session_id}\t#{session_name}",
    ])
    .map_err(|e| format!("Failed to create tmux session: {}", e))?;
    let (tmux_id, name) = created
        .trim_end()
        .split_once('\t')
        .ok_or_else(|| format!("Failed to read the new session's name from: {}", created))?;

    // Some tmux versions change characters in the name, and a session of the
    // user's own may already have the short one.
    let target = if name != requested_name || find_session(&session_id)?.is_some() {
        name
    } else {
        &session_id
    };

    println!("Started session '{}'", session_id);
    println!();
    println!(
        "Tell your agent: tb run --target {} -- <command>",
        quote_shell_arg(target, ShellKind::Unknown)
    );
    println!();

    use std::io::Write;
    let _ = std::io::stdout().flush();

    // Inside tmux, attaching is refused and switching is the equivalent
    let show = match env::var_os("TMUX") {
        Some(_) => "switch-client",
        None => "attach-session",
    };
    let mut command = Command::new("tmux");
    command.args([show, "-t", tmux_id]);

    #[cfg(unix)]
    {
        // exec replaces this process with tmux
        use std::os::unix::process::CommandExt;
        Err(format!("Failed to attach to session: {}", command.exec()))
    }

    #[cfg(not(unix))]
    {
        let status = command
            .status()
            .map_err(|e| format!("Failed to run tmux: {}", e))?;

        if status.success() {
            Ok(())
        } else {
            Err("Failed to attach to session.".to_string())
        }
    }
}

/// Find a session by its exact name; tmux's own lookup settles for a prefix.
fn find_session(name: &str) -> Result<Option<String>, String> {
    // It fails only when there is no server, and then there are no sessions
    let output = tmux_output(&["list-sessions", "-F", "#{session_id}\t#{session_name}"])?;

    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(_, session_name)| *session_name == name)
        .map(|(id, _)| id.to_string()))
}

/// Generate a session ID with format: {first-free-letter}{random}{random}
fn generate_session_id() -> Result<String, String> {
    let prefix = session_prefix();

    // Get list of existing sessions with our prefix
    let output = tmux_output(&["list-sessions", "-F", "#{session_name}"])?;

    // Extract used first letters from {prefix}{letter}** sessions
    let stdout = String::from_utf8_lossy(&output.stdout);
    let used_letters: HashSet<char> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix)?.chars().next())
        .collect();

    // Find first free letter
    let first_letter = ('a'..='z')
        .find(|c| !used_letters.contains(c))
        .ok_or_else(|| "All 26 session letters are in use.".to_string())?;

    // Generate 2 random alphanumeric chars
    let mut rng = rand::thread_rng();
    let chars: Vec<char> = "abcdefghijklmnopqrstuvwxyz0123456789".chars().collect();
    let r1 = chars[rng.gen_range(0..chars.len())];
    let r2 = chars[rng.gen_range(0..chars.len())];

    Ok(format!("{}{}{}", first_letter, r1, r2))
}

fn cmd_run(options: RunOptions) -> Result<(), String> {
    let RunOptions {
        target,
        shell,
        dry_run,
        timeout,
        max_time,
        first,
        last,
        command,
    } = options;

    let shell_kind = shell.map(Into::into).unwrap_or(ShellKind::Unknown);

    if dry_run {
        println!(
            "{}",
            build_shell_command(&command, "dryrunid", shell_kind).text
        );
        return Ok(());
    }

    let target = resolve_target(target)?;
    let marker_id = random_marker_id();
    let shell_command = build_shell_command(&command, &marker_id, shell_kind);

    let cleared_text = clear_command_line(&target.pane)?;
    tmux(&[
        "send-keys",
        "-t",
        &target.pane,
        &shell_command.text,
        "Enter",
    ])
    .map_err(|e| format!("Failed to send command to tmux: {}", e))?;

    let run = wait_for_completion(&target, &shell_command, (timeout, max_time))?;

    write_stdout(&truncate_output(&run.output, first, last))?;
    if run.start_is_gone {
        eprintln!(
            "Note: the start of this output is gone from the pane, because it was cleared or is longer than the scrollback. This is what is left."
        );
    }

    if cleared_text {
        restore_command_line(&target.pane);
    }

    if run.exit_code != 0 {
        std::process::exit(run.exit_code);
    }
    Ok(())
}

/// Wait for the command's end marker, or time out and exit.
fn wait_for_completion(
    target: &Target,
    command: &ShellCommand,
    timeouts: (u64, u64),
) -> Result<FinishedRun, String> {
    let (timeout, max_time) = timeouts;
    let start_time = std::time::Instant::now();
    let mut last_output_time = start_time;
    let mut last_content = String::new();

    loop {
        std::thread::sleep(POLL_INTERVAL);

        let content = capture_pane(&target.pane).map_err(|e| {
            format!(
                "The pane closed before the command finished, so its exit status is unknown: {}",
                e
            )
        })?;

        if let Some(run) = find_finished_run(&content, &command.marker_id) {
            return Ok(run);
        }

        if content != last_content {
            last_content = content;
            last_output_time = std::time::Instant::now();
        }

        let max_time_exceeded = start_time.elapsed().as_secs() >= max_time;
        if !max_time_exceeded && last_output_time.elapsed().as_secs() < timeout {
            continue;
        }

        let interrupted = interrupt_command(&target.pane, command, &last_content);

        if max_time_exceeded {
            eprintln!("Timeout: max-time of {} seconds exceeded.", max_time);
        } else {
            eprintln!("Timeout: no output for {} seconds.", timeout);
        }
        if interrupted {
            eprintln!("The command was interrupted.");
        } else {
            eprintln!("The command has not started: the pane is busy with something else.");
            eprintln!(
                "It is still typed there and may run when that ends, so do not send it again."
            );
        }
        eprintln!(
            "Check the pane first: tb check -t {}",
            quote_shell_arg(&target.name, ShellKind::Unknown)
        );
        if interrupted {
            eprintln!(
                "This may be a syntax error before markers completed, a prompt waiting for the user, or a slow/silent command."
            );
            eprintln!("Fix the command, or increase --timeout / emit progress output.");
        }
        std::process::exit(124);
    }
}

fn cmd_info(target: Option<String>) -> Result<(), String> {
    let target = resolve_target(target)?;
    let assessment = probe_shell_assessment(&target.pane)?;
    println!("{}", assessment.describe());
    Ok(())
}

/// One pane, by tmux's own IDs. A name is looked up once: what it means changes
/// when the user moves to another pane or window.
struct Target {
    name: String,
    pane: String,
    session: String,
}

fn resolve_target(target: Option<String>) -> Result<Target, String> {
    let target = target.ok_or_else(|| {
        "No target specified.\n\nUse --target TARGET.\nAsk the user which tmux target to use."
            .to_string()
    })?;

    let session = match find_session(&target)? {
        Some(id) => Some(id),
        None => find_session(&tmux_session_name(&target))?,
    };
    let tmux_target = match session {
        Some(id) => format!("{}:", id),
        None if target.contains(['%', ':', '.']) => target.clone(),
        None => return Err(target_not_found(&target)),
    };

    // `display-message` takes the nearest thing for a target that isn't there,
    // and `capture-pane` fails
    let output = tmux(&[
        "capture-pane",
        "-p",
        "-E",
        "0",
        "-t",
        &tmux_target,
        ";",
        "display-message",
        "-p",
        "-t",
        &tmux_target,
        "#{session_id}\t#{pane_id}",
    ])
    .map_err(|_| target_not_found(&target))?;
    let (session, pane) = output
        .lines()
        .last()
        .and_then(|ids| ids.split_once('\t'))
        .ok_or_else(|| target_not_found(&target))?;

    Ok(Target {
        pane: pane.to_string(),
        session: session.to_string(),
        name: target,
    })
}

fn target_not_found(target: &str) -> String {
    format!(
        "Target '{}' not found.\n\nAsk the user which tmux target to use, or start a new bridge session with: tb start",
        target
    )
}

/// The pane's whole scrollback, with the lines tmux wrapped joined up again.
fn capture_pane(pane: &str) -> Result<String, String> {
    tmux(&["capture-pane", "-p", "-J", "-S", "-", "-t", pane])
}

/// Where the cursor is, as (row, column), and the text of its line.
fn read_cursor(pane: &str) -> Result<((usize, usize), String), String> {
    let output = tmux(&[
        "capture-pane",
        "-p",
        "-t",
        pane,
        ";",
        "display-message",
        "-p",
        "-t",
        pane,
        "#{cursor_y} #{cursor_x}",
    ])?;
    let mut lines: Vec<&str> = output.lines().collect();
    let position = lines.pop().unwrap_or_default();

    position
        .split_once(' ')
        .and_then(|(row, column)| Some((row.parse().ok()?, column.parse().ok()?)))
        .map(|(row, column)| {
            let line = lines.get(row).unwrap_or(&"").to_string();
            ((row, column), line)
        })
        .ok_or_else(|| format!("Failed to read the cursor position from: {}", position))
}

/// Get the pane ready to be typed into, so that a command is never joined to
/// what the user has half typed. Returns whether there was such text; the shell
/// then holds it for `restore_command_line`.
fn clear_command_line(pane: &str) -> Result<bool, String> {
    let state = tmux(&[
        "display-message",
        "-p",
        "-t",
        pane,
        "#{pane_dead} #{pane_in_mode}",
    ])?;
    match state.trim().split_once(' ') {
        Some(("0", "0")) => {}
        Some(("0", _)) => {
            return Err(
                "The target pane is in copy mode: the user is scrolling or selecting there, and typed text would act as copy-mode keys. Nothing was sent.\n\nAsk the user to leave copy mode (q), then try again."
                    .to_string(),
            );
        }
        _ => {
            return Err(
                "The program in the target pane has exited, so nothing there can run a command.\n\nAsk the user which tmux target to use, or start a new bridge session with: tb start"
                    .to_string(),
            );
        }
    }

    let (before, line) = read_cursor(pane)?;
    if !has_typed_text(&line, before.1) {
        return Ok(false);
    }

    tmux(&["send-keys", "-t", pane, "C-k", "C-u"])?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if read_cursor(pane)?.0 < before {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the cursor's line holds more than an empty prompt. A wrong yes is
/// harmless, so it is the answer to any prompt this doesn't recognise.
fn has_typed_text(line: &str, column: usize) -> bool {
    if line.chars().nth(column).is_some_and(|c| !c.is_whitespace()) {
        return true;
    }

    let ends_prompt =
        |c: char| matches!(c, '$' | '#' | '%' | '>') || !(c.is_ascii() || c.is_alphanumeric());
    let before: Vec<char> = line.chars().take(column).collect();
    let prompt_len = (0..before.len())
        .find(|&i| ends_prompt(before[i]) && before.get(i + 1).is_none_or(|c| c.is_whitespace()))
        .map_or(0, |i| i + 1);

    before[prompt_len..]
        .iter()
        .any(|&c| !c.is_whitespace() && !ends_prompt(c))
}

/// Put back what `clear_command_line` took, once the shell shows its prompt.
fn restore_command_line(pane: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while std::time::Instant::now() < deadline {
        match read_cursor(pane) {
            Ok(((_, 0), _)) => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => break,
        }
    }
    let _ = tmux(&["send-keys", "-t", pane, "C-y"]);

    // A shell with no line editor has nothing to put back, and echoes the key
    std::thread::sleep(POLL_INTERVAL);
    if read_cursor(pane).is_ok_and(|(_, line)| line.ends_with("^Y")) {
        let _ = tmux(&["send-keys", "-t", pane, "BSpace"]);
    }
}

fn shell_kind_from_argv0(argv0: &str) -> ShellKind {
    let shell_name = argv0
        .rsplit('/')
        .next()
        .unwrap_or(argv0)
        .trim_start_matches('-');

    match shell_name {
        "bash" => ShellKind::Bash,
        "sh" | "dash" => ShellKind::Sh,
        _ => ShellKind::Unknown,
    }
}

fn probe_shell_assessment(pane: &str) -> Result<ShellAssessment, String> {
    let probe_marker = format!("___TB_INFO_PROBE_{}___", random_marker_id());
    let cleared_text = clear_command_line(pane)?;
    tmux(&[
        "send-keys",
        "-t",
        pane,
        &probe_marker_command(&probe_marker),
        "Enter",
    ])
    .map_err(|e| format!("Failed to send command to tmux: {}", e))?;

    match wait_for_probe_signature(pane, &probe_marker)? {
        Some(kind) => {
            if cleared_text {
                restore_command_line(pane);
            }
            Ok(ShellAssessment::confident(kind))
        }
        None => Ok(ShellAssessment::unknown()),
    }
}

fn probe_marker_command(marker: &str) -> String {
    format!("printf '%s|%s|%s|%s\\n' {marker} \"$version\" \"$BASH_VERSION\" \"$0\"")
}

fn wait_for_probe_signature(pane: &str, marker: &str) -> Result<Option<ShellKind>, String> {
    // Interactive shells wrapped behind another foreground process can take a
    // little longer to repaint the probe line on busy CI runners.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let marker_prefix = format!("{}|", marker);

    while std::time::Instant::now() < deadline {
        std::thread::sleep(POLL_INTERVAL);
        let pane_content = capture_pane(pane)?;

        for line in pane_content.lines() {
            // Ignore echoed or wrapped command text that happens to contain the
            // marker literal before the shell prints the expanded probe output.
            if let Some((_, signature)) = line.trim().split_once(&marker_prefix)
                && let Some(kind) = parse_probe_signature(signature)
            {
                return Ok(Some(kind));
            }
        }
    }

    Ok(None)
}

fn parse_probe_signature(signature: &str) -> Option<ShellKind> {
    let mut parts = signature.splitn(3, '|');
    let fish_version = parts.next().unwrap_or("");
    let bash_version = parts.next().unwrap_or("");
    let argv0 = parts.next().unwrap_or("");

    let argv0_kind = shell_kind_from_argv0(argv0);
    if argv0_kind != ShellKind::Unknown {
        return Some(argv0_kind);
    }

    if !bash_version.is_empty() {
        return Some(ShellKind::Bash);
    }

    // Any shell can have a variable called `version`, but only fish has no `$0`
    if !fish_version.is_empty() && argv0.is_empty() {
        return Some(ShellKind::Fish);
    }

    None
}

fn random_marker_id() -> String {
    let mut rng = rand::thread_rng();
    (0..8)
        .map(|_| {
            let chars: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
            chars[rng.gen_range(0..chars.len())] as char
        })
        .collect()
}

/// What `tb run` types into the pane.
struct ShellCommand {
    text: String,
    marker_id: String,
    /// Whether an unclosed quote or block could leave the shell waiting for more
    can_be_left_open: bool,
}

/// Build the shell command with markers
fn build_shell_command(command: &[String], marker_id: &str, shell_kind: ShellKind) -> ShellCommand {
    let script = shell_command_text(command, shell_kind);
    let start = start_marker(marker_id);
    let end = end_marker_prefix(marker_id);

    if shell_kind == ShellKind::Unknown {
        return ShellCommand {
            text: run_in_child_sh(
                &format!("echo {start}"),
                &script,
                &format!("echo {end}$?___"),
            ),
            marker_id: marker_id.to_string(),
            can_be_left_open: false,
        };
    }

    let can_be_typed = can_be_typed_before_semicolon(&script, shell_kind);
    let script = match shell_kind {
        _ if can_be_typed => script,
        ShellKind::Fish => format!(
            "eval (printf %b '{}' | string collect)",
            encode_for_printf(&script)
        ),
        _ => format!("eval \"$(printf %b '{}')\"", encode_for_printf(&script)),
    };
    let status = match shell_kind {
        ShellKind::Fish => "{$status}",
        _ => "$?",
    };

    ShellCommand {
        text: format!("echo {start}; {script}; echo {end}{status}___"),
        marker_id: marker_id.to_string(),
        can_be_left_open: can_be_typed,
    }
}

fn start_marker(marker_id: &str) -> String {
    format!("___START_{}___", marker_id)
}

fn end_marker_prefix(marker_id: &str) -> String {
    format!("___END_{}_", marker_id)
}

fn task_marker_prefix(marker_id: &str) -> String {
    format!("___TB_TASK_DONE_{}_", marker_id)
}

/// Run `script` in a `sh` of its own, between `before` and `after`.
///
/// Every shell reads this line the same way, and the script keeps the terminal
/// as its stdin. Its own `sh` means that `exit`, a syntax error or Ctrl+C ends
/// only the script, and `after` still runs.
fn run_in_child_sh(before: &str, script: &str, after: &str) -> String {
    format!(
        "sh -c '{before}; trap : INT QUIT; sh -c \"$(printf %b \"$1\")\"; {after}' sh '{}'",
        encode_for_printf(script)
    )
}

/// Encode text for `printf %b`, inside single quotes in any shell.
///
/// Only what a shell, a line editor or a non-UTF-8 terminal would change is
/// escaped, so the user can still read the command.
fn encode_for_printf(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'\\' | b'\'' => encoded.push_str(&format!("\\0{:03o}", byte)),
            b' '..=b'~' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("\\0{:03o}", byte)),
        }
    }
    encoded
}

/// Whether an interactive shell reads `script; ...` typed on one line as the
/// same script. Tabs complete, newlines submit, `!` recalls history, and a
/// comment or a trailing operator takes in what follows.
fn can_be_typed_before_semicolon(script: &str, shell_kind: ShellKind) -> bool {
    !script.trim().is_empty()
        && !script.contains(|c: char| c.is_control() || c == '#')
        && !script.trim_end().ends_with([';', '&', '|', '\\'])
        && (shell_kind == ShellKind::Fish || !script.contains('!'))
}

fn shell_command_text(command: &[String], shell_kind: ShellKind) -> String {
    match command {
        [script] => script.clone(),
        _ => command
            .iter()
            .map(|arg| quote_shell_arg(arg, shell_kind))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// Quote one argv element for the shell that will read it.
///
/// We prefer the least noisy form that still preserves the exact argument:
/// bare for shell-safe text, double quotes for whitespace/metacharacters,
/// single quotes for literal shell symbols, and double quotes with escaping
/// only when the argument itself contains a single quote.
fn quote_shell_arg(s: &str, shell_kind: ShellKind) -> String {
    if is_bare_shell_arg(s) {
        return s.to_string();
    }

    // Inside single quotes, fish still reads `\\` and `\'` as escapes
    if shell_kind == ShellKind::Fish && s.contains(['\\', '\'']) {
        return format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"));
    }

    if s.contains('\'') {
        // Inside double quotes, `\!` keeps its backslash
        if s.contains('!') {
            return format!("'{}'", s.replace('\'', "'\\''"));
        }
        return format!("\"{}\"", escape_for_double_quotes(s));
    }

    if s.chars().any(is_single_quote_symbol) {
        return format!("'{}'", s);
    }

    format!("\"{}\"", s)
}

/// Bare arguments need no quoting in the inner shell script.
fn is_bare_shell_arg(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '/' | ',' | ':' | '@' | '=' | '+' | '%')
        })
}

/// These characters are easiest to preserve literally with single quotes,
/// as long as the argument does not itself contain a single quote.
fn is_single_quote_symbol(c: char) -> bool {
    matches!(c, '\\' | '$' | '`' | '"' | '!')
}

/// Escape the characters that still have meaning inside double quotes.
fn escape_for_double_quotes(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('$', "\\$")
        .replace('`', "\\`")
        .replace('"', "\\\"")
}

struct FinishedRun {
    exit_code: i32,
    output: String,
    start_is_gone: bool,
}

fn find_finished_run(content: &str, marker_id: &str) -> Option<FinishedRun> {
    let (end, exit_code) = find_exit_code(content, &end_marker_prefix(marker_id))?;
    let until_end = &content[..end];
    let start = find_output_start(until_end, marker_id);

    Some(FinishedRun {
        exit_code,
        output: until_end[start.unwrap_or(0)..].to_string(),
        start_is_gone: start.is_none(),
    })
}

/// Find `{prefix}{exit_code}___`, and where it begins. It follows straight on
/// from output with no final newline. The typed command holds the marker too,
/// but with `$?` in place of the number.
fn find_exit_code(content: &str, prefix: &str) -> Option<(usize, i32)> {
    content.match_indices(prefix).find_map(|(index, _)| {
        let (code, _) = content[index + prefix.len()..].split_once("___")?;
        Some((index, code.parse().ok()?))
    })
}

/// Find where the output begins: after the last line that ends with the start
/// marker. In the typed command, more text follows it.
fn find_output_start(content: &str, marker_id: &str) -> Option<usize> {
    let marker = start_marker(marker_id);
    let mut line_end = 0;
    let mut start = None;

    for line in content.split_inclusive('\n') {
        line_end += line.len();
        if line.trim_end().ends_with(&marker) {
            start = Some(line_end);
        }
    }
    start
}

/// Keep the first and last lines, and say how many went from between them.
fn truncate_output(output: &str, first: usize, last: usize) -> String {
    let lines: Vec<&str> = output.split_inclusive('\n').collect();
    let truncated = lines.len().saturating_sub(first.saturating_add(last));
    if truncated == 0 {
        return output.to_string();
    }

    format!(
        "{}\n... ({} lines truncated) ...\n\n{}",
        lines[..first].concat(),
        truncated,
        lines[lines.len() - last..].concat()
    )
}

/// A reader such as `head` may stop before the end, which is not a failure.
fn write_stdout(text: &str) -> Result<(), String> {
    use std::io::{ErrorKind, Write};

    let mut stdout = std::io::stdout();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            Err(format!("Failed to write the output: {}", e))
        }
        _ => Ok(()),
    }
}

/// Interrupt the command: SIGINT, then SIGQUIT if it runs on for 3 seconds.
///
/// Returns false, and does nothing, if the command is typed but not started:
/// the program in the foreground is then the user's, or another agent's.
fn interrupt_command(pane: &str, command: &ShellCommand, content: &str) -> bool {
    let started = !content.contains(&start_marker(&command.marker_id))
        || find_output_start(content, &command.marker_id).is_some();

    if !started {
        let at_open_prompt =
            command.can_be_left_open && read_cursor(pane).is_ok_and(|((_, column), _)| column > 0);
        if !at_open_prompt {
            return false;
        }
    }

    // In copy mode, keys don't reach the command. Fails when it isn't.
    let _ = tmux(&["send-keys", "-X", "-t", pane, "cancel"]);
    let _ = tmux(&["send-keys", "-t", pane, "C-c"]);

    if !started {
        return true;
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(POLL_INTERVAL);
        match capture_pane(pane) {
            Ok(content) if find_finished_run(&content, &command.marker_id).is_none() => {}
            _ => return true,
        }
    }

    let _ = tmux(&["send-keys", "-t", pane, "C-\\"]);
    true
}

fn cmd_launch(target: Option<String>, command: Vec<String>) -> Result<(), String> {
    let target = resolve_target(target)?;

    // Refuse before splitting, so the usual refusal never flashes up a pane
    if list_task_panes(&target.session)?.len() >= MAX_TASKS {
        return Err(too_many_tasks());
    }

    let pane = tmux(&[
        "split-window",
        "-t",
        &target.pane,
        "-d",
        "-Z", // Keep the user's zoom
        "-l",
        "5",
        "-P",
        "-F",
        "#{pane_id}",
    ])
    .map_err(|e| format!("Failed to create task pane: {}", e))?;
    let pane = pane.trim();

    let task_id = start_task(pane, &command).map_err(|e| match kill_pane(pane) {
        Ok(()) => e,
        Err(kill_error) => format!("{}\n{}", e, kill_error),
    })?;

    println!("Task {} started.", task_id);
    println!(
        "Check status with: tb check --target {} {}",
        quote_shell_arg(&target.name, ShellKind::Unknown),
        task_id
    );

    Ok(())
}

/// Name the new pane and send it the command. Returns the task ID.
fn start_task(pane: &str, command: &[String]) -> Result<String, String> {
    let marker_id = random_marker_id();
    let task_command = build_task_command(command, &marker_id);

    // Bind both identifiers to the pane before starting the command. The
    // marker option lets `tb check` distinguish our completion record from
    // arbitrary task output. A window with synchronised panes would otherwise
    // type the command into every pane.
    tmux(&[
        "set-option",
        "-p",
        "-t",
        pane,
        "@tb_task_marker",
        &marker_id,
        ";",
        "set-option",
        "-p",
        "-t",
        pane,
        "synchronize-panes",
        "off",
    ])
    .map_err(|e| format!("Failed to identify task pane: {}", e))?;

    let task_id = claim_task_id(pane)?;

    // Until the shell takes over the terminal, a line is cut at 4096 bytes
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline
        && capture_pane(pane).is_ok_and(|content| content.trim().is_empty())
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    tmux(&["send-keys", "-t", pane, &task_command, "Enter"])
        .map_err(|e| format!("Failed to send command to task pane: {}", e))?;

    Ok(task_id)
}

/// Tag the pane with the first task ID that no pane in its session has.
///
/// tmux runs one client's command sequence without interleaving another's, so
/// checking and tagging in one sequence keeps simultaneous launches apart.
fn claim_task_id(pane: &str) -> Result<String, String> {
    let mut sequence: Vec<String> = Vec::new();
    for n in 1..=MAX_TASKS {
        let named_or_taken =
            format!("#{{||:#{{@tb_task}},#{{m:*1*,#{{W:#{{P:#{{==:#{{@tb_task}},t{n}}}}}}}}}}}");
        let claim = format!("set-option -p -t {pane} @tb_task t{n}");
        sequence.extend(
            [
                "if-shell",
                "-F",
                "-t",
                pane,
                &named_or_taken,
                "",
                &claim,
                ";",
            ]
            .map(str::to_string),
        );
    }
    sequence.extend(["display-message", "-p", "-t", pane, "#{@tb_task}"].map(str::to_string));

    let sequence: Vec<&str> = sequence.iter().map(String::as_str).collect();
    let task_id = tmux(&sequence).map_err(|e| format!("Failed to name task pane: {}", e))?;

    match task_id.trim() {
        "" => Err(too_many_tasks()),
        task_id => Ok(task_id.to_string()),
    }
}

/// Close the pane. tmux unzooms the window for that, so zoom it again.
fn kill_pane(pane: &str) -> Result<(), String> {
    let close = |e| format!("Failed to close task pane {}: {}", pane, e);
    let zoomed_window = tmux(&[
        "display-message",
        "-p",
        "-t",
        pane,
        "#{?#{&&:#{window_zoomed_flag},#{!=:#{pane_active},1}},#{window_id},}",
    ])
    .map_err(close)?;

    tmux(&["kill-pane", "-t", pane]).map_err(close)?;

    if !zoomed_window.trim().is_empty() {
        let _ = tmux(&["resize-pane", "-Z", "-t", zoomed_window.trim()]);
    }
    Ok(())
}

fn too_many_tasks() -> String {
    format!(
        "Error: too many background tasks (max {MAX_TASKS}).\n\nClose a task with: tb done <task>"
    )
}

fn build_task_command(command: &[String], marker_id: &str) -> String {
    let marker = task_marker_prefix(marker_id);
    run_in_child_sh(
        ":",
        &shell_command_text(command, ShellKind::Unknown),
        &format!("tb_status=$?; echo; echo {marker}${{tb_status}}___; exit $tb_status"),
    )
}

fn cmd_check(
    task: Option<String>,
    target: Option<String>,
    first: usize,
    last: usize,
) -> Result<(), String> {
    let target = resolve_target(target)?;

    let pane = match &task {
        Some(task) => find_task_pane(&target.session, task)?,
        None => target.pane,
    };

    let content = capture_pane(&pane).map_err(|e| format!("Failed to read the pane: {}", e))?;

    // Below the cursor, the screen is blank lines
    let mut report = truncate_output(&format!("{}\n", content.trim_end()), first, last);

    if let Some(task) = task {
        let marker_id = tmux(&["display-message", "-p", "-t", &pane, "#{@tb_task_marker}"])?;
        if let Some((_, code)) = find_exit_code(&content, &task_marker_prefix(marker_id.trim())) {
            report.push_str(&format!(
                "\nTask {} finished with exit code {}.\nClose pane with: tb done --target {} {}\n",
                task,
                code,
                quote_shell_arg(&target.name, ShellKind::Unknown),
                task
            ));
        }
    }

    write_stdout(&report)
}

fn cmd_done(task: String, target: Option<String>) -> Result<(), String> {
    let target = resolve_target(target)?;
    kill_pane(&find_task_pane(&target.session, &task)?)?;

    println!("Closed task {}.", task);

    Ok(())
}

/// The session's task panes, in any window: each pane's ID and task ID.
fn list_task_panes(session: &str) -> Result<Vec<(String, String)>, String> {
    let panes = tmux(&[
        "list-panes",
        "-s",
        "-t",
        session,
        "-F",
        "#{pane_id}\t#{@tb_task}",
    ])
    .map_err(|e| format!("Failed to list panes: {}", e))?;

    Ok(panes
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, task_id)| !task_id.is_empty())
        .map(|(pane, task_id)| (pane.to_string(), task_id.to_string()))
        .collect())
}

fn find_task_pane(session: &str, task: &str) -> Result<String, String> {
    list_task_panes(session)?
        .into_iter()
        .find(|(_, task_id)| task_id == task)
        .map(|(pane, _)| pane)
        .ok_or_else(|| {
            format!(
                "Task {} not found.\n\nLaunch a task with: tb launch --target TARGET -- <command>",
                task
            )
        })
}
