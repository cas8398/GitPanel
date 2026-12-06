pub mod commands;
pub mod diff;
pub mod repository;
pub mod status;

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::{AppError, Result};

const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);

const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);

const POLL_INTERVAL: Duration = Duration::from_millis(25);

const MAX_STDOUT_BYTES: u64 = 64 * 1024 * 1024;

const MAX_STDERR_BYTES: u64 = 8 * 1024 * 1024;

static CAPTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Executes Git and requires a successful exit code.
///
/// Existing repository, status, and command modules
/// can continue using this function unchanged.
pub(super) fn run<I, S>(directory: &Path, args: I) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args = collect_arguments(args);

    let command_name = safe_command_name(&args);

    let output = run_output(directory, &args)?;

    if !output.status.success() {
        return Err(AppError::GitCommandFailed {
            command: command_name,
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    Ok(output)
}

/// Executes Git while preserving its exit status.
///
/// Some Git commands use nonzero exit codes as
/// normal results. For example, git diff --no-index
/// returns 1 when differences are found.
///
/// Timeout and execution failures still return Err.
pub(super) fn run_output<I, S>(directory: &Path, args: I) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args = collect_arguments(args);

    let command_name = safe_command_name(&args);

    let timeout = command_timeout(&args);

    let mut command = Command::new("git");

    command
        .current_dir(directory)
        .args(&args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_PAGER", "cat");

    execute_captured(&mut command, &command_name, timeout)
}

/// Converts arguments into owned values while
/// preserving non-UTF-8 Unix filenames.
fn collect_arguments<I, S>(args: I) -> Vec<OsString>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    args.into_iter()
        .map(|arg| arg.as_ref().to_os_string())
        .collect()
}

/// Returns a safe, recognized Git subcommand.
///
/// Never use arbitrary arguments in diagnostic labels.
fn subcommand(args: &[OsString]) -> Option<&'static str> {
    let candidate = args
        .iter()
        .find(|argument| !argument.as_os_str().as_encoded_bytes().starts_with(b"-"))?;

    match candidate.to_str()? {
        "status" => Some("status"),
        "rev-parse" => Some("rev-parse"),
        "ls-files" => Some("ls-files"),
        "diff" => Some("diff"),
        "add" => Some("add"),
        "reset" => Some("reset"),
        "commit" => Some("commit"),
        "fetch" => Some("fetch"),
        "pull" => Some("pull"),
        "push" => Some("push"),
        "branch" => Some("branch"),
        "config" => Some("config"),
        "show" => Some("show"),
        "log" => Some("log"),
        "remote" => Some("remote"),
        _ => None,
    }
}

/// Builds diagnostic labels without exposing
/// filenames, commit messages, or remote arguments.
fn safe_command_name(args: &[OsString]) -> String {
    match subcommand(args) {
        Some(command) => format!("git {command}"),
        None => String::from("git"),
    }
}

/// Selects an execution timeout based on the
/// recognized Git operation.
fn command_timeout(args: &[OsString]) -> Duration {
    match subcommand(args) {
        Some("fetch" | "pull" | "push") => NETWORK_TIMEOUT,

        _ => LOCAL_TIMEOUT,
    }
}

/// Executes a subprocess with bounded waiting.
///
/// Temporary files are used instead of pipes
/// to avoid pipe-buffer deadlocks and blocking
/// reads from inherited subprocess descriptors.
fn execute_captured(
    command: &mut Command,
    command_name: &str,
    timeout: Duration,
) -> Result<Output> {
    let stdout = create_capture_file("stdout")?;
    let stderr = create_capture_file("stderr")?;

    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stderr.try_clone()?))
        .process_group(0);

    let mut child = match command.spawn() {
        Ok(child) => child,

        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && command.get_program() == OsStr::new("git") =>
        {
            return Err(AppError::GitNotFound);
        }

        Err(error) => {
            return Err(AppError::Io(error));
        }
    };

    let started = Instant::now();

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                break status;
            }

            Ok(None) => {}

            Err(error) => {
                terminate_process_group(&mut child);

                return Err(AppError::Io(error));
            }
        }

        // Detect excessive output while the
        // subprocess is still running.
        let output_check = check_capture_size(&stdout, MAX_STDOUT_BYTES, "stdout")
            .and_then(|_| check_capture_size(&stderr, MAX_STDERR_BYTES, "stderr"));

        if let Err(error) = output_check {
            terminate_process_group(&mut child);

            return Err(error);
        }

        let elapsed = started.elapsed();

        if elapsed >= timeout {
            terminate_process_group(&mut child);

            return Err(AppError::Application(format!(
                "{command_name} timed out after \
                     {:.1} seconds. Check the repository \
                     and remote connection before retrying.",
                timeout.as_secs_f64(),
            )));
        }

        thread::sleep(POLL_INTERVAL.min(timeout.saturating_sub(elapsed)));
    };

    // Check again after subprocess completion.
    let stdout = read_capture(&stdout, MAX_STDOUT_BYTES, "stdout")?;

    let stderr = read_capture(&stderr, MAX_STDERR_BYTES, "stderr")?;

    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Creates an anonymous temporary capture file.
