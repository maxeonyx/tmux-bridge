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
        /// Tmux target (session, session:window.pane, or %pane)
        #[arg(short, long)]
        target: Option<String>,

        /// Shell syntax of the target pane (detect with `tb info`)
        #[arg(long, value_enum)]
        shell: Option<RunShell>,

        /// Print the exact command sent to tmux and exit
        #[arg(long)]
        dry_run: bool,

        /// No-output timeout in seconds
        #[arg(long, default_value = "10")]
        timeout: u64,

        /// Overall timeout in seconds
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

    /// Inspect the target pane and report shell confidence
    Info {
        /// Tmux target (session, session:window.pane, or %pane)
        #[arg(short, long)]
        target: Option<String>,
    },

    /// Launch a background task in a split pane (agent uses this)
    #[command(after_help = LAUNCH_AFTER_HELP)]
    Launch {
        /// Tmux target (session, session:window.pane, or %pane)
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

        /// Tmux target (session, session:window.pane, or %pane)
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

        /// Tmux target (session, session:window.pane, or %pane)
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
            // Check if session already exists
            if session_exists(&explicit_id) {
                return Err(format!("Session '{}' already exists.", explicit_id));
            }
            explicit_id
        }
        None => generate_session_id()?,
    };

    // Create the tmux session
    let tmux_name = tmux_session_name(&session_id);
    let status = Command::new("tmux")
        .args(["new-session", "-d", "-s", &tmux_name])
        .status()
        .map_err(|e| format!("Failed to run tmux: {}", e))?;

    if !status.success() {
        return Err("Failed to create tmux session.".to_string());
    }

    println!("Started session '{}'", session_id);
    println!();
    println!(
        "Tell your agent: tb run --target {} -- <command>",
        session_id
    );
    println!();

    use std::io::Write;
    let _ = std::io::stdout().flush();

    #[cfg(unix)]
    {
        // exec replaces this process with tmux attach
        use std::os::unix::process::CommandExt;
        let err = Command::new("tmux")
            .args(["attach-session", "-t", &tmux_name])
            .exec();
        Err(format!("Failed to attach to session: {}", err))
    }

    #[cfg(not(unix))]
    {
        let status = Command::new("tmux")
            .args(["attach-session", "-t", &tmux_name])
            .status()
            .map_err(|e| format!("Failed to run tmux: {}", e))?;

        if status.success() {
            Ok(())
        } else {
            Err("Failed to attach to session.".to_string())
        }
    }
}

/// Check if a session with the given ID already exists
fn session_exists(session_id: &str) -> bool {
    Command::new("tmux")
        .args(["has-session", "-t", &tmux_session_name(session_id)])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Generate a session ID with format: {first-free-letter}{random}{random}
fn generate_session_id() -> Result<String, String> {
    let prefix = session_prefix();

    // Get list of existing sessions with our prefix
    let output = Command::new("tmux")
        .args(["list-sessions", "-F", "#{session_name}"])
        .output()
        .map_err(|e| format!("Failed to list tmux sessions: {}", e))?;

    // Extract used first letters from {prefix}{letter}** sessions
    let stdout = String::from_utf8_lossy(&output.stdout);
    let used_letters: HashSet<char> = stdout
        .lines()
        .filter_map(|line| {
            if line.starts_with(&prefix) && line.len() > prefix.len() {
                line.chars().nth(prefix.len())
            } else {
                None
            }
        })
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
        println!("{}", build_shell_command(&command, "dryrunid", shell_kind));
        return Ok(());
    }

    let check_target = target.clone();
    let tmux_target = resolve_tmux_target(target)?;
    let check_target = check_target.unwrap_or_else(|| tmux_target.clone());

    // Generate unique marker ID
    let marker_id: String = {
        let mut rng = rand::thread_rng();
        (0..8)
            .map(|_| {
                let chars: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
                chars[rng.gen_range(0..chars.len())] as char
            })
            .collect()
    };

    let start_marker = format!("___START_{}___", marker_id);
    let end_marker_prefix = format!("___END_{}_", marker_id);

    // Build the shell command to inject
    let shell_command = build_shell_command(&command, &marker_id, shell_kind);

    // Send the command to tmux
    let status = Command::new("tmux")
        .args(["send-keys", "-t", &tmux_target, &shell_command, "Enter"])
        .status()
        .map_err(|e| format!("Failed to send command to tmux: {}", e))?;

    if !status.success() {
        return Err("Failed to send command to tmux.".to_string());
    }

    poll_for_completion(
        &tmux_target,
        &check_target,
        &start_marker,
        &end_marker_prefix,
        (timeout, max_time),
        (first, last),
    )
}

