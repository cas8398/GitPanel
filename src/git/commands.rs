use std::ffi::OsStr;
use std::path::{Component, Path};

use super::repository::Repository;
use super::run;
use super::status::{FileChange, RepositoryStatus};

use crate::error::{AppError, Result};

/// Stages an individual file.
pub fn stage_file(repository: &Repository, change: &FileChange) -> Result<()> {
    if !change.is_unstaged() {
        return Err(AppError::Application(
            "File has no unstaged changes.".into(),
        ));
    }

    let mut args = vec![
        OsStr::new("--literal-pathspecs"),
        OsStr::new("add"),
        OsStr::new("-A"),
        OsStr::new("--"),
    ];

    args.extend(change_paths(change, change.worktree_status)?);

    run(repository.root(), args)?;

    Ok(())
}

/// Unstages an individual file without modifying
/// its working tree contents.
pub fn unstage_file(repository: &Repository, change: &FileChange) -> Result<()> {
    if !change.is_staged() {
        return Err(AppError::Application("File has no staged changes.".into()));
    }

    let mut args = vec![
        OsStr::new("--literal-pathspecs"),
        OsStr::new("reset"),
        OsStr::new("-q"),
        OsStr::new("--"),
    ];

    args.extend(change_paths(change, change.index_status)?);

    run(repository.root(), args)?;

    Ok(())
}

/// Stages all tracked and untracked changes.
pub fn stage_all(repository: &Repository) -> Result<()> {
    ensure_no_conflicts(repository)?;

    run(repository.root(), ["add", "-A"])?;

    Ok(())
}

/// Unstages all files without modifying
/// working tree contents.
pub fn unstage_all(repository: &Repository) -> Result<()> {
    ensure_no_conflicts(repository)?;

    run(
        repository.root(),
        ["--literal-pathspecs", "reset", "-q", "--", "."],
    )?;

    Ok(())
}

/// Creates a commit from staged changes.
pub fn commit(repository: &Repository, message: &str) -> Result<()> {
    validate_commit_message(message)?;

    let status = RepositoryStatus::read(repository)?;

    if status.conflict_count() > 0 {
        return Err(AppError::Application(
            "Resolve merge conflicts before committing.".into(),
        ));
    }

    if status.staged_count() == 0 {
        return Err(AppError::Application("No staged changes to commit.".into()));
    }

    run(repository.root(), ["commit", "-m", message])?;

    Ok(())
}

/// Fetches changes from the configured remote.
pub fn fetch(repository: &Repository) -> Result<()> {
    run(repository.root(), ["fetch"])?;

    Ok(())
}

/// Pulls changes using fast-forward only.
pub fn pull(repository: &Repository) -> Result<()> {
    let status = RepositoryStatus::read(repository)?;

    if status.detached {
        return Err(AppError::Application(
            "Cannot pull while HEAD is detached.".into(),
        ));
    }

    if status.upstream.is_none() {
        return Err(AppError::Application(
            "No upstream branch configured.".into(),
        ));
    }

    if status.conflict_count() > 0 {
        return Err(AppError::Application(
            "Resolve merge conflicts before pulling.".into(),
        ));
    }

    run(repository.root(), ["pull", "--no-rebase", "--ff-only"])?;

    Ok(())
}

/// Pushes local commits using configured Git settings.
pub fn push(repository: &Repository) -> Result<()> {
    let status = RepositoryStatus::read(repository)?;

    if status.detached {
        return Err(AppError::Application(
            "Cannot push while HEAD is detached.".into(),
        ));
    }

    run(repository.root(), ["push"])?;

    Ok(())
}

/// Prevents bulk operations from accidentally
/// marking merge conflicts as resolved.
fn ensure_no_conflicts(repository: &Repository) -> Result<()> {
    let status = RepositoryStatus::read(repository)?;

    if status.conflict_count() > 0 {
        return Err(AppError::Application(
            "Resolve merge conflicts before performing bulk staging operations.".into(),
        ));
    }

    Ok(())
}

