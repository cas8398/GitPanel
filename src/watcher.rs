use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::{CreateKind, ModifyKind, RemoveKind};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::{AppError, Result};
use crate::git;
use crate::git::repository::Repository;

const DEBOUNCE: Duration = Duration::from_millis(350);

const MAX_DEBOUNCE: Duration = Duration::from_secs(2);

const WORKER_INTERVAL: Duration = Duration::from_millis(100);

const RECONCILE_INTERVAL: Duration = Duration::from_secs(120);

const EVENT_QUEUE_CAPACITY: usize = 256;

/// Shared communication between the GTK thread
/// and the filesystem watcher worker.
#[derive(Default)]
struct SharedState {
    stopped: AtomicBool,
    refresh_requested: AtomicBool,
    error: Mutex<Option<String>>,
}

impl SharedState {
    fn request_refresh(&self) {
        self.refresh_requested.store(true, Ordering::Release);
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn report_error(&self, message: String) {
        let mut error = self
            .error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        *error = Some(message);
    }
}

/// Monitors repository filesystem changes.
///
/// The GTK thread only consumes refresh requests
/// and error messages. All discovery, directory
/// enumeration, and watch registration happen
/// in a dedicated worker thread.
pub struct RepositoryWatcher {
    shared: Arc<SharedState>,
}

impl RepositoryWatcher {
    pub fn new(repository: &Repository) -> Result<Self> {
        let root = repository.root().to_path_buf();

        let shared = Arc::new(SharedState::default());

        let worker_state = Arc::clone(&shared);

        thread::Builder::new()
            .name("gitpanel-watcher".into())
            .spawn(move || {
                run_worker(root, worker_state);
            })?;

        Ok(Self { shared })
    }

    /// Consumes a pending repository refresh request.
    pub fn take_refresh_request(&self) -> bool {
        self.shared.refresh_requested.swap(false, Ordering::AcqRel)
    }

    /// Consumes the latest watcher error.
    pub fn take_error(&self) -> Option<String> {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }
}

impl Drop for RepositoryWatcher {
    fn drop(&mut self) {
        // Cooperative shutdown avoids blocking
        // the GTK main thread.
        self.shared.stopped.store(true, Ordering::Release);
    }
}

/// Describes the directories and Git metadata
/// that require filesystem monitoring.
#[derive(Default)]
struct WatchPlan {
    root: PathBuf,

    worktree_directories: BTreeSet<PathBuf>,

    metadata_roots: BTreeSet<PathBuf>,

    ignored_directories: BTreeSet<PathBuf>,

    tracked_files: BTreeSet<PathBuf>,

    tracked_directories: BTreeSet<PathBuf>,
}

impl WatchPlan {
    fn fallback(root: &Path) -> Self {
        let mut plan = Self {
            root: root.to_path_buf(),
            ..Self::default()
        };

        plan.worktree_directories.insert(root.to_path_buf());

        plan
    }

    /// Finds the most specific Git metadata root.
    ///
    /// This matters for linked worktrees where
    /// the worktree-specific Git directory may
    /// be nested inside the common Git directory.
    fn metadata_root(&self, path: &Path) -> Option<&Path> {
        self.metadata_roots
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count())
            .map(PathBuf::as_path)
    }

    /// Checks whether a path belongs to an
    /// ignored directory.
    fn is_ignored(&self, path: &Path) -> bool {
        path.ancestors()
            .any(|ancestor| self.ignored_directories.contains(ancestor))
    }

    /// Tracked files remain relevant even when
    /// their directory matches an ignore rule.
    fn is_tracked(&self, path: &Path) -> bool {
        self.tracked_files.contains(path) || self.tracked_directories.contains(path)
    }

    fn should_watch_directory(&self, path: &Path) -> bool {
        !self.is_ignored(path) || self.tracked_directories.contains(path)
    }

    /// Filters filesystem events that cannot
    /// affect visible repository state.
    fn is_relevant_path(&self, path: &Path) -> bool {
        if let Some(root) = self.metadata_root(path) {
            return metadata_path_relevant(root, path);
        }

        if !path.starts_with(&self.root) {
            return false;
        }

        if self.is_ignored(path) && !self.is_tracked(path) {
            return false;
        }

        true
    }
}

