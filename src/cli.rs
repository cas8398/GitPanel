use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use crate::error::{AppError, Result};

/// Standard application commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Open { path: PathBuf },

    Help,
    Version,
}

/// Extended application requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Standard(Command),
    Last,
    Recent,
}

/// Parses application requests, including
/// configuration-dependent commands.
pub fn parse_request<I, S>(args: I) -> Result<Request>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();

    match args.get(1).map(OsString::as_os_str) {
        Some(argument) if argument == OsStr::new("--last") => {
            if args.len() != 2 {
                return Err(argument_error(
                    "--last does not accept additional arguments.",
                ));
            }

            Ok(Request::Last)
        }

        Some(argument) if argument == OsStr::new("--recent") => {
            if args.len() != 2 {
                return Err(argument_error(
                    "--recent does not accept additional arguments.",
                ));
            }

            Ok(Request::Recent)
        }

        _ => parse(args).map(Request::Standard),
    }
}

/// Parses standard application commands.
///
/// The first argument is the executable name.
/// Repository paths are preserved as OS strings.
pub fn parse<I, S>(args: I) -> Result<Command>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut args = args.into_iter().map(Into::into);

    // Skip executable name.
    let _ = args.next();

    let Some(argument) = args.next() else {
        return Ok(Command::Open {
            path: PathBuf::from("."),
        });
    };

    // Stop option parsing after "--".
    if argument == OsStr::new("--") {
        let path = args
            .next()
            .ok_or_else(|| argument_error("Expected a repository path after '--'."))?;

        ensure_no_extra_arguments(&mut args)?;

        return open_path(path);
    }

    // Help.
    if argument == OsStr::new("--help") || argument == OsStr::new("-h") {
        ensure_no_extra_arguments(&mut args)?;

        return Ok(Command::Help);
    }

    // Version.
    if argument == OsStr::new("--version") || argument == OsStr::new("-V") {
        ensure_no_extra_arguments(&mut args)?;

        return Ok(Command::Version);
    }

    // Reject unsupported options.
    if argument.as_encoded_bytes().starts_with(b"-") {
        return Err(argument_error(format!(
            "Unknown option: {}",
            argument.to_string_lossy(),
        )));
    }

    ensure_no_extra_arguments(&mut args)?;

    open_path(argument)
}

/// Validates a repository path argument.
fn open_path(path: OsString) -> Result<Command> {
    if path.is_empty() {
        return Err(argument_error("Repository path cannot be empty."));
    }

    Ok(Command::Open {
        path: PathBuf::from(path),
    })
}

/// Rejects unexpected positional arguments.
fn ensure_no_extra_arguments<I>(args: &mut I) -> Result<()>
where
    I: Iterator<Item = OsString>,
{
    if let Some(argument) = args.next() {
        return Err(argument_error(format!(
            "Unexpected argument: {}",
            argument.to_string_lossy(),
        )));
    }

    Ok(())
}

/// Creates a command-line argument error.
fn argument_error(message: impl Into<String>) -> AppError {
    AppError::Application(message.into())
}

/// Returns the application version.
pub fn version() -> &'static str {
    concat!("gitpanel ", env!("CARGO_PKG_VERSION"))
}

/// Returns command-line usage information.
pub fn help() -> &'static str {
    concat!(
        "GitPanel — Native Git source control panel\n",
        "\n",
        "USAGE:\n",
        "    gitpanel [PATH]\n",
        "    gitpanel [OPTION]\n",
        "\n",
        "ARGUMENTS:\n",
        "    PATH          Git repository directory [default: .]\n",
        "\n",
        "OPTIONS:\n",
        "    --last        Open the last used repository\n",
        "    --recent      List recently opened repositories\n",
        "    -h, --help    Display help information\n",
        "    -V, --version Display application version\n",
        "    --            Stop option parsing\n",
        "\n",
        "EXAMPLES:\n",
        "    gitpanel\n",
        "    gitpanel .\n",
        "    gitpanel ~/Projects/my-repository\n",
        "    gitpanel --last\n",
        "    gitpanel --recent\n",
        "    gitpanel -- -repository\n",
        "\n",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn default_repository_path() {
        assert_eq!(
            parse(["gitpanel"]).unwrap(),
            Command::Open {
                path: PathBuf::from("."),
            },
        );
    }

    #[test]
    fn explicit_repository_path() {
        assert_eq!(
            parse(["gitpanel", "/tmp/project"]).unwrap(),
            Command::Open {
                path: PathBuf::from("/tmp/project"),
            },
        );
    }

    #[test]
    fn repository_path_with_spaces() {
        assert_eq!(
            parse(["gitpanel", "/tmp/my project"]).unwrap(),
            Command::Open {
                path: PathBuf::from("/tmp/my project"),
            },
        );
    }

    #[test]
    fn help_command() {
        assert_eq!(parse(["gitpanel", "--help"]).unwrap(), Command::Help,);

        assert_eq!(parse(["gitpanel", "-h"]).unwrap(), Command::Help,);
    }

    #[test]
    fn version_command() {
        assert_eq!(parse(["gitpanel", "--version"]).unwrap(), Command::Version,);

        assert_eq!(parse(["gitpanel", "-V"]).unwrap(), Command::Version,);
    }

    #[test]
    fn reject_unknown_option() {
        assert!(parse(["gitpanel", "--unknown"]).is_err());
    }

    #[test]
    fn reject_multiple_paths() {
        assert!(parse(["gitpanel", "one", "two"]).is_err());
    }

    #[test]
    fn preserve_non_utf8_path() {
        let path = OsString::from_vec(b"/tmp/project-\xff".to_vec());

        let command = parse([OsString::from("gitpanel"), path.clone()]).unwrap();

        assert_eq!(
            command,
            Command::Open {
                path: PathBuf::from(path),
            },
        );
    }

    #[test]
    fn last_repository_request() {
        assert_eq!(
            parse_request(["gitpanel", "--last"]).unwrap(),
            Request::Last,
        );
    }

    #[test]
    fn recent_repositories_request() {
        assert_eq!(
            parse_request(["gitpanel", "--recent"]).unwrap(),
            Request::Recent,
        );
    }

    #[test]
    fn standard_request() {
        assert_eq!(
            parse_request(["gitpanel", "."]).unwrap(),
            Request::Standard(Command::Open {
                path: PathBuf::from("."),
            }),
        );
    }

    #[test]
    fn reject_last_with_extra_arguments() {
        assert!(parse_request(["gitpanel", "--last", "project",]).is_err());
    }

    #[test]
    fn reject_recent_with_extra_arguments() {
        assert!(parse_request(["gitpanel", "--recent", "project",]).is_err());
    }

    #[test]
    fn accept_path_starting_with_dash() {
        assert_eq!(
            parse(["gitpanel", "--", "-project"]).unwrap(),
            Command::Open {
                path: PathBuf::from("-project"),
            },
        );
    }

    #[test]
    fn distinguish_option_from_literal_path() {
        assert_eq!(
            parse_request(["gitpanel", "--", "--last",]).unwrap(),
            Request::Standard(Command::Open {
                path: PathBuf::from("--last"),
            }),
        );
    }

    #[test]
    fn reject_missing_literal_path() {
        assert!(parse(["gitpanel", "--"]).is_err());
    }

    #[test]
    fn reject_empty_path() {
        assert!(parse(["gitpanel", ""]).is_err());
    }

    #[test]
    fn reject_help_with_extra_arguments() {
        assert!(parse(["gitpanel", "--help", "project"]).is_err());
    }
}
