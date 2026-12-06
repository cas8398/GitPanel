use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use super::{repository::Repository, run};
use crate::error::{AppError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Tracked,
    RenamedOrCopied,
    Untracked,
    Unmerged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: PathBuf,
    pub original_path: Option<PathBuf>,
    pub kind: ChangeKind,
    pub index_status: char,
    pub worktree_status: char,
}

impl FileChange {
    pub fn is_staged(&self) -> bool {
        matches!(self.kind, ChangeKind::Tracked | ChangeKind::RenamedOrCopied)
            && self.index_status != '.'
    }

    pub fn is_unstaged(&self) -> bool {
        match self.kind {
            ChangeKind::Untracked => true,
            ChangeKind::Unmerged => false,
            _ => self.worktree_status != '.',
        }
    }

    pub fn is_conflicted(&self) -> bool {
        self.kind == ChangeKind::Unmerged
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepositoryStatus {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub head: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    pub detached: bool,
    pub initial: bool,
    pub changes: Vec<FileChange>,
}

impl RepositoryStatus {
    /// Reads the current repository status.
    pub fn read(repository: &Repository) -> Result<Self> {
        let output = run(
            repository.root(),
            [
                "--no-optional-locks",
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--ahead-behind",
                "--untracked-files=all",
            ],
        )?;

        Self::parse(&output.stdout)
    }

    pub fn is_clean(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn staged_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| change.is_staged())
            .count()
    }

    pub fn unstaged_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| change.is_unstaged())
            .count()
    }

    pub fn conflict_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| change.is_conflicted())
            .count()
    }

    /// Parses Git porcelain v2 NUL-delimited output.
    fn parse(output: &[u8]) -> Result<Self> {
        let mut status = Self::default();

        if !output.is_empty() && output.last() != Some(&0) {
            return Err(invalid_output("Missing NUL record terminator."));
        }

        let mut records = output.split(|byte| *byte == 0).peekable();

        while let Some(record) = records.next() {
            if record.is_empty() && records.peek().is_none() {
                break;
            }

            match record.first() {
                Some(b'#') => {
                    status.parse_header(record)?;
                }

                Some(b'1') => {
                    let change = parse_tracked(record, 9, ChangeKind::Tracked, None)?;

                    status.changes.push(change);
                }

                Some(b'2') => {
                    let original = records
                        .next()
                        .ok_or_else(|| invalid_output("Missing original path."))?;

                    let original_path = parse_path(original)?;

                    let change = parse_tracked(
                        record,
                        10,
                        ChangeKind::RenamedOrCopied,
                        Some(original_path),
                    )?;

                    status.changes.push(change);
                }

                Some(b'u') => {
                    let change = parse_tracked(record, 11, ChangeKind::Unmerged, None)?;

                    status.changes.push(change);
                }

                Some(b'?') => {
                    let path = record
                        .strip_prefix(b"? ")
                        .ok_or_else(|| invalid_output("Invalid untracked entry."))?;

                    status.changes.push(FileChange {
                        path: parse_path(path)?,
                        original_path: None,
                        kind: ChangeKind::Untracked,
                        index_status: '?',
                        worktree_status: '?',
                    });
                }

                // Ignored files are not shown in the workspace.
                Some(b'!') => {}

                _ => {
                    return Err(invalid_output("Unknown status record."));
                }
            }
        }

        Ok(status)
    }

    fn parse_header(&mut self, record: &[u8]) -> Result<()> {
        if let Some(value) = record.strip_prefix(b"# branch.oid ") {
            if value == b"(initial)" {
                self.initial = true;
                self.head = None;
            } else {
                self.head = Some(String::from_utf8_lossy(value).into_owned());
            }
        } else if let Some(value) = record.strip_prefix(b"# branch.head ") {
            if value == b"(detached)" {
                self.detached = true;
                self.branch = None;
            } else {
                self.branch = Some(String::from_utf8_lossy(value).into_owned());
            }
        } else if let Some(value) = record.strip_prefix(b"# branch.upstream ") {
            self.upstream = Some(String::from_utf8_lossy(value).into_owned());
        } else if let Some(value) = record.strip_prefix(b"# branch.ab ") {
            let text = String::from_utf8_lossy(value);
            let mut parts = text.split_whitespace();

            self.ahead = parse_count(parts.next(), '+')?;
            self.behind = parse_count(parts.next(), '-')?;

            if parts.next().is_some() {
                return Err(invalid_output("Invalid branch tracking information."));
            }
        }

        // Unknown headers are ignored for forward compatibility.
        Ok(())
    }
}