/// Coalesces filesystem events into a bounded
/// refresh window.
struct PendingRefresh {
    first: Instant,
    last: Instant,
    rebuild: bool,
}

impl PendingRefresh {
    fn new(now: Instant, rebuild: bool) -> Self {
        Self {
            first: now,
            last: now,
            rebuild,
        }
    }

    fn update(&mut self, now: Instant, rebuild: bool) {
        self.last = now;
        self.rebuild |= rebuild;
    }

    fn ready(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) >= DEBOUNCE
            || now.saturating_duration_since(self.first) >= MAX_DEBOUNCE
    }
}

/// Runs the watcher worker.
fn run_worker(root: PathBuf, shared: Arc<SharedState>) {
    let (sender, receiver) = mpsc::sync_channel(EVENT_QUEUE_CAPACITY);

    let overflow = Arc::new(AtomicBool::new(false));

    let mut watcher: Option<RecommendedWatcher> = None;

    let mut plan = WatchPlan::fallback(&root);

    rebuild_watcher(&root, &shared, &sender, &overflow, &mut watcher, &mut plan);

    // Refresh once after the initial watch
    // registration to close the startup gap.
    shared.request_refresh();

    let mut pending: Option<PendingRefresh> = None;

    let mut last_reconcile = Instant::now();

    while !shared.is_stopped() {
        receive_event(&receiver, &shared, &plan, &mut pending);

        // A full event queue means some events
        // were dropped. Recover by rebuilding
        // coverage and refreshing repository status.
        if overflow.swap(false, Ordering::AcqRel) {
            mark_pending(&mut pending, true);
        }

        if shared.is_stopped() {
            break;
        }

        let now = Instant::now();

        let periodic_reconcile =
            now.saturating_duration_since(last_reconcile) >= RECONCILE_INTERVAL;

        let refresh_ready = pending.as_ref().is_some_and(|pending| pending.ready(now));

        if !periodic_reconcile && !refresh_ready {
            continue;
        }

        let rebuild = periodic_reconcile || pending.as_ref().is_some_and(|pending| pending.rebuild);

        pending = None;

        shared.request_refresh();

        if rebuild {
            rebuild_watcher(&root, &shared, &sender, &overflow, &mut watcher, &mut plan);

            last_reconcile = Instant::now();

            if !shared.is_stopped() {
                shared.request_refresh();
            }
        }
    }

    // Explicitly release operating system watches.
    drop(watcher);
}

/// Receives one filesystem event without blocking
/// shutdown indefinitely.
fn receive_event(
    receiver: &Receiver<notify::Result<Event>>,
    shared: &SharedState,
    plan: &WatchPlan,
    pending: &mut Option<PendingRefresh>,
) {
    match receiver.recv_timeout(WORKER_INTERVAL) {
        Ok(Ok(event)) => {
            if event.kind.is_access() {
                return;
            }

            let relevant = event.paths.is_empty()
                || event.paths.iter().any(|path| plan.is_relevant_path(path));

            if !relevant {
                return;
            }

            let rebuild = event_requires_rebuild(&event, plan);

            mark_pending(pending, rebuild);
        }

        Ok(Err(error)) => {
            shared.report_error(format!("Filesystem watcher: {error}"));

            mark_pending(pending, true);
        }

        Err(mpsc::RecvTimeoutError::Timeout) => {}

        Err(mpsc::RecvTimeoutError::Disconnected) => {
            shared.report_error("Filesystem event channel disconnected.".into());

            shared.stopped.store(true, Ordering::Release);
        }
    }
}

fn mark_pending(pending: &mut Option<PendingRefresh>, rebuild: bool) {
    let now = Instant::now();

    match pending {
        Some(pending) => {
            pending.update(now, rebuild);
        }

        None => {
            *pending = Some(PendingRefresh::new(now, rebuild));
        }
    }
}

