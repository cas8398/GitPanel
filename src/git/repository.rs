use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use super::run;
use crate::error::{AppError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    root: PathBuf,
}

impl Repository {
    /// Discovers a Git repository from a directory or subdirectory.
    pub fn discover(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();

        let directory = fs::canonicalize(path).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
                AppError::InvalidPath(path.to_path_buf())
            }
            _ => AppError::Io(error),
        })?;

        if !directory.is_dir() {
            return Err(AppError::InvalidPath(directory));
        }

        let output =
            run(&directory, ["rev-parse", "--show-toplevel"]).map_err(|error| match error {
                AppError::GitCommandFailed { ref stderr, .. }
                    if stderr.contains("not a git repository")
                        || stderr.contains("this operation must be run in a work tree") =>
                {
                    AppError::NotRepository(directory.clone())
                }

                other => other,
            })?;

        let root = parse_root(output.stdout)?;

        Ok(Self { root })
    }

    /// Returns the absolute repository root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the repository directory name.
    pub fn name(&self) -> &OsStr {
        self.root
            .file_name()
            .unwrap_or_else(|| self.root.as_os_str())
    }
}

/// Parses the repository root without losing non-UTF-8 path bytes.
fn parse_root(mut output: Vec<u8>) -> Result<PathBuf> {
    if output.last() == Some(&b'\n') {
        output.pop();
    }

    if output.is_empty() || output.contains(&0) {
        return Err(AppError::InvalidGitOutput(
            "Invalid repository root.".into(),
        ));
    }

    let root = PathBuf::from(OsString::from_vec(output));

    if !root.is_absolute() {
        return Err(AppError::InvalidGitOutput(
            "Repository root is not an absolute path.".into(),
        ));
    }

    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_absolute_root() {
        let root = parse_root(b"/home/user/project\n".to_vec()).unwrap();

        assert_eq!(root, PathBuf::from("/home/user/project"));
    }

    #[test]
    fn parse_root_with_spaces() {
        let root = parse_root(b"/home/user/my project\n".to_vec()).unwrap();

        assert_eq!(root, PathBuf::from("/home/user/my project"));
    }

    #[test]
    fn reject_empty_root() {
        assert!(parse_root(Vec::new()).is_err());
    }

    #[test]
    fn reject_relative_root() {
        assert!(parse_root(b"project\n".to_vec()).is_err());
    }

    #[test]
    fn repository_name() {
        let repository = Repository {
            root: PathBuf::from("/home/user/gitpanel"),
        };

        assert_eq!(repository.name(), OsStr::new("gitpanel"));
    }

    #[test]
    fn repository_root() {
        let repository = Repository {
            root: PathBuf::from("/home/user/gitpanel"),
        };

        assert_eq!(repository.root(), Path::new("/home/user/gitpanel"));
    }
}
