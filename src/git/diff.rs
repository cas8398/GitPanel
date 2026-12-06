use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path};
use std::process::Output;

use crate::error::{AppError, Result};

use super::repository::Repository;
use super::status::{ChangeKind, FileChange};
use super::{run, run_output};

const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;

/// Determines which repository changes
/// should be displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffMode {
    Staged,
    Unstaged,
    Conflict,
}

/// Contains a bounded Git diff snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub text: String,
    pub truncated: bool,
}

impl FileDiff {
    /// Reads a file diff from the repository.
    ///
    /// All Git subprocesses use the shared
    /// execution layer with timeout protection.
    pub fn read(repository: &Repository, change: &FileChange, mode: DiffMode) -> Result<Self> {
        validate_path(&change.path)?;

        if let Some(original) = change.original_path.as_ref() {
            validate_path(original)?;
        }

        if matches!(&change.kind, ChangeKind::Untracked,) {
            if mode != DiffMode::Unstaged {
                return Err(AppError::Application(
                    "Untracked files only support \
                     working tree diffs."
                        .into(),
                ));
            }

            return read_untracked_diff(repository, &change.path);
        }

        read_tracked_diff(repository, change, mode)
    }

    /// Converts raw Git output into bounded
    /// UTF-8 text suitable for the GTK viewer.
    fn from_bytes(bytes: &[u8]) -> Self {
        let truncated = bytes.len() > MAX_DIFF_BYTES;

        let length = bytes.len().min(MAX_DIFF_BYTES);

        let text = String::from_utf8_lossy(&bytes[..length]);

        // GTK text widgets cannot reliably
        // represent embedded NUL characters.
        let text = if text.contains('\0') {
            text.replace('\0', "\u{FFFD}")
        } else {
            text.into_owned()
        };

        Self { text, truncated }
    }
}

/// Creates common arguments for all Git diffs.
///
/// Disable external diff programs, pagers,
/// text conversion, and terminal colors.
///
/// Literal pathspecs prevent filenames from
/// being interpreted as Git pathspec patterns.
fn diff_arguments() -> Vec<OsString> {
    [
        "--no-pager",
        "--literal-pathspecs",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-relative",
        "--submodule=short",
    ]
    .into_iter()
    .map(OsString::from)
    .collect()
}

/// Reads staged, unstaged, or conflicted
/// tracked-file differences.
fn read_tracked_diff(
    repository: &Repository,
    change: &FileChange,
    mode: DiffMode,
) -> Result<FileDiff> {
    let mut args = diff_arguments();

    match mode {
        DiffMode::Staged => {
            args.push(OsString::from("--cached"));
        }

        DiffMode::Unstaged => {}

        DiffMode::Conflict => {
            args.push(OsString::from("--cc"));
        }
    }

    // Explicitly separate options from filenames.
    args.push(OsString::from("--"));

    append_change_paths(&mut args, change);

    let output = run(repository.root(), args)?;

    Ok(FileDiff::from_bytes(&output.stdout))
}

/// Reads an untracked file by comparing it
/// against the empty Unix device.
///
/// git diff --no-index returns exit code 1
/// when differences exist.
fn read_untracked_diff(repository: &Repository, path: &Path) -> Result<FileDiff> {
    let absolute_path = repository.root().join(path);

    // Do not follow symbolic links when
    // inspecting the selected file.
    let metadata = fs::symlink_metadata(&absolute_path)?;

    let file_type = metadata.file_type();

    // Reject directories and special files.
    if !file_type.is_file() && !file_type.is_symlink() {
        return Err(AppError::Application(
            "Only regular files and symbolic \
             links support untracked file diffs."
                .into(),
        ));
    }

    let mut args = diff_arguments();

    args.push(OsString::from("--no-index"));
    args.push(OsString::from("--"));
    args.push(OsString::from("/dev/null"));

    args.push(path.as_os_str().to_os_string());

    let output = run_output(repository.root(), args)?;

    parse_untracked_output(output)
}

/// Interprets the special exit semantics
/// of git diff --no-index.
fn parse_untracked_output(output: Output) -> Result<FileDiff> {
    match output.status.code() {
        Some(0) => Ok(FileDiff::from_bytes(&output.stdout)),

        // Exit code 1 with actual diff output
        // represents a successful comparison.
        Some(1) if !output.stdout.is_empty() => Ok(FileDiff::from_bytes(&output.stdout)),

        _ => {
            let stderr = String::from_utf8_lossy(&output.stderr);

            let message = stderr.trim();

            let message = if message.is_empty() {
                String::from("Git did not produce a valid diff.")
            } else {
                message.to_owned()
            };

            Err(AppError::GitCommandFailed {
                command: String::from("git diff --no-index"),
                code: output.status.code(),
                stderr: message,
            })
        }
    }
}