/// Determines whether filesystem watch coverage
/// may need to be recalculated.
fn event_requires_rebuild(event: &Event, plan: &WatchPlan) -> bool {
    if event.paths.is_empty() {
        return true;
    }

    for path in &event.paths {
        if !plan.is_relevant_path(path) {
            continue;
        }

        let name = path.file_name();

        if name == Some(OsStr::new(".gitignore")) || name == Some(OsStr::new(".git")) {
            return true;
        }

        if let Some(root) = plan.metadata_root(path) {
            let relative = path.strip_prefix(root).unwrap_or(path);

            if matches!(
                relative.to_str(),
                Some("index" | "config" | "config.worktree" | "info/exclude"),
            ) {
                return true;
            }
        }
    }

    matches!(
        event.kind,
        EventKind::Any
            | EventKind::Other
            | EventKind::Create(CreateKind::Folder | CreateKind::Any)
            | EventKind::Remove(RemoveKind::Folder | RemoveKind::Any)
            | EventKind::Modify(ModifyKind::Name(_) | ModifyKind::Any)
    )
}

/// Recalculates selective filesystem coverage.
///
/// Existing coverage remains active while Git
/// metadata and repository paths are discovered.
fn rebuild_watcher(
    root: &Path,
    shared: &SharedState,
    sender: &SyncSender<notify::Result<Event>>,
    overflow: &Arc<AtomicBool>,
    watcher: &mut Option<RecommendedWatcher>,
    current_plan: &mut WatchPlan,
) {
    if shared.is_stopped() {
        return;
    }

    let next_plan = match build_watch_plan(root, shared) {
        Ok(plan) => plan,

        Err(error) => {
            if shared.is_stopped() {
                return;
            }

            shared.report_error(format!("Unable to rebuild watcher: {error}"));

            // Preserve existing working coverage.
            if watcher.is_some() {
                return;
            }

            WatchPlan::fallback(root)
        }
    };

    if shared.is_stopped() {
        return;
    }

    let event_sender = sender.clone();

    let event_overflow = Arc::clone(overflow);

    let next_watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
        // Access events are irrelevant
        // and can overwhelm the queue
        // during Git status operations.
        if let Ok(event) = &result
            && event.kind.is_access()
        {
            return;
        }

        match event_sender.try_send(result) {
            Ok(()) => {}

            Err(TrySendError::Full(_)) => {
                event_overflow.store(true, Ordering::Release);
            }

            Err(TrySendError::Disconnected(_)) => {}
        }
    });

    let mut next_watcher = match next_watcher {
        Ok(watcher) => watcher,

        Err(error) => {
            shared.report_error(format!("Unable to initialize watcher: {error}"));

            return;
        }
    };

    // Release old watches before registering
    // the replacement, avoiding duplicate watch
    // allocation against system inotify limits.
    drop(watcher.take());

    register_watch_plan(&mut next_watcher, &next_plan, shared);

    if shared.is_stopped() {
        return;
    }

    *current_plan = next_plan;
    *watcher = Some(next_watcher);
}

/// Registers only the required worktree directories
/// and selected Git metadata subtrees.
fn register_watch_plan(watcher: &mut RecommendedWatcher, plan: &WatchPlan, shared: &SharedState) {
    // Worktree directories are watched individually
    // rather than recursively.
    for directory in &plan.worktree_directories {
        if shared.is_stopped() {
            return;
        }

        register_path(watcher, directory, RecursiveMode::NonRecursive, shared);
    }

    // Git metadata roots receive non-recursive
    // watches plus selected recursive watches.
    for root in &plan.metadata_roots {
        if shared.is_stopped() {
            return;
        }

        register_path(watcher, root, RecursiveMode::NonRecursive, shared);

        for name in ["refs", "info", "rebase-merge", "rebase-apply", "sequencer"] {
            if shared.is_stopped() {
                return;
            }

            let directory = root.join(name);

            if directory.is_dir() {
                register_path(watcher, &directory, RecursiveMode::Recursive, shared);
            }
        }
    }
}

fn register_path(
    watcher: &mut RecommendedWatcher,
    path: &Path,
    mode: RecursiveMode,
    shared: &SharedState,
) {
    if let Err(error) = watcher.watch(path, mode) {
        shared.report_error(format!("Unable to watch {:?}: {error}", path,));
    }
}