/// Collects paths for staging and unstaging.
fn change_paths(change: &FileChange, status: char) -> Result<Vec<&OsStr>> {
    validate_path(&change.path)?;

    let mut paths = vec![change.path.as_os_str()];

    if status == 'R' {
        let original = change
            .original_path
            .as_ref()
            .ok_or_else(|| AppError::InvalidGitOutput("Missing original rename path.".into()))?;

        validate_path(original)?;

        if original != &change.path {
            paths.push(original.as_os_str());
        }
    }

    Ok(paths)
}

/// Ensures paths are repository-relative.
fn validate_path(path: &Path) -> Result<()> {
    let valid = !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)));

    if !valid {
        return Err(AppError::Application(format!(
            "Invalid repository-relative path: {}",
            path.display(),
        )));
    }

    Ok(())
}

/// Validates a commit message.
fn validate_commit_message(message: &str) -> Result<()> {
    if message.trim().is_empty() {
        return Err(AppError::Application(
            "Commit message cannot be empty.".into(),
        ));
    }

    if message.contains('\0') {
        return Err(AppError::Application(
            "Commit message contains an invalid character.".into(),
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::git::status::ChangeKind;

    fn tracked_change(path: &str) -> FileChange {
        FileChange {
            path: PathBuf::from(path),
            original_path: None,
            kind: ChangeKind::Tracked,
            index_status: '.',
            worktree_status: 'M',
        }
    }

    #[test]
    fn accept_relative_path() {
        assert!(validate_path(Path::new("docs/README.md")).is_ok());
    }

    #[test]
    fn accept_path_with_spaces() {
        assert!(validate_path(Path::new("my document.md")).is_ok());
    }

    #[test]
    fn reject_absolute_path() {
        assert!(validate_path(Path::new("/tmp/README.md")).is_err());
    }

    #[test]
    fn reject_parent_directory() {
        assert!(validate_path(Path::new("../README.md")).is_err());
    }

    #[test]
    fn reject_empty_path() {
        assert!(validate_path(Path::new("")).is_err());
    }

    #[test]
    fn collect_single_file_path() {
        let change = tracked_change("README.md");

        let paths = change_paths(&change, 'M').unwrap();

        assert_eq!(paths, vec![OsStr::new("README.md")]);
    }

    #[test]
    fn collect_renamed_file_paths() {
        let change = FileChange {
            path: PathBuf::from("new.md"),
            original_path: Some(PathBuf::from("old.md")),
            kind: ChangeKind::RenamedOrCopied,
            index_status: 'R',
            worktree_status: '.',
        };

        let paths = change_paths(&change, 'R').unwrap();

        assert_eq!(paths, vec![OsStr::new("new.md"), OsStr::new("old.md"),]);
    }

    #[test]
    fn reject_rename_without_original_path() {
        let change = tracked_change("new.md");

        assert!(change_paths(&change, 'R').is_err());
    }

    #[test]
    fn preserve_literal_pathspec() {
        let change = tracked_change("docs/file[1].md");

        let paths = change_paths(&change, 'M').unwrap();

        assert_eq!(paths, vec![OsStr::new("docs/file[1].md")]);
    }

    #[test]
    fn accept_commit_message() {
        assert!(validate_commit_message("feat: add diff viewer").is_ok());
    }

    #[test]
    fn accept_multiline_commit_message() {
        assert!(
            validate_commit_message("feat: add diff viewer\n\nSupport staged changes.").is_ok()
        );
    }

    #[test]
    fn reject_empty_commit_message() {
        assert!(validate_commit_message("").is_err());
    }

    #[test]
    fn reject_whitespace_commit_message() {
        assert!(validate_commit_message("   \n\t").is_err());
    }

    #[test]
    fn reject_null_character() {
        assert!(validate_commit_message("invalid\0message").is_err());
    }
}