///
/// The filename is removed immediately after opening.
/// Unix keeps the underlying file alive until all
/// descriptors have been closed.
///
/// Files are created exclusively with mode 0600.
fn create_capture_file(stream: &str) -> Result<File> {
    let directory = std::env::temp_dir();

    for _ in 0..128 {
        let sequence = CAPTURE_COUNTER.fetch_add(1, Ordering::Relaxed);

        let filename = format!(".gitpanel-{}-{sequence}-{stream}", std::process::id(),);

        let path = directory.join(filename);

        let result = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path);

        match result {
            Ok(file) => {
                // Unlink immediately to prevent
                // ordinary temporary file leftovers.
                fs::remove_file(&path)?;

                return Ok(file);
            }

            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }

            Err(error) => {
                return Err(AppError::Io(error));
            }
        }
    }

    Err(AppError::Application(
        "Unable to allocate a Git output capture file.".into(),
    ))
}

/// Checks captured output against its maximum size.
fn check_capture_size(file: &File, limit: u64, stream: &str) -> Result<u64> {
    let size = file.metadata()?.len();

    if size > limit {
        return Err(AppError::Application(format!(
            "Git {stream} exceeded the \
                 {} MiB capture limit.",
            limit / (1024 * 1024),
        )));
    }

    Ok(size)
}

/// Reads a bounded snapshot of subprocess output.
///
/// Positional reads do not modify the file offset
/// shared with inherited subprocess descriptors.
fn read_capture(file: &File, limit: u64, stream: &str) -> Result<Vec<u8>> {
    let size = check_capture_size(file, limit, stream)?;

    let mut output = Vec::with_capacity(size as usize);

    let mut offset = 0_u64;

    let mut buffer = [0_u8; 8192];

    while offset < size {
        let remaining = size - offset;

        let length = remaining.min(buffer.len() as u64) as usize;

        let count = match file.read_at(&mut buffer[..length], offset) {
            Ok(0) => break,

            Ok(count) => count,

            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                continue;
            }

            Err(error) => {
                return Err(AppError::Io(error));
            }
        };

        output.extend_from_slice(&buffer[..count]);

        offset += count as u64;
    }

    Ok(output)
}

/// Terminates the isolated subprocess group.
///
/// Killing the process group also targets ordinary
/// Git child processes that remain in that group.
///
/// The direct child is always killed and reaped
/// as a fallback.
fn terminate_process_group(child: &mut Child) {
    let group = format!("-{}", child.id());

    // Debian provides /bin/kill through procps.
    // Arguments are passed directly, without a shell.
    let _ = Command::new("/bin/kill")
        .arg("-KILL")
        .arg("--")
        .arg(&group)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    // Fallback if group termination fails.
    let _ = child.kill();

    // Reap the direct child to avoid zombie processes.
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn arguments(values: &[&str]) -> Vec<OsString> {
        values.iter().map(|value| OsString::from(*value)).collect()
    }

    #[test]
    fn local_operation_timeout() {
        let args = arguments(&["--no-optional-locks", "status", "--porcelain=v2"]);

        assert_eq!(command_timeout(&args), LOCAL_TIMEOUT,);
    }

    #[test]
    fn network_operation_timeout() {
        for operation in ["fetch", "pull", "push"] {
            let args = arguments(&[operation]);

            assert_eq!(command_timeout(&args), NETWORK_TIMEOUT,);
        }
    }

    #[test]
    fn sanitize_command_label() {
        let args = arguments(&["commit", "-m", "private commit message"]);

        assert_eq!(safe_command_name(&args), "git commit",);
    }

    #[test]
    fn unknown_command_label_is_safe() {
        let args = arguments(&["unknown-private-value"]);

        assert_eq!(safe_command_name(&args), "git",);
    }

    #[test]
    fn capture_stdout_and_stderr() {
        let mut command = Command::new("/bin/sh");

        command.args(["-c", "printf 'stdout'; printf 'stderr' >&2"]);

        let output =
            execute_captured(&mut command, "test subprocess", Duration::from_secs(5)).unwrap();

        assert!(output.status.success());

        assert_eq!(output.stdout, b"stdout");
        assert_eq!(output.stderr, b"stderr");
    }

    #[test]
    fn preserve_nonzero_exit_status() {
        let mut command = Command::new("/bin/sh");

        command.args(["-c", "exit 7"]);

        let output =
            execute_captured(&mut command, "test subprocess", Duration::from_secs(5)).unwrap();

        assert_eq!(output.status.code(), Some(7),);
    }

    #[test]
    fn terminate_timed_out_subprocess() {
        let mut command = Command::new("/bin/sh");

        command.args(["-c", "sleep 5"]);

        let result = execute_captured(&mut command, "test subprocess", Duration::from_millis(100));

        match result {
            Err(AppError::Application(message)) => {
                assert!(message.contains("timed out"));
            }

            other => {
                panic!("Expected timeout, received {other:?}");
            }
        }
    }

    #[test]
    fn reject_excessive_output() {
        let mut file = create_capture_file("test").unwrap();

        file.write_all(b"123456789").unwrap();

        let result = read_capture(&file, 4, "stdout");

        assert!(result.is_err());
    }

    #[test]
    fn preserve_non_utf8_arguments() {
        use std::os::unix::ffi::OsStringExt;

        let value = OsString::from_vec(vec![b'f', b'i', b'l', b'e', 0xff]);

        let args = collect_arguments([value.clone()]);

        assert_eq!(args[0], value);
    }
}