/// Discovers Git metadata locations, tracked files,
/// and ignored directories using the centralized
/// Git execution layer.
fn build_watch_plan(root: &Path, shared: &SharedState) -> Result<WatchPlan> {
    check_stopped(shared)?;

    let git_directory = git_path(root, &["rev-parse", "--absolute-git-dir"])?;

    check_stopped(shared)?;

    let common_directory = git_path(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;

    check_stopped(shared)?;

    let tracked_output = git_output(root, &["ls-files", "--cached", "-z"])?;

    check_stopped(shared)?;

    let ignored_output = git_output(
        root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    )?;

    check_stopped(shared)?;

    let mut plan = WatchPlan::fallback(root);

    plan.metadata_roots.insert(git_directory);

    plan.metadata_roots.insert(common_directory);

    // Preserve raw Unix filenames.
    plan.tracked_files = parse_nul_paths(root, &tracked_output, false);

    plan.tracked_directories = collect_tracked_directories(root, &plan.tracked_files);

    plan.ignored_directories = parse_nul_paths(root, &ignored_output, true);

    collect_worktree_directories(&mut plan, shared)?;

    Ok(plan)
}

/// Executes Git through the shared execution
/// layer instead of spawning Git directly.
///
/// All watcher discovery commands now inherit
/// timeout and output capture protection.
fn git_output(directory: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = git::run(directory, args.iter().copied())?;

    Ok(output.stdout)
}

/// Reads an absolute filesystem path from Git.
fn git_path(directory: &Path, args: &[&str]) -> Result<PathBuf> {
    let output = git_output(directory, args)?;

    parse_absolute_git_path(&output)
}

fn parse_absolute_git_path(output: &[u8]) -> Result<PathBuf> {
    // Remove only the terminating newline.
    // Other whitespace may be part of a filename.
    let bytes = output.strip_suffix(b"\n").unwrap_or(output);

    if bytes.is_empty() || bytes.contains(&0) {
        return Err(AppError::InvalidGitOutput(
            "Invalid Git directory path.".into(),
        ));
    }

    let path = PathBuf::from(OsString::from_vec(bytes.to_vec()));

    if !path.is_absolute() {
        return Err(AppError::InvalidGitOutput(
            "Git returned a non-absolute directory.".into(),
        ));
    }

    Ok(path)
}

/// Parses NUL-separated Git paths.
///
/// When directories_only is true, retain paths
/// ending with a slash, as produced by
/// git ls-files --directory.
fn parse_nul_paths(root: &Path, output: &[u8], directories_only: bool) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();

    for bytes in output.split(|byte| *byte == 0) {
        if bytes.is_empty() {
            continue;
        }

        if directories_only && !bytes.ends_with(b"/") {
            continue;
        }

        let bytes = bytes.strip_suffix(b"/").unwrap_or(bytes);

        let relative = PathBuf::from(OsString::from_vec(bytes.to_vec()));

        if relative.as_os_str().is_empty()
            || relative.is_absolute()
            || !relative
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)))
        {
            continue;
        }

        paths.insert(root.join(relative));
    }

    paths
}

/// Collects all tracked-file ancestor directories.
///
/// These directories must remain watched even
/// when matching a repository ignore rule.
fn collect_tracked_directories(root: &Path, files: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let mut directories = BTreeSet::new();

    for file in files {
        for ancestor in file.ancestors().skip(1) {
            if !ancestor.starts_with(root) {
                break;
            }

            directories.insert(ancestor.to_path_buf());
        }
    }

    directories
}

/// Enumerates worktree directories without
/// following directory symbolic links.
///
/// Ignored directories are pruned unless they
/// contain tracked files.
fn collect_worktree_directories(plan: &mut WatchPlan, shared: &SharedState) -> Result<()> {
    let mut pending = vec![plan.root.clone()];

    while let Some(directory) = pending.pop() {
        check_stopped(shared)?;

        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,

            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Directory disappeared during
                // enumeration.
                continue;
            }

            Err(error) => {
                return Err(AppError::Io(error));
            }
        };

        plan.worktree_directories.insert(directory.clone());

        for entry in entries {
            check_stopped(shared)?;

            let entry = match entry {
                Ok(entry) => entry,

                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    continue;
                }

                Err(error) => {
                    return Err(AppError::Io(error));
                }
            };

            // Git metadata is handled separately.
            if entry.file_name() == OsStr::new(".git") {
                continue;
            }

            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,

                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    continue;
                }

                Err(error) => {
                    return Err(AppError::Io(error));
                }
            };

            // file_type does not follow symlinks.
            if !file_type.is_dir() {
                continue;
            }

            let path = entry.path();

            if plan.metadata_roots.contains(&path) {
                continue;
            }

            if !plan.should_watch_directory(&path) {
                continue;
            }

            pending.push(path);
        }
    }

    Ok(())
}

