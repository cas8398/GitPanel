# GitPanel

A lightweight, native Git source control panel for Linux.

GitPanel brings the essential source control workflow
of a modern IDE into a small, standalone desktop application.

Open a repository, inspect changes, review diffs, stage files,
create commits, and synchronize with remotes — without
opening a full IDE or leaving your current editor.

Built with Rust, GTK4, and system Git.

## Why GitPanel?

Modern IDEs provide convenient source control interfaces,
but not every development workflow requires a full IDE.

Terminal-based editors, lightweight text editors, and
custom development environments often lack a dedicated
graphical source control panel.

GitPanel fills that gap.

It is designed to complement your existing tools,
not replace them.

### Design principles

- Focused on everyday Git operations.
- Native desktop experience.
- Small and independent application.
- No embedded browser or WebView.
- No background cloud service.
- No account required by GitPanel.
- No replacement Git implementation.
- Respect existing repository configuration.
- Prefer explicit actions over hidden automation.
- Keep the interface responsive during Git operations.

## Features

### Repository management

- Open a repository from the command line.
- Open repositories using a native folder chooser.
- Discover repository roots from nested directories.
- Restore the last opened repository.
- Access recently opened repositories.
- Open multiple repositories in separate windows.
- Prevent duplicate windows for the same repository.
- Support detached HEAD and unborn branches.

### Repository awareness

- Current branch information.
- Upstream tracking information.
- Ahead and behind commit counts.
- Staged and unstaged changes.
- Untracked files.
- Renamed and deleted files.
- Merge conflict indicators.
- Automatic filesystem-based refresh.
- Manual refresh.

### Source control

- Stage individual files.
- Unstage individual files.
- Stage all changes.
- Unstage all changes.
- Create commits.
- Preserve commit messages after failed commits.
- Fetch remote changes.
- Pull using fast-forward-only semantics.
- Push local commits.

### Diff viewer

- Staged file differences.
- Working tree differences.
- Untracked file differences.
- Merge conflict output.
- Clean unified diff presentation.
- Old and new line numbers.
- Addition and deletion indicators.
- Original Git diff output.
- Configurable default diff mode.
- Bounded diff display.

### Desktop integration

- Native GTK4 interface.
- Application launcher entry.
- Application icon.
- Native repository chooser.
- Application menu.
- Keyboard shortcuts.
- About dialog.
- Persistent window dimensions.
- Local application preferences.

### Reliability

- Git operations executed outside the main GTK thread.
- Centralized Git subprocess execution.
- Subprocess timeouts.
- Process group isolation on Linux.
- Bounded subprocess output capture.
- Non-interactive terminal execution.
- Literal pathspec handling.
- Non-UTF-8 Unix filename support.
- Deferred window closure during active operations.
- Selective filesystem monitoring.

## Installation

### System requirements

GitPanel currently targets Linux.

The following components are required:

- Git.
- GTK4 runtime libraries.
- A graphical desktop session.
- A compatible Linux distribution.

Building from source also requires:

- Rust with Cargo.
- Rust edition 2024 support and a compatible toolchain.
- GTK4 development libraries.
- pkg-config.
- A C compiler and linker.

### Debian and Ubuntu

Install the build dependencies:

```sh
sudo apt update

sudo apt install \
    git \
    build-essential \
    pkg-config \
    libgtk-4-dev \
    desktop-file-utils \
    procps
```

Install a compatible Rust toolchain using rustup
if Rust is not already available.

See https://rustup.rs for installation instructions.

### Build from source

```sh
git clone https://github.com/cas8398/gitpanel.git

cd gitpanel

cargo build --release --locked
```

The resulting executable is located at:

```text
target/release/gitpanel
```

### Install for the current user

```sh
chmod +x packaging/install.sh

./packaging/install.sh
```

The installer builds the release executable and installs
the application for the current user.

Default installation locations:

```text
~/.local/bin/gitpanel

~/.local/share/applications/
    io.github.cas8398.GitPanel.desktop

~/.local/share/icons/hicolor/scalable/apps/
    io.github.cas8398.GitPanel.svg
```

Application data locations respect XDG_DATA_HOME
where supported by the installer.

No root privileges are required for the application
installation itself.

Ensure that ~/.local/bin is available in your PATH.

Verify the installation:

```sh
gitpanel --version
```

GitPanel should also appear in your desktop
application launcher.

## Usage

### Open the current repository

```sh
gitpanel
```

When executed inside a Git working tree, GitPanel
opens the corresponding repository.

When executed without arguments outside a Git
repository, GitPanel opens the repository chooser.

### Open a specific repository

```sh
gitpanel /path/to/repository
```

