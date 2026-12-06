use std::error::Error;
use std::fmt;
use std::io;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug)]
pub enum AppError {
    Io(io::Error),

    InvalidPath(PathBuf),

    NotRepository(PathBuf),

    GitNotFound,

    GitCommandFailed {
        command: String,
        code: Option<i32>,
        stderr: String,
    },

    InvalidGitOutput(String),

    Application(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => {
                write!(f, "I/O error: {error}")
            }

            Self::InvalidPath(path) => {
                write!(f, "Invalid directory: {}", path.display())
            }

            Self::NotRepository(path) => {
                write!(f, "Not a Git repository: {}", path.display())
            }

            Self::GitNotFound => {
                write!(f, "Git is not installed or unavailable in PATH.")
            }

            Self::GitCommandFailed {
                command,
                code,
                stderr,
            } => {
                let status = match code {
                    Some(code) => code.to_string(),
                    None => String::from("terminated"),
                };

                write!(f, "Git command failed: {command} (status: {status})")?;

                if !stderr.trim().is_empty() {
                    write!(f, "\n{}", stderr.trim())?;
                }

                Ok(())
            }

            Self::InvalidGitOutput(message) => {
                write!(f, "Invalid Git output: {message}")
            }

            Self::Application(message) => {
                write!(f, "{message}")
            }
        }
    }
}

impl Error for AppError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for AppError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_error_conversion() {
        let error = io::Error::other("Permission denied");
        let app_error = AppError::from(error);

        assert!(matches!(app_error, AppError::Io(_)));
        assert!(app_error.source().is_some());
    }

    #[test]
    fn invalid_path_message() {
        let error = AppError::InvalidPath(PathBuf::from("/invalid/path"));

        assert_eq!(error.to_string(), "Invalid directory: /invalid/path");
    }

    #[test]
    fn not_repository_message() {
        let error = AppError::NotRepository(PathBuf::from("/tmp/project"));

        assert_eq!(error.to_string(), "Not a Git repository: /tmp/project");
    }

    #[test]
    fn git_not_found_message() {
        let error = AppError::GitNotFound;

        assert_eq!(
            error.to_string(),
            "Git is not installed or unavailable in PATH."
        );
    }

    #[test]
    fn git_command_failure_message() {
        let error = AppError::GitCommandFailed {
            command: String::from("git push"),
            code: Some(1),
            stderr: String::from("Permission denied"),
        };

        let message = error.to_string();

        assert!(message.contains("git push"));
        assert!(message.contains("status: 1"));
        assert!(message.contains("Permission denied"));
    }

    #[test]
    fn application_error_message() {
        let error = AppError::Application(String::from("Unable to open window"));

        assert_eq!(error.to_string(), "Unable to open window");
    }
}