/// Ignores Git metadata paths that usually
/// cannot affect the visible source control state.
fn metadata_path_relevant(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };

    if let Some(first) = relative.components().next()
        && matches!(
            first.as_os_str().to_str(),
            Some("objects" | "logs" | "hooks" | "rr-cache" | "worktrees"),
        )
    {
        return false;
    }

    // Ignore transient Git lock files.
    //
    // The final rename into index or a reference
    // still produces a relevant event.
    !relative
        .components()
        .any(|component| component.as_os_str().as_bytes().ends_with(b".lock"))
}

fn check_stopped(shared: &SharedState) -> Result<()> {
    if shared.is_stopped() {
        return Err(AppError::Application("Repository watcher stopped.".into()));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_nul_separated_paths() {
        let paths = parse_nul_paths(Path::new("/repo"), b"README.md\0src/main.rs\0", false);

        assert_eq!(paths.len(), 2);

        assert!(paths.contains(Path::new("/repo/README.md")));

        assert!(paths.contains(Path::new("/repo/src/main.rs")));
    }

    #[test]
    fn preserve_non_utf8_paths() {
        let paths = parse_nul_paths(Path::new("/repo"), b"file\xff\0", false);

        let expected = PathBuf::from(OsString::from_vec(b"/repo/file\xff".to_vec()));

        assert!(paths.contains(&expected));
    }

    #[test]
    fn retain_only_ignored_directories() {
        let paths = parse_nul_paths(
            Path::new("/repo"),
            b"target/\0node_modules/\0debug.log\0",
            true,
        );

        assert_eq!(paths.len(), 2);

        assert!(paths.contains(Path::new("/repo/target")));

        assert!(!paths.contains(Path::new("/repo/debug.log")));
    }

    #[test]
    fn parse_git_directory_path() {
        let path = parse_absolute_git_path(b"/repo/my git directory\n").unwrap();

        assert_eq!(path, PathBuf::from("/repo/my git directory",),);
    }

    #[test]
    fn reject_relative_git_directory() {
        assert!(parse_absolute_git_path(b".git\n").is_err());
    }

    #[test]
    fn collect_tracked_ancestors() {
        let root = Path::new("/repo");

        let files = BTreeSet::from([PathBuf::from("/repo/src/ui/window.rs")]);

        let directories = collect_tracked_directories(root, &files);

        assert!(directories.contains(root));

        assert!(directories.contains(Path::new("/repo/src")));

        assert!(directories.contains(Path::new("/repo/src/ui")));
    }

    #[test]
    fn skip_ignored_directory() {
        let mut plan = WatchPlan::fallback(Path::new("/repo"));

        plan.ignored_directories
            .insert(PathBuf::from("/repo/target"));

        assert!(!plan.should_watch_directory(Path::new("/repo/target/debug")));
    }

    #[test]
    fn retain_tracked_ignored_directory() {
        let mut plan = WatchPlan::fallback(Path::new("/repo"));

        plan.ignored_directories
            .insert(PathBuf::from("/repo/generated"));

        plan.tracked_directories
            .insert(PathBuf::from("/repo/generated"));

        assert!(plan.should_watch_directory(Path::new("/repo/generated")));
    }

    #[test]
    fn filter_git_metadata_paths() {
        let root = Path::new("/repo/.git");

        for path in [
            "/repo/.git/objects/ab/file",
            "/repo/.git/logs/HEAD",
            "/repo/.git/index.lock",
        ] {
            assert!(!metadata_path_relevant(root, Path::new(path),));
        }

        for path in [
            "/repo/.git/HEAD",
            "/repo/.git/index",
            "/repo/.git/packed-refs",
            "/repo/.git/refs/heads/main",
        ] {
            assert!(metadata_path_relevant(root, Path::new(path),));
        }
    }

    #[test]
    fn bounded_event_debounce() {
        let start = Instant::now();

        let mut pending = PendingRefresh::new(start, false);

        assert!(!pending.ready(start));

        assert!(pending.ready(start + DEBOUNCE));

        pending.update(start + MAX_DEBOUNCE - Duration::from_millis(10), true);

        assert!(pending.ready(start + MAX_DEBOUNCE));

        assert!(pending.rebuild);
    }
}