Relative paths are also supported:

```sh
gitpanel .
```

```sh
gitpanel ../another-project
```

GitPanel automatically discovers the repository root
when a nested directory is supplied.

### Open the last repository

```sh
gitpanel --last
```

If no valid previous repository is available,
the repository chooser is opened instead.

### List recent repositories

```sh
gitpanel --recent
```

Prints recent repository history to the terminal.

### Display help

```sh
gitpanel --help
```

### Display version

```sh
gitpanel --version
```

## Keyboard shortcuts

| Shortcut   | Action                        |
| ---------- | ----------------------------- |
| Ctrl+O     | Open repository chooser       |
| Ctrl+,     | Open preferences              |
| Ctrl+W     | Close repository window       |
| Ctrl+Enter | Commit from the commit editor |

## Preferences

Preferences can be accessed from the application menu
or by pressing Ctrl+,.

Available settings:

- Automatic refresh.
- Default raw diff.
- Clear recent repository history.

Automatic refresh preferences are synchronized across
open repository windows.

Default diff preferences apply to newly opened
diff viewers.

Existing diff viewers retain their selected display mode.

### Configuration storage

Configuration is stored locally at:

```text
~/.config/gitpanel/config.ini
```

When XDG_CONFIG_HOME is configured with a valid
absolute path, GitPanel uses that location instead.

Configuration includes:

- Window dimensions.
- Automatic refresh preference.
- Default diff preference.
- Recently opened repository paths.

Repository history can be cleared from Preferences.

Clearing history does not delete repository files.

## Architecture

GitPanel uses a small layered architecture.

```text
GTK4 user interface
         |
Application and window lifecycle
         |
Git repository backend
         |
Centralized subprocess execution
         |
System Git
```

### Rust library

The repository backend is exposed through an internal
library target shared by the application and
integration tests.

This separates repository operations from GTK
application initialization.

### Git backend

GitPanel delegates repository operations to the
installed Git executable.

It does not implement Git protocols, object storage,
index formats, or repository transport itself.

Repository status is obtained using Git porcelain v2
output with NUL-separated paths.

Git subprocesses receive arguments directly rather
than through an interactive shell.

### Filesystem watcher

GitPanel uses Notify to monitor filesystem changes.

The watcher uses selective directory coverage,
event filtering, and debounced refresh requests.

Ignored directories are generally excluded unless
tracked files require monitoring.

Git metadata is monitored selectively rather than
recursively watching every Git object.

Periodic reconciliation helps recover from missed
filesystem events and changing directory structures.

Automatic monitoring can be disabled in Preferences.

### Native interface

The interface is implemented using GTK4.

GitPanel does not embed Chromium, Electron,
a browser engine, or a JavaScript runtime.

The application follows the available GTK system theme.

## Project structure

```text
gitpanel/
├── Cargo.toml
├── Cargo.lock
├── LICENSE
├── README.md
├── src/
│   ├── lib.rs
│   ├── main.rs
│   ├── app.rs
│   ├── cli.rs
│   ├── config.rs
│   ├── error.rs
│   ├── watcher.rs
│   ├── git/
│   │   ├── mod.rs
│   │   ├── commands.rs
│   │   ├── diff.rs
│   │   ├── repository.rs
│   │   └── status.rs
│   └── ui/
│       ├── mod.rs
│       ├── changes.rs
│       ├── chooser.rs
│       ├── commit.rs
│       ├── diff.rs
│       ├── preferences.rs
│       ├── toolbar.rs
│       └── window.rs
├── resources/
│   ├── style.css
│   └── icons/
├── packaging/
│   ├── install.sh
│   ├── uninstall.sh
│   └── io.github.cas8398.GitPanel.desktop
├── tests/
│   └── integration.rs
└── docs/
```

## Dependencies

GitPanel has two direct Rust dependencies:

| Dependency | Purpose                      |
| ---------- | ---------------------------- |
| gtk4       | Native desktop interface     |
| notify     | Filesystem change monitoring |

The application also depends on system Git and
the GTK4 runtime.

Transitive dependencies are managed by Cargo.

## Operational boundaries

GitPanel intentionally focuses on a limited
set of Git operations.

### Pull behavior

Pull operations use fast-forward-only semantics.

GitPanel does not automatically create merge commits
or rebase local commits when histories diverge.

Repositories that require manual conflict resolution
or history reconciliation should be handled using
the appropriate Git tools.

### Authentication

GitPanel relies on existing Git authentication
mechanisms, including configured credential helpers
and SSH authentication.

GitPanel does not maintain a separate credential store.

Interactive terminal prompts are disabled for its
centralized Git execution layer.