fn parse_tracked(
    record: &[u8],
    field_count: usize,
    kind: ChangeKind,
    original_path: Option<PathBuf>,
) -> Result<FileChange> {
    let fields: Vec<&[u8]> = record.splitn(field_count, |byte| *byte == b' ').collect();

    if fields.len() != field_count || fields[1].len() != 2 {
        return Err(invalid_output("Invalid tracked file entry."));
    }

    let xy = fields[1];

    if !xy
        .iter()
        .all(|byte| matches!(*byte, b'.' | b'M' | b'T' | b'A' | b'D' | b'R' | b'C' | b'U'))
    {
        return Err(invalid_output("Invalid file status code."));
    }

    Ok(FileChange {
        path: parse_path(fields[field_count - 1])?,
        original_path,
        kind,
        index_status: char::from(xy[0]),
        worktree_status: char::from(xy[1]),
    })
}

fn parse_path(bytes: &[u8]) -> Result<PathBuf> {
    if bytes.is_empty() {
        return Err(invalid_output("Empty file path."));
    }

    let path = PathBuf::from(OsString::from_vec(bytes.to_vec()));

    if path.is_absolute() {
        return Err(invalid_output("Expected a relative file path."));
    }

    Ok(path)
}

fn parse_count(value: Option<&str>, prefix: char) -> Result<Option<u64>> {
    let value = value
        .and_then(|value| value.strip_prefix(prefix))
        .ok_or_else(|| invalid_output("Invalid branch tracking count."))?;

    if value == "?" {
        return Ok(None);
    }

    value
        .parse::<u64>()
        .map(Some)
        .map_err(|_| invalid_output("Invalid branch tracking count."))
}

fn invalid_output(message: &str) -> AppError {
    AppError::InvalidGitOutput(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_repository() {
        let status = RepositoryStatus::parse(b"# branch.head main\0").unwrap();

        assert_eq!(status.branch.as_deref(), Some("main"));
        assert!(status.is_clean());
    }

    #[test]
    fn branch_tracking() {
        let status = RepositoryStatus::parse(
            b"# branch.head main\0\
              # branch.upstream origin/main\0\
              # branch.ab +2 -3\0",
        )
        .unwrap();

        assert_eq!(status.ahead, Some(2));
        assert_eq!(status.behind, Some(3));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
    }

    #[test]
    fn modified_file() {
        let status =
            RepositoryStatus::parse(b"1 .M N... 100644 100644 100644 abc def README.md\0").unwrap();

        assert_eq!(status.unstaged_count(), 1);
        assert_eq!(status.staged_count(), 0);
    }

    #[test]
    fn staged_file() {
        let status =
            RepositoryStatus::parse(b"1 A. N... 000000 100644 100644 abc def new.md\0").unwrap();

        assert_eq!(status.staged_count(), 1);
        assert_eq!(status.unstaged_count(), 0);
    }

    #[test]
    fn staged_and_unstaged_file() {
        let status =
            RepositoryStatus::parse(b"1 MM N... 100644 100644 100644 abc def README.md\0").unwrap();

        assert_eq!(status.staged_count(), 1);
        assert_eq!(status.unstaged_count(), 1);
    }

    #[test]
    fn untracked_file_with_spaces() {
        let status = RepositoryStatus::parse(b"? docs/new document.md\0").unwrap();

        assert_eq!(status.unstaged_count(), 1);
        assert_eq!(
            status.changes[0].path,
            PathBuf::from("docs/new document.md")
        );
    }

    #[test]
    fn renamed_file() {
        let status = RepositoryStatus::parse(
            b"2 R. N... 100644 100644 100644 abc def R100 new.md\0old.md\0",
        )
        .unwrap();

        let change = &status.changes[0];

        assert_eq!(change.kind, ChangeKind::RenamedOrCopied);
        assert_eq!(change.path, PathBuf::from("new.md"));
        assert_eq!(change.original_path, Some(PathBuf::from("old.md")));
    }

    #[test]
    fn unmerged_file() {
        let status = RepositoryStatus::parse(
            b"u UU N... 100644 100644 100644 100644 abc def ghi conflict.md\0",
        )
        .unwrap();

        assert_eq!(status.conflict_count(), 1);
        assert!(!status.is_clean());
    }

    #[test]
    fn detached_head() {
        let status = RepositoryStatus::parse(b"# branch.head (detached)\0").unwrap();

        assert!(status.detached);
        assert!(status.branch.is_none());
    }

    #[test]
    fn initial_repository() {
        let status =
            RepositoryStatus::parse(b"# branch.oid (initial)\0# branch.head main\0").unwrap();

        assert!(status.initial);
        assert!(status.head.is_none());
    }

    #[test]
    fn reject_invalid_output() {
        assert!(RepositoryStatus::parse(b"1 invalid\0").is_err());
    }

    #[test]
    fn preserve_non_utf8_path() {
        let status = RepositoryStatus::parse(b"? file-\xff.md\0").unwrap();

        assert_eq!(
            status.changes[0].path,
            PathBuf::from(OsString::from_vec(b"file-\xff.md".to_vec()))
        );
    }
}