fn poll_for_completion(
    tmux_target: &str,
    check_target: &str,
    start_marker: &str,
    end_marker_prefix: &str,
    timeouts: (u64, u64),
    output_window: (usize, usize),
) -> Result<(), String> {
    let (timeout, max_time) = timeouts;
    let (first, last) = output_window;
    let start_time = std::time::Instant::now();
    let mut last_output_time = start_time;
    let mut last_output_len = 0;
    let poll_interval = std::time::Duration::from_millis(100);

    loop {
        std::thread::sleep(poll_interval);

        if start_time.elapsed().as_secs() >= max_time {
            kill_running_command(tmux_target);
            eprintln!("Timeout: max-time of {} seconds exceeded.", max_time);
            std::process::exit(124);
        }

        let output = capture_pane_scrollback(tmux_target)?;
        let pane_content = String::from_utf8_lossy(&output.stdout);

        if let Some(exit_code) = find_exit_code(&pane_content, end_marker_prefix) {
            let cmd_output = extract_output(&pane_content, start_marker, end_marker_prefix);
            print_output(&cmd_output, first, last);

            if exit_code != 0 {
                std::process::exit(exit_code);
            }
            return Ok(());
        }

        if pane_content.len() != last_output_len {
            last_output_len = pane_content.len();
            last_output_time = std::time::Instant::now();
        }

        if last_output_time.elapsed().as_secs() >= timeout {
            kill_running_command(tmux_target);
            eprintln!("Timeout: no output for {} seconds.", timeout);
            eprintln!("Check the pane first: tb check -t {}", check_target);
            eprintln!(
                "This may be a syntax error before markers completed, or a slow/silent command."
            );
            eprintln!("Fix the command, or increase --timeout / emit progress output.");
            std::process::exit(124);
        }
    }
}

fn cmd_info(target: Option<String>) -> Result<(), String> {
    let tmux_target = resolve_tmux_target(target)?;
    let assessment = probe_shell_assessment(&tmux_target)?;
    println!("{}", assessment.describe());
    Ok(())
}

fn is_special_tmux_target(target: &str) -> bool {
    target.starts_with('%') || target.contains(':') || target.contains('.')
}

fn tmux_session_exists_literal(target: &str) -> bool {
    let output = Command::new("tmux")
        .args(["list-sessions", "-F", "#{session_name}"])
        .output();

    match output {
        Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|session_name| session_name == target),
        _ => false,
    }
}