Some credential helpers may still provide their own
authentication interface.

### Subprocess limits

Default subprocess timeouts:

| Operation             | Timeout     |
| --------------------- | ----------- |
| Local Git commands    | 30 seconds  |
| Fetch, pull, and push | 120 seconds |

Timeouts apply to individual subprocesses,
not necessarily an entire multi-command operation.

Output capture limits:

- stdout: 64 MiB.
- stderr: 8 MiB.
- Diff input displayed by the viewer: 2 MiB.

Output capture limits are checked periodically
and are not hard filesystem quotas.

Large or slow repositories may encounter these limits.

### Window lifecycle

Normal window close requests are deferred while
repository operations are active.

If the operation completes successfully,
the window can close automatically.

If it fails, the window remains open so the user
can inspect the error.

This does not protect against forced termination,
system crashes, or operating system shutdown.

## Security and privacy

GitPanel does not require a GitPanel account
or a GitPanel-hosted backend.

Application preferences and repository history
are stored locally.

Repository operations are delegated to system Git.

Git may communicate with configured remote servers
during network operations.

Git may also invoke configured credential helpers,
hooks, filters, SSH clients, or other external
programs according to repository and user settings.

GitPanel is not a security sandbox.

Only open repositories and use Git configurations
that you trust.

Git subprocess timeouts do not roll back
repository changes that have already occurred.

Sensitive information may appear in Git-generated
error messages.

## Performance

GitPanel is designed to avoid the overhead of
running a full IDE solely for source control.

Its performance-oriented design includes:

- Native GTK4 widgets.
- No embedded web engine.
- Asynchronous Git operations.
- Selective filesystem monitoring.
- Debounced status refresh.
- Bounded diff rendering.
- Configurable automatic refresh.

Actual memory consumption, CPU usage, and response
times depend on repository size, desktop environment,
Git configuration, system libraries, and build profile.

No fixed resource usage guarantee is made.

## Development

Run the application from source:

```sh
cargo run -- .
```

Open another repository:

```sh
cargo run -- /path/to/repository
```

Check compilation:

```sh
cargo check
```

Format source code:

```sh
cargo fmt
```

Run unit and integration tests:

```sh
GIT_CONFIG_NOSYSTEM=1 \
GIT_CONFIG_GLOBAL=/dev/null \
cargo test
```

Run integration tests independently:

```sh
GIT_CONFIG_NOSYSTEM=1 \
GIT_CONFIG_GLOBAL=/dev/null \
cargo test --test integration
```

Run strict Clippy checks:

```sh
cargo clippy \
    --all-targets \
    --all-features \
    -- -D warnings
```

Build a release executable:

```sh
cargo build --release --locked
```

### Quality gates

Before preparing a release, verify:

```sh
cargo fmt --check && \
cargo check && \
GIT_CONFIG_NOSYSTEM=1 \
GIT_CONFIG_GLOBAL=/dev/null \
cargo test && \
cargo clippy --all-targets --all-features -- -D warnings && \
cargo build --release --locked
```

Integration tests use temporary local Git repositories.

Remote operation tests use local bare repositories
and do not require a GitHub account or internet access.

Graphical behavior should also be verified manually
in a supported desktop environment.

## Uninstallation

Remove the user-local application installation:

```sh
chmod +x packaging/uninstall.sh

./packaging/uninstall.sh
```

Application preferences are preserved by default.

To remove stored application preferences as well:

```sh
./packaging/uninstall.sh --purge
```

Uninstallation does not delete Git repositories
or working tree files.

## Current scope

GitPanel is an early-stage Linux desktop application.

The following features are outside the current scope:

- Full commit history visualization.
- Branch creation and interactive switching.
- Interactive rebase.
- Stash management.
- Hunk-level staging.
- Graphical merge conflict resolution.
- Repository cloning.
- Integrated account management.
- Git hosting platform integration.
- Windows and macOS support.

Future development will prioritize reliability,
responsiveness, and focused source control workflows.

Features should justify their complexity and
resource costs.

## Contributing

Contributions, bug reports, and discussions are welcome.

When reporting an issue, include:

- GitPanel version.
- Linux distribution.
- Desktop environment.
- GTK4 version.
- Git version.
- Steps to reproduce.
- Expected behavior.
- Actual behavior.

Avoid including private repository contents,
credentials, or sensitive command output.

Changes should preserve the focused nature
of the application.

## License

GitPanel is released under the MIT License.

See [LICENSE](LICENSE) for details.

## Author

Cahyanudien Aziz Saputra

GitHub: https://github.com/cas8398

---

GitPanel — Source control, without the IDE.
