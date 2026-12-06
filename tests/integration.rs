use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use gitpanel::git::commands;
use gitpanel::git::diff::{DiffMode, FileDiff};
use gitpanel::git::repository::Repository;
use gitpanel::git::status::{ChangeKind, FileChange, RepositoryStatus};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Owns an isolated temporary test directory.
///
/// Automatically removes test repositories
/// when the test finishes or panics.
struct TempDirectory {
    path: PathBuf,
}

impl TempDirectory {
    fn new() -> Self {
        let base = std::env::temp_dir();

        for _ in 0..128 {
            let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);

            let path = base.join(format!(
                "gitpanel-integration-{}-{sequence}",
                std::process::id(),
            ));

            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self { path },

                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(error) => {
                    panic!(
                        "Unable to create test directory: \
                         {error}"
                    );
                }
            }
        }

        panic!("Unable to allocate test directory");
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.path) {
            eprintln!(
                "Unable to clean test directory {:?}: \
                 {error}",
                self.path,
            );
        }
    }
}

/// Owns a real temporary Git repository.
struct TestRepository {
    directory: TempDirectory,
    repository: Repository,
}

impl TestRepository {
    /// Creates an empty Git repository.
    fn new() -> Self {
        let directory = TempDirectory::new();

        let root = directory.join("repository");

        fs::create_dir(&root).unwrap();

        git(&root, &["init", "--initial-branch=main"]);

        configure_repository(&root, directory.path());

        let repository = Repository::discover(&root).unwrap();

        Self {
            directory,
            repository,
        }
    }

    /// Creates a repository containing
    /// an initial commit.
    fn initialized() -> Self {
        let fixture = Self::new();

        fixture.write("README.md", "# GitPanel Integration Test\n");

        commands::stage_all(&fixture.repository).unwrap();

        commands::commit(&fixture.repository, "Initial commit").unwrap();

        fixture
    }

    fn root(&self) -> &Path {
        self.repository.root()
    }

    fn write(&self, path: &str, content: &str) {
        write_file(self.root(), path, content);
    }

    fn status(&self) -> RepositoryStatus {
        RepositoryStatus::read(&self.repository).unwrap()
    }

    fn change(&self, path: &str) -> FileChange {
        find_change(&self.status(), path)
    }
}

/// Executes Git for fixture preparation and
/// independent verification of backend results.
fn git(directory: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(directory)
        .args(args)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("Unable to execute system Git");

    assert!(
        output.status.success(),
        "git {args:?} failed with {:?}\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr),
    );

    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Configures a repository without modifying
/// the user's global Git configuration.
fn configure_repository(root: &Path, fixture_directory: &Path) {
    let hooks = fixture_directory.join("empty-hooks");

    fs::create_dir_all(&hooks).unwrap();

    let hooks_path = hooks.to_str().expect("Expected UTF-8 temporary path");

    for (key, value) in [
        ("user.name", "GitPanel Integration Test"),
        ("user.email", "gitpanel-test@example.invalid"),
        ("commit.gpgsign", "false"),
        ("tag.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.hooksPath", hooks_path),
        ("diff.renames", "true"),
        ("status.renames", "true"),
        ("push.default", "simple"),
        ("protocol.file.allow", "always"),
    ] {
        git(root, &["config", "--local", key, value]);
    }
}

/// Writes a repository-relative file.
fn write_file(root: &Path, path: &str, content: &str) {
    let path = root.join(path);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }

    fs::write(path, content).unwrap();
}

/// Finds a file in a repository status snapshot.
fn find_change(status: &RepositoryStatus, path: &str) -> FileChange {
    status
        .changes
        .iter()
        .find(|change| change.path == Path::new(path))
        .cloned()
        .unwrap_or_else(|| panic!("Expected repository change: {path}"))
}

/// Runs the compiled GitPanel executable.
///
/// CLI tests deliberately avoid commands that
/// initialize GTK or require a graphical session.
fn gitpanel(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_gitpanel"))
        .args(args)
        .output()
        .expect("Unable to execute GitPanel")
}

// -------------------------------------------------
// Repository discovery
// -------------------------------------------------

#[test]
fn discover_repository_from_nested_directory() {
    let fixture = TestRepository::new();

    let nested = fixture.root().join("src/ui/components");

    fs::create_dir_all(&nested).unwrap();

    let discovered = Repository::discover(&nested).unwrap();

    assert_eq!(discovered.root(), fixture.root(),);
}

// -------------------------------------------------
// Initial repository status
// -------------------------------------------------

#[test]
fn detect_unborn_branch() {
    let fixture = TestRepository::new();

    let status = fixture.status();

    assert_eq!(status.branch.as_deref(), Some("main"),);

    assert!(status.initial);
    assert!(!status.detached);

    assert!(status.changes.is_empty());
    assert!(status.is_clean());
}

// -------------------------------------------------
// Untracked files and diff
// -------------------------------------------------