/// Appends repository-relative file paths.
///
/// Renames and copies include the original path
/// when available.
fn append_change_paths(args: &mut Vec<OsString>, change: &FileChange) {
    if let Some(original) = change.original_path.as_ref()
        && original != &change.path
    {
        args.push(original.as_os_str().to_os_string());
    }

    args.push(change.path.as_os_str().to_os_string());
}

/// Validates a repository-relative path.
///
/// Reject absolute paths, parent traversal,
/// empty paths, and embedded NUL characters.
fn validate_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.as_os_str().as_encoded_bytes().contains(&0)
    {
        return Err(AppError::InvalidPath(path.to_path_buf()));
    }

    if !path
        .components()
        .all(|component| matches!(component, Component::Normal(_),))
    {
        return Err(AppError::InvalidPath(path.to_path_buf()));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    /// Constructs a simulated Git subprocess
    /// result without invoking external commands.
    fn output(code: i32, stdout: &[u8], stderr: &[u8]) -> Output {
        Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: stdout.to_vec(),
            stderr: stderr.to_vec(),
        }
    }

    #[test]
    fn empty_diff() {
        let diff = FileDiff::from_bytes(b"");

        assert!(diff.text.is_empty());
        assert!(!diff.truncated);
    }

    #[test]
    fn normal_diff() {
        let diff = FileDiff::from_bytes(b"-old\n+new\n");

        assert_eq!(diff.text, "-old\n+new\n",);

        assert!(!diff.truncated);
    }

    #[test]
    fn truncate_large_diff() {
        let bytes = vec![b'a'; MAX_DIFF_BYTES + 100];

        let diff = FileDiff::from_bytes(&bytes);

        assert!(diff.truncated);

        assert_eq!(diff.text.len(), MAX_DIFF_BYTES,);
    }

    #[test]
    fn exact_diff_size_limit() {
        let bytes = vec![b'a'; MAX_DIFF_BYTES];

        let diff = FileDiff::from_bytes(&bytes);

        assert!(!diff.truncated);
    }

    #[test]
    fn decode_invalid_utf8() {
        let diff = FileDiff::from_bytes(&[b'a', 0xff, b'b']);

        assert_eq!(diff.text, "a\u{FFFD}b",);
    }

    #[test]
    fn replace_embedded_nul() {
        let diff = FileDiff::from_bytes(b"a\0b");

        assert_eq!(diff.text, "a\u{FFFD}b",);
    }

    #[test]
    fn untracked_diff_exit_zero() {
        let result = parse_untracked_output(output(0, b"", b"")).unwrap();

        assert!(result.text.is_empty());
    }

    #[test]
    fn untracked_diff_exit_one_with_output() {
        let result = parse_untracked_output(output(1, b"+new file content\n", b"")).unwrap();

        assert_eq!(result.text, "+new file content\n",);
    }

    #[test]
    fn untracked_diff_exit_one_without_output() {
        let result = parse_untracked_output(output(1, b"", b"error: Could not access file"));

        assert!(result.is_err());
    }

    #[test]
    fn untracked_diff_fatal_exit() {
        let result = parse_untracked_output(output(128, b"", b"fatal: Git error"));

        assert!(result.is_err());
    }

    #[test]
    fn validate_normal_paths() {
        for path in [
            "README.md",
            "src/main.rs",
            ".gitignore",
            "file with spaces.txt",
            "-filename",
            "file[1].txt",
        ] {
            assert!(validate_path(Path::new(path)).is_ok());
        }
    }

    #[test]
    fn reject_invalid_paths() {
        for path in [
            "",
            ".",
            "..",
            "../outside.txt",
            "src/../../outside.txt",
            "/etc/passwd",
            "invalid\0filename",
        ] {
            assert!(validate_path(Path::new(path)).is_err());
        }
    }

    #[test]
    fn preserve_non_utf8_path() {
        let filename = OsString::from_vec(vec![b'f', b'i', b'l', b'e', 0xff]);

        let path = Path::new(&filename);

        assert!(validate_path(path).is_ok());
    }

    #[test]
    fn disable_external_diff_execution() {
        let args = diff_arguments();

        for required in [
            "--no-pager",
            "--literal-pathspecs",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
        ] {
            assert!(args.contains(&OsString::from(required)));
        }
    }

    #[test]
    fn include_original_rename_path() {
        let change = FileChange {
            path: "new.txt".into(),
            original_path: Some("old.txt".into()),
            kind: ChangeKind::RenamedOrCopied,
            index_status: 'R',
            worktree_status: '.',
        };

        let mut args = Vec::new();

        append_change_paths(&mut args, &change);

        assert_eq!(
            args,
            vec![OsString::from("old.txt"), OsString::from("new.txt"),],
        );
    }
}
