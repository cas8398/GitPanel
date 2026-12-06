use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{AppError, Result};

const CONFIG_VERSION: u32 = 1;

const DEFAULT_WIDTH: i32 = 380;
const DEFAULT_HEIGHT: i32 = 640;

const MIN_WIDTH: i32 = 280;
const MIN_HEIGHT: i32 = 300;
const MAX_DIMENSION: i32 = 8192;

const MAX_RECENT_REPOSITORIES: usize = 10;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub window_width: i32,
    pub window_height: i32,

    pub auto_refresh: bool,
    pub raw_diff: bool,

    recent_repositories: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            window_width: DEFAULT_WIDTH,
            window_height: DEFAULT_HEIGHT,

            auto_refresh: true,
            raw_diff: false,

            recent_repositories: Vec::new(),
        }
    }
}

impl Config {
    /// Loads configuration from the XDG directory.
    ///
    /// Returns defaults when the file does not exist.
    pub fn load() -> Result<Self> {
        let path = config_path()?;

        match fs::read_to_string(path) {
            Ok(content) => Self::parse(&content),

            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),

            Err(error) => Err(AppError::Io(error)),
        }
    }

    /// Saves configuration using an atomic file replacement.
    pub fn save(&self) -> Result<()> {
        let path = config_path()?;
        let content = self.serialize()?;

        atomic_write(&path, content.as_bytes())
    }

    /// Updates and validates the preferred window dimensions.
    pub fn set_window_size(&mut self, width: i32, height: i32) {
        self.window_width = width.clamp(MIN_WIDTH, MAX_DIMENSION);

        self.window_height = height.clamp(MIN_HEIGHT, MAX_DIMENSION);
    }

    /// Returns recently opened repositories,
    /// ordered from newest to oldest.
    pub fn recent_repositories(&self) -> &[PathBuf] {
        &self.recent_repositories
    }

    /// Returns the last opened repository.
    pub fn last_repository(&self) -> Option<&Path> {
        self.recent_repositories.first().map(PathBuf::as_path)
    }

    /// Records a successfully opened repository.
    pub fn record_repository(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();

        validate_repository_path(path)?;

        // Remove duplicates.
        self.recent_repositories.retain(|existing| existing != path);

        // Most recently opened repository comes first.
        self.recent_repositories.insert(0, path.to_path_buf());

        self.recent_repositories.truncate(MAX_RECENT_REPOSITORIES);

        Ok(())
    }

    /// Clears recent repository history.
    pub fn clear_recent(&mut self) {
        self.recent_repositories.clear();
    }

    /// Parses the stored key-value configuration.
    fn parse(content: &str) -> Result<Self> {
        let mut config = Self::default();

        for (index, line) in content.lines().enumerate() {
            let line = line.trim();

            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }

            let (key, value) = line.split_once('=').ok_or_else(|| {
                config_error(format!("Invalid configuration at line {}", index + 1,))
            })?;

            let key = key.trim();
            let value = value.trim();

            match key {
                "version" => {
                    let version = value
                        .parse::<u32>()
                        .map_err(|_| config_error("Invalid configuration version."))?;

                    if version != CONFIG_VERSION {
                        return Err(config_error(format!(
                            "Unsupported configuration version: {version}"
                        )));
                    }
                }

                "window_width" => {
                    config.window_width = parse_dimension(value, MIN_WIDTH)?;
                }

                "window_height" => {
                    config.window_height = parse_dimension(value, MIN_HEIGHT)?;
                }

                "auto_refresh" => {
                    config.auto_refresh = parse_bool(value)?;
                }

                "raw_diff" => {
                    config.raw_diff = parse_bool(value)?;
                }

                "recent_repository" => {
                    let path = decode_path(value)?;

                    validate_repository_path(&path)?;

                    if config.recent_repositories.len() < MAX_RECENT_REPOSITORIES
                        && !config.recent_repositories.contains(&path)
                    {
                        config.recent_repositories.push(path);
                    }
                }

                // Ignore unknown keys for compatibility.
                _ => {}
            }
        }

        Ok(config)
    }

    /// Serializes configuration into a versioned format.
    fn serialize(&self) -> Result<String> {
        validate_dimension(self.window_width, MIN_WIDTH)?;

        validate_dimension(self.window_height, MIN_HEIGHT)?;

        let mut content = format!(
            "# GitPanel configuration\n\
             version={CONFIG_VERSION}\n\
             window_width={}\n\
             window_height={}\n\
             auto_refresh={}\n\
             raw_diff={}\n",
            self.window_width, self.window_height, self.auto_refresh, self.raw_diff,
        );

        content.push('\n');

        for path in &self.recent_repositories {
            validate_repository_path(path)?;

            content.push_str("recent_repository=");
            content.push_str(&encode_path(path));
            content.push('\n');
        }

        Ok(content)
    }
}

/// Resolves the configuration directory.
///
/// XDG_CONFIG_HOME must be an absolute path.
/// Otherwise, fall back to $HOME/.config.
fn config_path() -> Result<PathBuf> {
    if let Some(directory) = env::var_os("XDG_CONFIG_HOME") {
        let directory = PathBuf::from(directory);

        if directory.is_absolute() {
            return Ok(directory.join("gitpanel/config.ini"));
        }
    }

    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| config_error("Unable to locate the user configuration directory."))?;

    Ok(home.join(".config/gitpanel/config.ini"))
}