#[test]
fn detect_untracked_file_and_read_diff() {
    let fixture = TestRepository::initialized();

    fixture.write("notes.txt", "Hello from GitPanel\n");

    let status = fixture.status();

    let change = find_change(&status, "notes.txt");

    assert!(matches!(change.kind, ChangeKind::Untracked,));

    assert!(change.is_unstaged());
    assert!(!change.is_staged());

    let diff = FileDiff::read(&fixture.repository, &change, DiffMode::Unstaged).unwrap();

    assert!(diff.text.contains("+Hello from GitPanel"));

    assert!(!diff.truncated);
}

// -------------------------------------------------
// Single-file staging and unstaging
// -------------------------------------------------

#[test]
fn stage_and_unstage_file() {
    let fixture = TestRepository::initialized();

    fixture.write("README.md", "# Modified README\n");

    let change = fixture.change("README.md");

    assert!(change.is_unstaged());

    commands::stage_file(&fixture.repository, &change).unwrap();

    let staged = fixture.change("README.md");

    assert!(staged.is_staged());
    assert!(!staged.is_unstaged());

    commands::unstage_file(&fixture.repository, &staged).unwrap();

    let unstaged = fixture.change("README.md");

    assert!(!unstaged.is_staged());
    assert!(unstaged.is_unstaged());

    // Verify the working tree content is preserved.
    assert_eq!(
        fs::read_to_string(fixture.root().join("README.md")).unwrap(),
        "# Modified README\n",
    );
}

// -------------------------------------------------
// Commit lifecycle
// -------------------------------------------------

#[test]
fn create_commit_and_verify_clean_worktree() {
    let fixture = TestRepository::initialized();

    fixture.write("src/example.txt", "Example content\n");

    commands::stage_all(&fixture.repository).unwrap();

    commands::commit(&fixture.repository, "Add example file").unwrap();

    let status = fixture.status();

    assert!(status.is_clean());
    assert!(!status.initial);

    let message = git(fixture.root(), &["log", "-1", "--format=%s"]);

    assert_eq!(message, "Add example file",);

    let commit_count = git(fixture.root(), &["rev-list", "--count", "HEAD"]);

    assert_eq!(commit_count, "2");
}

// -------------------------------------------------
// Tracked file differences
// -------------------------------------------------

#[test]
fn read_staged_and_unstaged_diff() {
    let fixture = TestRepository::initialized();

    fixture.write("README.md", "# First modification\n");

    let change = fixture.change("README.md");

    let unstaged_diff = FileDiff::read(&fixture.repository, &change, DiffMode::Unstaged).unwrap();

    assert!(unstaged_diff.text.contains("+# First modification"));

    commands::stage_file(&fixture.repository, &change).unwrap();

    let staged_change = fixture.change("README.md");

    let staged_diff =
        FileDiff::read(&fixture.repository, &staged_change, DiffMode::Staged).unwrap();

    assert!(staged_diff.text.contains("+# First modification"));

    // Modify the file again after staging.
    fixture.write("README.md", "# Second modification\n");

    let mixed_change = fixture.change("README.md");

    assert!(mixed_change.is_staged());
    assert!(mixed_change.is_unstaged());

    let mixed_staged =
        FileDiff::read(&fixture.repository, &mixed_change, DiffMode::Staged).unwrap();

    let mixed_unstaged =
        FileDiff::read(&fixture.repository, &mixed_change, DiffMode::Unstaged).unwrap();

    assert!(mixed_staged.text.contains("+# First modification"));

    assert!(mixed_unstaged.text.contains("+# Second modification"));

    assert!(!mixed_staged.text.contains("Second modification"));
}

// -------------------------------------------------
// Rename and deletion detection
// -------------------------------------------------

#[test]
fn detect_rename_and_deletion() {
    let fixture = TestRepository::initialized();

    // Perform an actual Git rename.
    git(fixture.root(), &["mv", "README.md", "DOCUMENTATION.md"]);

    let renamed = fixture.change("DOCUMENTATION.md");

    assert!(matches!(renamed.kind, ChangeKind::RenamedOrCopied,));

    assert_eq!(
        renamed.original_path.as_deref(),
        Some(Path::new("README.md")),
    );

    assert!(renamed.is_staged());

    commands::commit(&fixture.repository, "Rename documentation").unwrap();

    assert!(fixture.status().is_clean());

    // Delete the tracked file.
    fs::remove_file(fixture.root().join("DOCUMENTATION.md")).unwrap();

    let deleted = fixture.change("DOCUMENTATION.md");

    assert_eq!(deleted.worktree_status, 'D',);

    assert!(deleted.is_unstaged());
}

// -------------------------------------------------
// Bulk staging and unstaging
// -------------------------------------------------