fn tmux_pane_target_exists(target: &str) -> bool {
    Command::new("tmux")
        .args(["display-message", "-p", "-t", target, "#{pane_id}"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn resolve_tmux_target(target: Option<String>) -> Result<String, String> {
    let target = target.ok_or_else(|| {
        "No target specified.\n\nUse --target TARGET.\nAsk the user which tmux target to use."
            .to_string()
    })?;

    if is_special_tmux_target(&target) {
        if tmux_pane_target_exists(&target) {
            return Ok(target);
        }

        return Err(format!(
            "Target '{}' not found.\n\nAsk the user which tmux target to use, or start a new bridge session with: tb start",
            target
        ));
    }

    if tmux_session_exists_literal(&target) {
        return Ok(target);
    }

    let fallback_target = tmux_session_name(&target);
    if tmux_session_exists_literal(&fallback_target) {
        return Ok(fallback_target);
    }

    Err(format!(
        "Target '{}' not found.\n\nAsk the user which tmux target to use, or start a new bridge session with: tb start",
        target
    ))
}

fn split_target(tmux_target: &str) -> Result<String, String> {
    let output = Command::new("tmux")
        .args(["display-message", "-p", "-t", tmux_target, "#{pane_id}"])
        .output()
        .map_err(|e| format!("Failed to inspect tmux target: {}", e))?;

    if !output.status.success() {
        return Err("Failed to inspect tmux target.".to_string());
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn capture_pane_scrollback(pane_target: &str) -> Result<std::process::Output, String> {
    Command::new("tmux")
        .args([
            "capture-pane",
            "-t",
            pane_target,
            "-p",
            "-S",
            "-32768", // Capture full scrollback
        ])
        .output()
        .map_err(|e| format!("Failed to capture pane: {}", e))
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

fn probe_shell_assessment(tmux_target: &str) -> Result<ShellAssessment, String> {
    let probe_marker = format!("___TB_INFO_PROBE_{}___", random_marker_id());
    let status = Command::new("tmux")
        .args([
            "send-keys",
            "-t",
            tmux_target,
            &probe_marker_command(&probe_marker),
            "Enter",
        ])
        .status()
        .map_err(|e| format!("Failed to send command to tmux: {}", e))?;

    if !status.success() {
        return Err("Failed to send command to tmux.".to_string());
    }

    match wait_for_probe_signature(tmux_target, &probe_marker)? {
        Some(kind) => Ok(ShellAssessment::confident(kind)),
        None => Ok(ShellAssessment::unknown()),
    }
}

fn probe_marker_command(marker: &str) -> String {
    format!(
        "printf '%s|%s|%s|%s\\n' {} \"$version\" \"$BASH_VERSION\" \"$0\"",
        quote_shell_arg(marker)
    )
}

fn wait_for_probe_signature(tmux_target: &str, marker: &str) -> Result<Option<ShellKind>, String> {
    // Interactive shells wrapped behind another foreground process can take a
    // little longer to repaint the probe line on busy CI runners.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let poll_interval = std::time::Duration::from_millis(100);
    let marker_prefix = format!("{}|", marker);

    while std::time::Instant::now() < deadline {
        std::thread::sleep(poll_interval);
        let output = capture_pane_scrollback(tmux_target)?;
        let pane_content = String::from_utf8_lossy(&output.stdout);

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

    if !fish_version.is_empty() {
        return Some(ShellKind::Fish);
    }

    let argv0_kind = shell_kind_from_argv0(argv0);
    if argv0_kind != ShellKind::Unknown {
        return Some(argv0_kind);
    }

    if !bash_version.is_empty() {
        return Some(ShellKind::Bash);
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

/// Build the shell command with markers
fn build_shell_command(command: &[String], marker_id: &str, shell_kind: ShellKind) -> String {
    let cmd_str = shell_command_text(command);

    match shell_kind {
        ShellKind::Fish => build_direct_shell_command(&cmd_str, marker_id, "{$status}"),
        ShellKind::Bash | ShellKind::Sh => build_direct_shell_command(&cmd_str, marker_id, "$?"),
        ShellKind::Unknown => build_fallback_shell_command(&cmd_str, marker_id),
    }
}

fn build_direct_shell_command(command_text: &str, marker_id: &str, exit_status: &str) -> String {
    format!(
        "echo ___START_{marker_id}___; {command_text}; echo ___END_{marker_id}_{exit_status}___"
    )
}

fn build_fallback_shell_command(command_text: &str, marker_id: &str) -> String {
    // Build the inner script that will run inside sh -c
    // This script: echoes start marker, runs command, echoes end marker with exit status.
    // Markers use only alphanumeric characters and underscores, so we keep them bare.
    let inner_script = format!(
        "echo ___START_{}___; {}; echo ___END_{}_$?___",
        marker_id, command_text, marker_id
    );

    // Transport the inner script through the active shell as an octal-escaped
    // byte stream, then let a fresh POSIX shell parse it. This keeps fallback
    // behavior consistent across fish and POSIX shells without corrupting the
    // exact script text that the inner `sh` should see.
    let encoded_script = encode_shell_bytes(&inner_script);

    format!("printf '%b' '{}' | sh", encoded_script)
}

fn encode_shell_bytes(s: &str) -> String {
    let mut encoded = String::with_capacity(s.len() * 4);
    for byte in s.bytes() {
        encoded.push('\\');
        encoded.push_str(&format!("{:03o}", byte));
    }
    encoded
}

fn shell_command_text(command: &[String]) -> String {
    match command {
        [script] => script.clone(),
        _ => command
            .iter()
            .map(|arg| quote_shell_arg(arg))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// Quote one argv element for the inner `sh -c` script.
///
/// We prefer the least noisy form that still preserves the exact argument:
/// bare for shell-safe text, double quotes for whitespace/metacharacters,
/// single quotes for literal shell symbols, and double quotes with escaping
/// only when the argument itself contains a single quote.
fn quote_shell_arg(s: &str) -> String {
    if is_bare_shell_arg(s) {
        return s.to_string();
    }

    if s.contains('\'') {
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
        .replace('!', "\\!")
}

/// Find exit code from end marker in output
fn find_exit_code(content: &str, end_marker_prefix: &str) -> Option<i32> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix(end_marker_prefix) {
            // Format: ___END_{id}_{exit_code}___
            if let Some(end) = rest.find("___")
                && let Ok(code) = rest[..end].parse::<i32>()
            {
                return Some(code);
            }
        }
    }
    None
}

/// Extract output between start and end markers
fn extract_output(content: &str, start_marker: &str, end_marker_prefix: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut start_idx = None;
    let mut end_idx = None;

    for (i, line) in lines.iter().enumerate() {
        // Match lines that start with the marker (not just contain it)
        if start_idx.is_none() && line.starts_with(start_marker) {
            start_idx = Some(i + 1); // Start after the marker line
        } else if start_idx.is_some() && line.starts_with(end_marker_prefix) {
            end_idx = Some(i);
            break;
        }
    }

    match (start_idx, end_idx) {
        (Some(s), Some(e)) if s < e => lines[s..e].join("\n"),
        _ => String::new(),
    }
}

/// Print output with truncation if needed
fn print_output(output: &str, first: usize, last: usize) {
    let lines: Vec<&str> = output.lines().collect();
    let total = lines.len();

    if total <= first + last {
        // No truncation needed
        println!("{}", output);
    } else {
        // Print first N lines
        for line in lines.iter().take(first) {
            println!("{}", line);
        }

        let truncated = total - first - last;
        println!("\n... ({} lines truncated) ...\n", truncated);

        // Print last N lines
        for line in lines.iter().skip(total - last) {
            println!("{}", line);
        }
    }
}

/// Kill running command in pane with SIGINT, then SIGQUIT
fn kill_running_command(tmux_target: &str) {
    // Send Ctrl+C (SIGINT)
    let _ = Command::new("tmux")
        .args(["send-keys", "-t", tmux_target, "C-c"])
        .status();

    std::thread::sleep(std::time::Duration::from_secs(3));

    // Send Ctrl+\ (SIGQUIT) as backup
    let _ = Command::new("tmux")
        .args(["send-keys", "-t", tmux_target, "C-\\"])
        .status();
}

fn cmd_launch(target: Option<String>, command: Vec<String>) -> Result<(), String> {
    let tmux_target = resolve_tmux_target(target)?;

    // Refuse before splitting, so the usual refusal never flashes up a pane
    let task_panes = list_panes_with_task_ids(&tmux_target)?;
    let task_count = task_panes
        .iter()
        .filter(|(_, task_id)| !task_id.is_empty())
        .count();

    if task_count >= MAX_TASKS {
        return Err(too_many_tasks());
    }

    let split_target = split_target(&tmux_target)?;

    let status = Command::new("tmux")
        .args([
            "split-window",
            "-t",
            &split_target,
            "-d",
            "-l",
            "5",
            "-P",
            "-F",
            "#{pane_id}",
        ])
        .output()
        .map_err(|e| format!("Failed to create task pane: {}", e))?;

    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        return Err(format!("Failed to create task pane: {}", stderr));
    }

    let pane_target = String::from_utf8_lossy(&status.stdout).trim().to_string();

    let task_id =
        start_task(&pane_target, &command).map_err(|e| match kill_pane(&pane_target) {
            Ok(()) => e,
            Err(kill_error) => format!("{}\n{}", e, kill_error),
        })?;

    println!("Task {} started.", task_id);
    println!(
        "Check status with: tb check --target {} {}",
        tmux_target, task_id
    );

    Ok(())
}

/// Name the new pane and send it the command. Returns the task ID.
fn start_task(pane_target: &str, command: &[String]) -> Result<String, String> {
    // Build a command that records the real exit status using a random marker.
    // The command itself runs in a child `sh`, so `exit`, syntax errors, and
    // other early termination cannot skip the completion record.
    let marker_id = random_marker_id();
    let cmd_str = build_task_command(command, &marker_id);

    // Bind both identifiers to the pane before starting the command. The
    // marker option lets `tb check` distinguish our completion record from
    // arbitrary task output.
    let status = Command::new("tmux")
        .args([
            "set-option",
            "-p",
            "-t",
            pane_target,
            "@tb_task_marker",
            &marker_id,
        ])
        .status()
        .map_err(|e| format!("Failed to identify task pane: {}", e))?;

    if !status.success() {
        return Err("Failed to identify task pane.".to_string());
    }

    let task_id = claim_task_id(pane_target)?;

    // Send the command to the new pane
    let status = Command::new("tmux")
        .args(["send-keys", "-t", pane_target, &cmd_str, "Enter"])
        .status()
        .map_err(|e| format!("Failed to send command to task pane: {}", e))?;

    if !status.success() {
        return Err("Failed to send command to task pane.".to_string());
    }

    Ok(task_id)
}

/// Tag the pane with the first task ID that no pane in its window has.
///
/// tmux runs one client's command sequence without interleaving another's, so
/// checking and tagging in one sequence keeps simultaneous launches apart.
fn claim_task_id(pane_target: &str) -> Result<String, String> {
    let mut sequence: Vec<String> = Vec::new();
    for n in 1..=MAX_TASKS {
        let named_or_taken =
            format!("#{{||:#{{@tb_task}},#{{m:*1*,#{{P:#{{==:#{{@tb_task}},t{n}}}}}}}}}");
        let claim = format!("set-option -p -t {pane_target} @tb_task t{n}");
        sequence.extend(
            [
                "if-shell",
                "-F",
                "-t",
                pane_target,
                &named_or_taken,
                "",
                &claim,
                ";",
            ]
            .map(str::to_string),
        );
    }

    let output = Command::new("tmux")
        .args(sequence)
        .args(["display-message", "-p", "-t", pane_target, "#{@tb_task}"])
        .output()
        .map_err(|e| format!("Failed to name task pane: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Failed to name task pane: {}", stderr));
    }

    let task_id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if task_id.is_empty() {
        return Err(too_many_tasks());
    }

    Ok(task_id)
}

fn kill_pane(pane_target: &str) -> Result<(), String> {
    let status = Command::new("tmux")
        .args(["kill-pane", "-t", pane_target])
        .status()
        .map_err(|e| format!("Failed to close task pane: {}", e))?;

    if !status.success() {
        return Err(format!("Failed to close task pane {}.", pane_target));
    }

    Ok(())
}

fn too_many_tasks() -> String {
    format!(
        "Error: too many background tasks (max {MAX_TASKS}).\n\nClose a task with: tb done <task>"
    )
}

fn build_task_command(command: &[String], marker_id: &str) -> String {
    let command_text = shell_command_text(command);
    let encoded_command = encode_shell_bytes(&command_text);
    let wrapper = format!(
        "printf '%b' '{}' | sh; tb_status=$?; printf '\\n___TB_TASK_DONE_{}_%s___\\n' \"$tb_status\"; exit \"$tb_status\"",
        encoded_command, marker_id
    );

    // Transport the wrapper through whichever interactive shell owns the
    // pane, then use POSIX `sh` for predictable status handling.
    let encoded_wrapper = encode_shell_bytes(&wrapper);
    format!("printf '%b' '{}' | sh", encoded_wrapper)
}

fn cmd_check(
    task: Option<String>,
    target: Option<String>,
    first: usize,
    last: usize,
) -> Result<(), String> {
    let tmux_target = resolve_tmux_target(target)?;

    let (pane_id, task) = match task {
        Some(task) => (find_task_pane(&tmux_target, &task)?, Some(task)),
        None => (tmux_target.clone(), None),
    };

    // Capture pane content
    let output = capture_pane_scrollback(&pane_id)?;

    if !output.status.success() {
        return match task {
            Some(task) => Err(format!("Task {} not found or pane inaccessible.", task)),
            None => Err("Main pane not found or pane inaccessible.".to_string()),
        };
    }

    let pane_content = String::from_utf8_lossy(&output.stdout);

    // Print the pane content (with truncation)
    print_output(&pane_content, first, last);

    if let Some(task) = task.as_deref() {
        let marker_id = task_marker_for_pane(&pane_id);
        report_task_check_status(task, &tmux_target, &pane_content, marker_id.as_deref());
    }

    Ok(())
}

fn report_task_check_status(
    task: &str,
    tmux_target: &str,
    pane_content: &str,
    marker_id: Option<&str>,
) {
    if is_process_running(pane_content) {
        return;
    }

    let exit_code = marker_id.and_then(|marker_id| find_task_exit_code(pane_content, marker_id));

    println!();
    match exit_code {
        Some(code) => println!("Task {} finished with exit code {}.", task, code),
        None => println!("Task {} appears complete.", task),
    }
    println!("Close pane with: tb done --target {} {}", tmux_target, task);
}

fn task_marker_for_pane(pane_id: &str) -> Option<String> {
    let output = Command::new("tmux")
        .args(["display-message", "-p", "-t", pane_id, "#{@tb_task_marker}"])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let marker = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!marker.is_empty()).then_some(marker)
}

/// Check if a process is still running in a pane
/// Returns true if likely running, false if likely finished
fn is_process_running(pane_content: &str) -> bool {
    let lines: Vec<&str> = pane_content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();

    // If no content, assume running (just started)
    if lines.is_empty() {
        return true;
    }

    // Check last line for common shell prompt patterns
    // This is a heuristic and won't be perfect
    let last_line = lines.last().unwrap_or(&"");

    // Prompts may be a bare character (`>` in fish), end with a prompt
    // character, or include path/user context before it.
    let trimmed = last_line.trim_end();
    let has_prompt_ending = matches!(trimmed, "$" | "#" | ">" | "%")
        || trimmed.ends_with("$ ")
        || trimmed.ends_with("# ")
        || trimmed.ends_with("> ")
        || trimmed.ends_with("% ")
        || trimmed.ends_with('$')
        || trimmed.ends_with('#')
        || trimmed.ends_with('>')
        || trimmed.ends_with('%');

    !has_prompt_ending
}

/// Find the exact completion record for this task's random marker.
fn find_task_exit_code(pane_content: &str, marker_id: &str) -> Option<i32> {
    let prefix = format!("___TB_TASK_DONE_{}_", marker_id);

    for line in pane_content.lines().rev() {
        let record = line.trim();
        if let Some(code) = record
            .strip_prefix(&prefix)
            .and_then(|record| record.strip_suffix("___"))
        {
            return code.parse::<i32>().ok();
        }
    }
    None
}

fn cmd_done(task: String, target: Option<String>) -> Result<(), String> {
    let tmux_target = resolve_tmux_target(target)?;

    // Find the pane with the matching task title
    let pane_id = find_task_pane(&tmux_target, &task)?;

    // Kill the pane
    let status = Command::new("tmux")
        .args(["kill-pane", "-t", &pane_id])
        .status()
        .map_err(|e| format!("Failed to close task pane: {}", e))?;

    if !status.success() {
        return Err(format!("Failed to close task {}.", task));
    }

    println!("Closed task {}.", task);

    Ok(())
}

/// Find pane ID for a task by its @tb_task option
fn list_panes_with_task_ids(tmux_target: &str) -> Result<Vec<(String, String)>, String> {
    let scope = pane_list_scope(tmux_target)?;
    let output = Command::new("tmux")
        .args(["list-panes", "-t", &scope, "-F", "#{pane_id}\t#{@tb_task}"])
        .output()
        .map_err(|e| format!("Failed to list panes: {}", e))?;

    if !output.status.success() {
        return Err("Failed to list panes.".to_string());
    }

    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            line.split_once('\t')
                .map(|(pane_id, task_id)| (pane_id.to_string(), task_id.to_string()))
        })
        .collect())
}

fn pane_list_scope(tmux_target: &str) -> Result<String, String> {
    let output = Command::new("tmux")
        .args([
            "display-message",
            "-p",
            "-t",
            tmux_target,
            "#{session_name}:#{window_index}",
        ])
        .output()
        .map_err(|e| format!("Failed to inspect tmux target: {}", e))?;

    if !output.status.success() {
        return Err("Failed to inspect tmux target.".to_string());
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn find_task_pane(tmux_target: &str, task: &str) -> Result<String, String> {
    for (pane_id, task_id) in list_panes_with_task_ids(tmux_target)? {
        if task_id == task {
            return Ok(pane_id);
        }
    }

    Err(format!(
        "Task {} not found.\n\nLaunch a task with: tb launch --target TARGET -- <command>",
        task
    ))
}