/// Writes to a temporary file in the same directory,
/// then atomically replaces the destination.
fn atomic_write(path: &Path, content: &[u8]) -> Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| config_error("Invalid configuration directory."))?;

    fs::create_dir_all(directory)?;

    for _ in 0..32 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);

        let temporary = directory.join(format!(".config-{}-{sequence}.tmp", std::process::id(),));

        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
        {
            Ok(file) => file,

            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }

            Err(error) => {
                return Err(AppError::Io(error));
            }
        };

        let result = file.write_all(content).and_then(|_| file.sync_all());

        drop(file);

        let result = result.and_then(|_| fs::rename(&temporary, path));

        if let Err(error) = result {
            let _ = fs::remove_file(&temporary);

            return Err(AppError::Io(error));
        }

        return Ok(());
    }

    Err(config_error(
        "Unable to create temporary configuration file.",
    ))
}

/// Parses a window dimension.
fn parse_dimension(value: &str, minimum: i32) -> Result<i32> {
    let dimension = value
        .parse::<i32>()
        .map_err(|_| config_error("Invalid window dimension."))?;

    validate_dimension(dimension, minimum)?;

    Ok(dimension)
}

fn validate_dimension(dimension: i32, minimum: i32) -> Result<()> {
    if !(minimum..=MAX_DIMENSION).contains(&dimension) {
        return Err(config_error(format!(
            "Window dimension is out of range: {dimension}"
        )));
    }

    Ok(())
}

fn parse_bool(value: &str) -> Result<bool> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),

        _ => Err(config_error(format!("Invalid boolean value: {value}"))),
    }
}

/// Validates an absolute repository path.
fn validate_repository_path(path: &Path) -> Result<()> {
    if !path.is_absolute() || path.as_os_str().as_bytes().contains(&0) {
        return Err(config_error(format!(
            "Invalid repository path: {}",
            path.display(),
        )));
    }

    Ok(())
}

/// Encodes filesystem bytes without losing
/// non-UTF-8 characters or special characters.
fn encode_path(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";

    let bytes = path.as_os_str().as_bytes();

    let mut encoded = String::with_capacity(bytes.len() * 2);

    for &byte in bytes {
        encoded.push(char::from(HEX[(byte >> 4) as usize]));

        encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
    }

    encoded
}

/// Decodes a previously stored filesystem path.
fn decode_path(value: &str) -> Result<PathBuf> {
    let bytes = value.as_bytes();

    if !bytes.len().is_multiple_of(2) {
        return Err(config_error("Invalid encoded repository path."));
    }

    let mut decoded = Vec::with_capacity(bytes.len() / 2);

    for pair in bytes.chunks_exact(2) {
        let high = char::from(pair[0])
            .to_digit(16)
            .ok_or_else(|| config_error("Invalid encoded repository path."))?;

        let low = char::from(pair[1])
            .to_digit(16)
            .ok_or_else(|| config_error("Invalid encoded repository path."))?;

        decoded.push(((high << 4) | low) as u8);
    }

    Ok(PathBuf::from(OsString::from_vec(decoded)))
}

fn config_error(message: impl Into<String>) -> AppError {
    AppError::Application(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_configuration() {
        let config = Config::default();

        assert_eq!(config.window_width, 380);
        assert_eq!(config.window_height, 640);
        assert!(config.auto_refresh);
        assert!(!config.raw_diff);
        assert!(config.last_repository().is_none());
    }

    #[test]
    fn configuration_roundtrip() {
        let mut config = Config::default();

        config.set_window_size(480, 800);
        config.auto_refresh = false;
        config.raw_diff = true;

        config.record_repository("/tmp/project").unwrap();

        let content = config.serialize().unwrap();
        let restored = Config::parse(&content).unwrap();

        assert_eq!(config, restored);
    }

    #[test]
    fn recent_repository_order() {
        let mut config = Config::default();

        config.record_repository("/tmp/project-a").unwrap();

        config.record_repository("/tmp/project-b").unwrap();

        config.record_repository("/tmp/project-a").unwrap();

        assert_eq!(config.last_repository(), Some(Path::new("/tmp/project-a")),);

        assert_eq!(config.recent_repositories().len(), 2,);
    }

    #[test]
    fn limit_recent_repositories() {
        let mut config = Config::default();

        for index in 0..20 {
            config
                .record_repository(format!("/tmp/project-{index}"))
                .unwrap();
        }

        assert_eq!(config.recent_repositories().len(), MAX_RECENT_REPOSITORIES,);

        assert_eq!(config.last_repository(), Some(Path::new("/tmp/project-19")),);
    }

    #[test]
    fn preserve_non_utf8_path() {
        let path = PathBuf::from(OsString::from_vec(b"/tmp/project-\xff".to_vec()));

        let encoded = encode_path(&path);
        let restored = decode_path(&encoded).unwrap();

        assert_eq!(path, restored);
    }

    #[test]
    fn reject_invalid_dimension() {
        assert!(Config::parse("window_width=-1").is_err());
    }

    #[test]
    fn reject_invalid_boolean() {
        assert!(Config::parse("auto_refresh=yes").is_err());
    }

    #[test]
    fn reject_relative_repository_path() {
        let mut config = Config::default();

        assert!(config.record_repository("project").is_err());
    }

    #[test]
    fn ignore_unknown_configuration_keys() {
        let config = Config::parse("version=1\nfuture_option=true\n").unwrap();

        assert_eq!(config, Config::default());
    }
}