#[test]
fn stage_all_and_unstage_all() {
    let fixture = TestRepository::initialized();

    fixture.write("first.txt", "First file\n");

    fixture.write("second.txt", "Second file\n");

    let status = fixture.status();

    assert_eq!(status.unstaged_count(), 2);
    assert_eq!(status.staged_count(), 0);

    commands::stage_all(&fixture.repository).unwrap();

    let status = fixture.status();

    assert_eq!(status.staged_count(), 2);
    assert_eq!(status.unstaged_count(), 0);

    commands::unstage_all(&fixture.repository).unwrap();

    let status = fixture.status();

    assert_eq!(status.staged_count(), 0);
    assert_eq!(status.unstaged_count(), 2);

    assert!(fixture.root().join("first.txt").exists());

    assert!(fixture.root().join("second.txt").exists());
}

// -------------------------------------------------
// Local remote operations
// -------------------------------------------------

#[test]
fn push_fetch_and_pull_local_remote() {
    let fixture = TestRepository::initialized();

    let remote = fixture.directory.join("remote.git");

    let remote_path = remote.to_str().expect("Expected UTF-8 temporary path");

    // Create a local bare repository.
    git(
        fixture.directory.path(),
        &["init", "--bare", "--initial-branch=main", remote_path],
    );

    git(fixture.root(), &["remote", "add", "origin", remote_path]);

    // Establish the upstream relationship.
    git(
        fixture.root(),
        &["push", "--set-upstream", "origin", "main"],
    );

    // Create a local commit.
    fixture.write("local.txt", "Created locally\n");

    commands::stage_all(&fixture.repository).unwrap();

    commands::commit(&fixture.repository, "Add local file").unwrap();

    let status = fixture.status();

    assert_eq!(status.ahead, Some(1),);

    // Test GitPanel's push operation.
    commands::push(&fixture.repository).unwrap();

    let local_head = git(fixture.root(), &["rev-parse", "HEAD"]);

    let remote_head = git(&remote, &["rev-parse", "refs/heads/main"]);

    assert_eq!(local_head, remote_head,);

    // Create an independent clone representing
    // another developer's working repository.
    let peer = fixture.directory.join("peer");

    let peer_path = peer.to_str().expect("Expected UTF-8 temporary path");

    git(
        fixture.directory.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "clone",
            remote_path,
            peer_path,
        ],
    );

    configure_repository(&peer, fixture.directory.path());

    let peer_repository = Repository::discover(&peer).unwrap();

    write_file(&peer, "remote.txt", "Created by another developer\n");

    commands::stage_all(&peer_repository).unwrap();

    commands::commit(&peer_repository, "Add remote file").unwrap();

    commands::push(&peer_repository).unwrap();

    // Fetch updates tracking information
    // without modifying the working tree.
    commands::fetch(&fixture.repository).unwrap();

    let fetched = fixture.status();

    assert_eq!(fetched.behind, Some(1),);

    assert!(!fixture.root().join("remote.txt").exists());

    // Pull applies the remote commit.
    commands::pull(&fixture.repository).unwrap();

    let pulled = fixture.status();

    assert!(pulled.is_clean());

    assert_eq!(pulled.ahead, Some(0),);

    assert_eq!(pulled.behind, Some(0),);

    let content = fs::read_to_string(fixture.root().join("remote.txt")).unwrap();

    assert_eq!(content, "Created by another developer\n",);

    // Both repositories should now reference
    // the same commit.
    let local_head = git(fixture.root(), &["rev-parse", "HEAD"]);

    let peer_head = git(&peer, &["rev-parse", "HEAD"]);

    assert_eq!(local_head, peer_head,);
}

// -------------------------------------------------
// CLI behavior
// -------------------------------------------------

#[test]
fn cli_help_and_version() {
    let help = gitpanel(&["--help"]);

    assert!(help.status.success());

    assert!(
        String::from_utf8_lossy(&help.stdout)
            .to_ascii_lowercase()
            .contains("gitpanel")
    );

    let version = gitpanel(&["--version"]);

    assert!(version.status.success());

    assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn cli_rejects_invalid_arguments_and_paths() {
    let invalid_argument = gitpanel(&["--not-a-gitpanel-option"]);

    assert!(!invalid_argument.status.success());

    let directory = TempDirectory::new();

    let missing = directory.join("missing-repository");

    let missing_path = missing.to_str().expect("Expected UTF-8 temporary path");

    let invalid_path = gitpanel(&[missing_path]);

    assert!(!invalid_path.status.success());

    assert!(!invalid_path.stderr.is_empty());
}

#[test]
fn cli_recent_with_empty_configuration() {
    let directory = TempDirectory::new();

    let output = Command::new(env!("CARGO_BIN_EXE_gitpanel"))
        .arg("--recent")
        .env("XDG_CONFIG_HOME", directory.path())
        .output()
        .expect("Unable to execute GitPanel");

    assert!(output.status.success());

    assert!(String::from_utf8_lossy(&output.stdout).contains("No recently opened repositories"));
}
