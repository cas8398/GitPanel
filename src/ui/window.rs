use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use gtk::gio;
use gtk::glib;
use gtk::glib::variant::ToVariant;
use gtk::prelude::*;
use gtk::{
    AboutDialog, Application, ApplicationWindow, Box as GtkBox, HeaderBar, Label, MenuButton,
    Orientation, Separator,
};

use crate::config::Config;
use crate::error::Result;

use crate::git::commands;
use crate::git::diff::{DiffMode, FileDiff};
use crate::git::repository::Repository;
use crate::git::status::{FileChange, RepositoryStatus};

use crate::ui::changes::{ChangeAction, ChangeSection, ChangesPanel};
use crate::ui::commit::CommitPanel;
use crate::ui::diff;
use crate::ui::toolbar::Toolbar;

use crate::watcher::RepositoryWatcher;

const APP_ICON: &str = "io.github.cas8398.GitPanel";

const WORKER_INTERVAL: Duration = Duration::from_millis(50);

const WATCHER_INTERVAL: Duration = Duration::from_millis(100);

enum Operation {
    Refresh,
    Stage(FileChange),
    Unstage(FileChange),
    StageAll,
    UnstageAll,
    Commit(String),
    Fetch,
    Pull,
    Push,
}

impl Operation {
    fn label(&self) -> &'static str {
        match self {
            Self::Refresh => "Refreshing repository...",
            Self::Stage(_) => "Staging file...",
            Self::Unstage(_) => "Unstaging file...",
            Self::StageAll => "Staging all files...",
            Self::UnstageAll => "Unstaging all files...",
            Self::Commit(_) => "Creating commit...",
            Self::Fetch => "Fetching remote changes...",
            Self::Pull => "Pulling upstream changes...",
            Self::Push => "Pushing local commits...",
        }
    }

    fn success_label(&self) -> Option<&'static str> {
        match self {
            Self::Refresh => None,
            Self::Stage(_) => Some("File staged"),
            Self::Unstage(_) => Some("File unstaged"),
            Self::StageAll => Some("Files staged"),
            Self::UnstageAll => Some("Files unstaged"),
            Self::Commit(_) => Some("Commit created"),
            Self::Fetch => Some("Fetch completed"),
            Self::Pull => Some("Pull completed"),
            Self::Push => Some("Push completed"),
        }
    }

    fn execute(&self, repository: &Repository) -> Result<()> {
        match self {
            Self::Refresh => Ok(()),

            Self::Stage(change) => commands::stage_file(repository, change),

            Self::Unstage(change) => commands::unstage_file(repository, change),

            Self::StageAll => commands::stage_all(repository),

            Self::UnstageAll => commands::unstage_all(repository),

            Self::Commit(message) => commands::commit(repository, message),

            Self::Fetch => commands::fetch(repository),
            Self::Pull => commands::pull(repository),
            Self::Push => commands::push(repository),
        }
    }
}

struct WorkerResult {
    operation_error: Option<String>,
    success_message: Option<&'static str>,
    committed: bool,
    status: Result<RepositoryStatus>,
}

/// Determines how a normal window close
/// request should be handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseDecision {
    CloseNow,
    Defer,
}

fn close_decision(busy: bool) -> CloseDecision {
    if busy {
        CloseDecision::Defer
    } else {
        CloseDecision::CloseNow
    }
}

/// Determines what happens after a worker
/// finishes while a close request is pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompletionDecision {
    KeepOpen,
    CloseWindow,
    CancelPendingClose,
}

fn completion_decision(pending_close: bool, succeeded: bool) -> CompletionDecision {
    match (pending_close, succeeded) {
        (false, _) => CompletionDecision::KeepOpen,

        (true, true) => CompletionDecision::CloseWindow,

        (true, false) => CompletionDecision::CancelPendingClose,
    }
}

struct WindowState {
    window: glib::WeakRef<ApplicationWindow>,

    repository: Repository,

    toolbar: Toolbar,
    commit: CommitPanel,
    changes: ChangesPanel,

    status_label: Label,
    watcher_label: Label,

    busy: Cell<bool>,
    closed: Cell<bool>,
    pending_close: Cell<bool>,
    status_available: Cell<bool>,

    auto_refresh: Cell<bool>,
    watcher_source: RefCell<Option<glib::SourceId>>,

    last_action_error: RefCell<Option<String>>,
}

impl WindowState {
    /// Reject new operations while the window
    /// is closing or another worker is active.
    fn can_start_operation(&self) -> bool {
        !self.closed.get() && !self.pending_close.get() && !self.busy.get()
    }
}

/// Builds a repository window using
/// shared application configuration.
pub fn build_with_preferences(
    app: &Application,
    repository: Repository,
    config: &Config,
) -> ApplicationWindow {
    let name = repository.name().to_string_lossy();
    let path = repository.root().to_string_lossy();

    let window = ApplicationWindow::builder()
        .application(app)
        .title(format!("{name} — GitPanel"))
        .default_width(config.window_width)
        .default_height(config.window_height)
        .resizable(true)
        .build();

    register_window_actions(app, &window);

    let header = build_header();

    window.set_titlebar(Some(&header));

    let content = GtkBox::new(Orientation::Vertical, 0);

    // Repository information.
    let repository_info = GtkBox::new(Orientation::Vertical, 4);

    repository_info.set_margin_top(12);
    repository_info.set_margin_bottom(12);
    repository_info.set_margin_start(12);
    repository_info.set_margin_end(12);

    let repository_name = Label::new(Some(&name));

    repository_name.set_xalign(0.0);
    repository_name.add_css_class("title-3");

    repository_name.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let repository_path = Label::new(Some(&path));

    repository_path.set_xalign(0.0);
    repository_path.add_css_class("dim-label");

    repository_path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);

    repository_path.set_tooltip_text(Some(&path));
    repository_path.set_selectable(true);

    repository_info.append(&repository_name);
    repository_info.append(&repository_path);

    content.append(&repository_info);

    content.append(&Separator::new(Orientation::Horizontal));

    // Branch and remote operations.
    let toolbar = Toolbar::new();

    content.append(&toolbar.widget);

    content.append(&Separator::new(Orientation::Horizontal));

    // Commit editor.
    let commit = CommitPanel::new();

    content.append(&commit.widget);

    content.append(&Separator::new(Orientation::Horizontal));

    // Changed files.
    let changes = ChangesPanel::new();

    changes.set_actions_enabled(false);

    content.append(&changes.widget);

    content.append(&Separator::new(Orientation::Horizontal));

    // Status bar.
    let status_bar = GtkBox::new(Orientation::Horizontal, 8);

    status_bar.set_margin_top(6);
    status_bar.set_margin_bottom(6);
    status_bar.set_margin_start(12);
    status_bar.set_margin_end(12);

    let status_label = Label::new(Some("Loading repository..."));

    status_label.add_css_class("dim-label");
    status_label.set_xalign(0.0);
    status_label.set_hexpand(true);

    status_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let watcher_label = Label::new(Some("Manual"));

    watcher_label.add_css_class("dim-label");

    status_bar.append(&status_label);
    status_bar.append(&watcher_label);

    content.append(&status_bar);

    window.set_child(Some(&content));

    let state = Rc::new(WindowState {
        window: window.downgrade(),

        repository,
        toolbar,
        commit,
        changes,
        status_label,
        watcher_label,

        busy: Cell::new(false),
        closed: Cell::new(false),
        pending_close: Cell::new(false),
        status_available: Cell::new(false),

        auto_refresh: Cell::new(config.auto_refresh),

        watcher_source: RefCell::new(None),

        last_action_error: RefCell::new(None),
    });

    connect_actions(&state);

    register_runtime_preferences(&window, &state, config);

    // Register the lifecycle guard before
    // application-level close handlers.
    connect_window_lifecycle(&window, &state);

    synchronize_watcher(&state);

    start_operation(&state, Operation::Refresh);

    window
}

/// Handles ordinary close requests without
/// abandoning an active Git operation.
fn connect_window_lifecycle(window: &ApplicationWindow, state: &Rc<WindowState>) {
    let state = Rc::clone(state);

    window.connect_close_request(move |_| {
        match close_decision(state.busy.get()) {
            CloseDecision::Defer => {
                state.pending_close.set(true);

                // Prevent automatic refresh from
                // starting another worker.
                stop_watcher(&state);

                state.watcher_label.set_label("Closing");

                state
                    .watcher_label
                    .set_tooltip_text(Some("Waiting for the active Git operation"));

                state
                    .status_label
                    .set_label("Closing after current operation...");

                state.status_label.set_tooltip_text(Some(
                    "GitPanel will close when the \
                         current operation finishes. \
                         If it fails, the window will \
                         remain open.",
                ));

                // Stop GTK from closing the window.
                // Application-level close handlers
                // will also remain unexecuted.
                glib::Propagation::Stop
            }

            CloseDecision::CloseNow => {
                state.closed.set(true);
                state.pending_close.set(false);

                stop_watcher(&state);

                glib::Propagation::Proceed
            }
        }
    });
}

/// Builds the native application header.
fn build_header() -> HeaderBar {
    let header = HeaderBar::new();

    let title = Label::new(Some("GitPanel"));

    title.add_css_class("title");

    header.set_title_widget(Some(&title));

    header.pack_start(&build_application_menu());

    header
}

/// Creates the native application menu.
fn build_application_menu() -> MenuButton {
    let menu = gio::Menu::new();

    let repository_section = gio::Menu::new();

    repository_section.append(Some("Open Repository…"), Some("app.open-repository"));

    menu.append_section(None, &repository_section);

    let information_section = gio::Menu::new();

    information_section.append(Some("Preferences"), Some("app.preferences"));

    information_section.append(Some("About GitPanel"), Some("win.about"));

    menu.append_section(None, &information_section);

    let window_section = gio::Menu::new();

    window_section.append(Some("Close Window"), Some("win.close-window"));

    menu.append_section(None, &window_section);

    let button = MenuButton::new();

    button.set_icon_name("open-menu-symbolic");
    button.set_menu_model(Some(&menu));

    button.set_tooltip_text(Some("Application menu"));

    button.add_css_class("flat");

    button
}

/// Registers repository window actions.
fn register_window_actions(app: &Application, window: &ApplicationWindow) {
    let about_action = gio::SimpleAction::new("about", None);

    {
        let weak_window = window.downgrade();

        about_action.connect_activate(move |_, _| {
            if let Some(window) = weak_window.upgrade() {
                show_about_dialog(&window);
            }
        });
    }

    window.add_action(&about_action);

    let close_action = gio::SimpleAction::new("close-window", None);

    {
        let weak_window = window.downgrade();

        close_action.connect_activate(move |_, _| {
            if let Some(window) = weak_window.upgrade() {
                window.close();
            }
        });
    }

    window.add_action(&close_action);

    app.set_accels_for_action("win.close-window", &["<Control>w"]);
}

/// Registers the runtime preferences endpoint.
///
/// Variant signature: (bb)
/// - Automatic refresh.
/// - Default raw diff.
fn register_runtime_preferences(
    window: &ApplicationWindow,
    state: &Rc<WindowState>,
    config: &Config,
) {
    let initial_state = (config.auto_refresh, config.raw_diff).to_variant();

    let action = gio::SimpleAction::new_stateful("runtime-preferences", None, &initial_state);

    let weak_state = Rc::downgrade(state);

    action.connect_change_state(move |action, value| {
        let Some(value) = value else {
            return;
        };

        let Some((auto_refresh, _raw_diff)) = value.get::<(bool, bool)>() else {
            return;
        };

        let Some(state) = weak_state.upgrade() else {
            return;
        };

        if state.closed.get() {
            return;
        }

        let previous = state.auto_refresh.replace(auto_refresh);

        action.set_state(value);

        synchronize_watcher(&state);

        if auto_refresh && !previous && state.can_start_operation() {
            start_operation(&state, Operation::Refresh);
        }
    });

    window.add_action(&action);
}

/// Displays native application information.
fn show_about_dialog(parent: &ApplicationWindow) {
    let dialog = AboutDialog::builder()
        .transient_for(parent)
        .modal(true)
        .destroy_with_parent(true)
        .program_name("GitPanel")
        .version(env!("CARGO_PKG_VERSION"))
        .comments(
            "Lightweight native Git source control panel.\n\
             Built with Rust and GTK4.",
        )
        .logo_icon_name(APP_ICON)
        .license_type(gtk::License::MitX11)
        .build();

    if let Some(application) = parent.application() {
        dialog.set_application(Some(&application));
    }

    dialog.present();
}

/// Connects repository widgets to Git operations.
fn connect_actions(state: &Rc<WindowState>) {
    // Manual refresh.
    {
        let weak_state = Rc::downgrade(state);

        state.toolbar.refresh_button.connect_clicked(move |_| {
            let Some(state) = weak_state.upgrade() else {
                return;
            };

            if !state.can_start_operation() {
                return;
            }

            state.last_action_error.borrow_mut().take();

            start_operation(&state, Operation::Refresh);
        });
    }

    // Fetch.
    {
        let weak_state = Rc::downgrade(state);

        state.toolbar.fetch_button.connect_clicked(move |_| {
            if let Some(state) = weak_state.upgrade() {
                start_operation(&state, Operation::Fetch);
            }
        });
    }

    // Pull.
    {
        let weak_state = Rc::downgrade(state);

        state.toolbar.pull_button.connect_clicked(move |_| {
            if let Some(state) = weak_state.upgrade() {
                start_operation(&state, Operation::Pull);
            }
        });
    }

    // Push.
    {
        let weak_state = Rc::downgrade(state);

        state.toolbar.push_button.connect_clicked(move |_| {
            if let Some(state) = weak_state.upgrade() {
                start_operation(&state, Operation::Push);
            }
        });
    }

    // Commit.
    {
        let weak_state = Rc::downgrade(state);

        state.commit.connect_commit(move |message| {
            if let Some(state) = weak_state.upgrade() {
                start_operation(&state, Operation::Commit(message));
            }
        });
    }

    // Changed files.
    {
        let weak_state = Rc::downgrade(state);

        state.changes.connect_action(move |action| {
            let Some(state) = weak_state.upgrade() else {
                return;
            };

            handle_change_action(&state, action);
        });
    }
}

/// Converts changed file actions into operations.
fn handle_change_action(state: &Rc<WindowState>, action: ChangeAction) {
    if !state.can_start_operation() || !state.status_available.get() {
        return;
    }

    let operation = match action {
        ChangeAction::Stage(change) => Operation::Stage(change),

        ChangeAction::Unstage(change) => Operation::Unstage(change),

        ChangeAction::StageAll => Operation::StageAll,

        ChangeAction::UnstageAll => Operation::UnstageAll,

        ChangeAction::OpenDiff { change, section } => {
            let mode = match section {
                ChangeSection::Staged => DiffMode::Staged,

                ChangeSection::Unstaged => DiffMode::Unstaged,

                ChangeSection::Conflicts => DiffMode::Conflict,
            };

            start_diff(state, change, mode);

            return;
        }
    };

    start_operation(state, operation);
}

/// Updates widget sensitivity based on
/// worker activity and window lifecycle.
fn set_busy(state: &WindowState, busy: bool) {
    state.busy.set(busy);

    let blocked = busy || state.pending_close.get() || state.closed.get();

    state.toolbar.set_busy(blocked);
    state.commit.set_busy(blocked);

    state
        .changes
        .set_actions_enabled(!blocked && state.status_available.get());
}

/// Completes a worker and processes any
/// deferred close request.
fn complete_worker(state: &Rc<WindowState>, succeeded: bool) {
    let decision = completion_decision(state.pending_close.get(), succeeded);

    state.busy.set(false);

    match decision {
        CompletionDecision::KeepOpen => {
            set_busy(state, false);
        }

        CompletionDecision::CloseWindow => {
            // No new operation is permitted between
            // worker completion and window closure.
            if let Some(window) = state.window.upgrade() {
                // Re-enter the normal close lifecycle.
                // busy is now false, so the close
                // request is allowed to proceed.
                window.close();
            }

            // Defensive recovery if the window
            // remains open after close().
            if !state.closed.get() {
                state.pending_close.set(false);

                set_busy(state, false);

                synchronize_watcher(state);
            }
        }

        CompletionDecision::CancelPendingClose => {
            state.pending_close.set(false);

            set_busy(state, false);

            // Restore monitoring after a failed
            // operation cancels the close request.
            synchronize_watcher(state);

            // Existing error feedback is preserved.
            if let Some(window) = state.window.upgrade() {
                window.present();
            }
        }
    }
}

/// Records a recoverable operation error.
fn record_action_error(state: &WindowState, title: &str, message: String) {
    state.status_label.set_label(title);

    state.status_label.set_tooltip_text(Some(&message));

    *state.last_action_error.borrow_mut() = Some(message);
}

/// Loads a file diff outside the GTK main thread.
fn start_diff(state: &Rc<WindowState>, change: FileChange, mode: DiffMode) {
    if !state.can_start_operation()
        || !state.status_available.get()
        || state.window.upgrade().is_none()
    {
        return;
    }

    let previous_label = state.status_label.label();

    let previous_tooltip = state.status_label.tooltip_text();

    set_busy(state, true);

    state.status_label.set_label("Loading diff...");
    state.status_label.set_tooltip_text(None);

    let repository = state.repository.clone();
    let worker_change = change.clone();

    let (sender, receiver) = mpsc::channel();

    let worker = thread::Builder::new()
        .name("gitpanel-diff".into())
        .spawn(move || {
            let result = FileDiff::read(&repository, &worker_change, mode);

            let _ = sender.send(result);
        });

    if let Err(error) = worker {
        record_action_error(state, "Unable to start diff worker", error.to_string());

        complete_worker(state, false);

        return;
    }

    let weak_state = Rc::downgrade(state);

    glib::timeout_add_local(WORKER_INTERVAL, move || {
        let Some(state) = weak_state.upgrade() else {
            return glib::ControlFlow::Break;
        };

        if state.closed.get() {
            return glib::ControlFlow::Break;
        }

        let succeeded = match receiver.try_recv() {
            Ok(Ok(file_diff)) => {
                state.status_label.set_label(&previous_label);

                state
                    .status_label
                    .set_tooltip_text(previous_tooltip.as_deref());

                // Do not create a new viewer when
                // the repository window is closing.
                if !state.pending_close.get()
                    && let Some(window) = state.window.upgrade()
                {
                    diff::show(&window, &change, mode, &file_diff);
                }

                true
            }

            Ok(Err(error)) => {
                record_action_error(&state, "Unable to open diff", error.to_string());

                false
            }

            Err(mpsc::TryRecvError::Empty) => {
                return glib::ControlFlow::Continue;
            }

            Err(mpsc::TryRecvError::Disconnected) => {
                record_action_error(
                    &state,
                    "Diff worker disconnected",
                    "The diff worker stopped \
                         without returning a result."
                        .into(),
                );

                false
            }
        };

        complete_worker(&state, succeeded);

        glib::ControlFlow::Break
    });
}

/// Synchronizes the watcher with
/// preferences and window lifecycle.
fn synchronize_watcher(state: &Rc<WindowState>) {
    if state.closed.get() || state.pending_close.get() {
        stop_watcher(state);

        return;
    }

    if !state.auto_refresh.get() {
        stop_watcher(state);

        state.watcher_label.set_label("Manual");

        state
            .watcher_label
            .set_tooltip_text(Some("Automatic refresh disabled in preferences"));

        return;
    }

    if state.watcher_source.borrow().is_some() {
        return;
    }

    let source = start_watcher(state);

    *state.watcher_source.borrow_mut() = source;
}

/// Releases the watcher timeout source
/// and requests worker shutdown.
fn stop_watcher(state: &WindowState) {
    let source = state.watcher_source.borrow_mut().take();

    if let Some(source) = source {
        source.remove();
    }
}

/// Starts filesystem monitoring.
fn start_watcher(state: &Rc<WindowState>) -> Option<glib::SourceId> {
    let watcher = match RepositoryWatcher::new(&state.repository) {
        Ok(watcher) => watcher,

        Err(error) => {
            state.watcher_label.set_label("Manual");

            state
                .watcher_label
                .set_tooltip_text(Some(&error.to_string()));

            return None;
        }
    };

    state.watcher_label.set_label("Auto");

    state
        .watcher_label
        .set_tooltip_text(Some("Automatic repository monitoring enabled"));

    let weak_state = Rc::downgrade(state);

    let source = glib::timeout_add_local(WATCHER_INTERVAL, move || {
        let Some(state) = weak_state.upgrade() else {
            return glib::ControlFlow::Break;
        };

        if state.closed.get() || state.pending_close.get() {
            state.watcher_source.borrow_mut().take();

            return glib::ControlFlow::Break;
        }

        if let Some(error) = watcher.take_error() {
            state.watcher_label.set_label("Watch warning");

            state.watcher_label.set_tooltip_text(Some(&error));
        }

        if state.can_start_operation() && watcher.take_refresh_request() {
            start_operation(&state, Operation::Refresh);
        }

        glib::ControlFlow::Continue
    });

    Some(source)
}

/// Executes a Git operation and subsequent
/// status refresh outside the GTK main thread.
fn start_operation(state: &Rc<WindowState>, operation: Operation) {
    if !state.can_start_operation() {
        return;
    }

    let is_refresh = matches!(&operation, Operation::Refresh);

    if !is_refresh && !state.status_available.get() {
        return;
    }

    if !is_refresh {
        state.last_action_error.borrow_mut().take();
    }

    set_busy(state, true);

    state.status_label.set_label(operation.label());

    state.status_label.set_tooltip_text(None);

    let repository = state.repository.clone();

    let (sender, receiver) = mpsc::channel();

    let worker = thread::Builder::new()
        .name("gitpanel-operation".into())
        .spawn(move || {
            let result = operation.execute(&repository);

            let succeeded = result.is_ok();

            let committed = succeeded && matches!(&operation, Operation::Commit(_));

            let success_message = if succeeded {
                operation.success_label()
            } else {
                None
            };

            let operation_error = result.err().map(|error| error.to_string());

            // Always refresh status after the operation,
            // including when Git reports an error.
            let status = RepositoryStatus::read(&repository);

            let _ = sender.send(WorkerResult {
                operation_error,
                success_message,
                committed,
                status,
            });
        });

    if let Err(error) = worker {
        record_action_error(
            state,
            "Unable to start repository worker",
            error.to_string(),
        );

        if is_refresh {
            mark_status_unavailable(state);
        }

        complete_worker(state, false);

        return;
    }

    let weak_state = Rc::downgrade(state);

    glib::timeout_add_local(WORKER_INTERVAL, move || {
        let Some(state) = weak_state.upgrade() else {
            return glib::ControlFlow::Break;
        };

        if state.closed.get() {
            return glib::ControlFlow::Break;
        }

        let succeeded = match receiver.try_recv() {
            Ok(result) => finish_operation(&state, result),

            Err(mpsc::TryRecvError::Empty) => {
                return glib::ControlFlow::Continue;
            }

            Err(mpsc::TryRecvError::Disconnected) => {
                mark_status_unavailable(&state);

                record_action_error(
                    &state,
                    "Repository worker disconnected",
                    "The repository worker stopped \
                         without returning a result. \
                         Refresh the repository before retrying."
                        .into(),
                );

                false
            }
        };

        complete_worker(&state, succeeded);

        glib::ControlFlow::Break
    });
}

/// Applies worker results and reports whether
/// the complete operation succeeded.
fn finish_operation(state: &WindowState, result: WorkerResult) -> bool {
    let WorkerResult {
        operation_error,
        success_message,
        committed,
        status,
    } = result;

    let operation_succeeded = operation_error.is_none();

    // A failed commit must not erase the draft.
    if committed {
        state.commit.clear_message();
    }

    if let Some(error) = operation_error {
        *state.last_action_error.borrow_mut() = Some(error);
    }

    match status {
        Ok(status) => {
            state.status_available.set(true);

            state.toolbar.update(&status);
            state.toolbar.set_network_enabled(true);

            state.commit.update(&status);
            state.changes.update(&status);

            let summary = status_summary(&status);

            let action_error = state.last_action_error.borrow();

            if let Some(error) = action_error.as_ref() {
                state
                    .status_label
                    .set_label(&format!("Git action failed · {summary}"));

                state.status_label.set_tooltip_text(Some(error));
            } else if let Some(message) = success_message {
                let text = format!("{message} · {summary}");

                state.status_label.set_label(&text);

                state.status_label.set_tooltip_text(Some(&text));
            } else {
                state.status_label.set_label(&summary);

                state.status_label.set_tooltip_text(Some(&summary));
            }

            operation_succeeded
        }

        Err(error) => {
            mark_status_unavailable(state);

            let label = match success_message {
                Some(message) => {
                    format!("{message} · Status unavailable")
                }

                None => String::from("Unable to refresh repository"),
            };

            state.status_label.set_label(&label);

            let action_error = state.last_action_error.borrow();

            let details = match action_error.as_ref() {
                Some(action_error) => format!("{action_error}\n\nStatus refresh failed:\n{error}"),

                None => error.to_string(),
            };

            state.status_label.set_tooltip_text(Some(&details));

            false
        }
    }
}

/// Disables unavailable repository actions.
fn mark_status_unavailable(state: &WindowState) {
    state.status_available.set(false);

    state.toolbar.show_error();
    state.toolbar.set_network_enabled(false);

    state.commit.show_error();
    state.changes.show_error();
}

/// Builds a compact repository status summary.
fn status_summary(status: &RepositoryStatus) -> String {
    if status.is_clean() {
        return String::from("Working tree clean");
    }

    let mut parts = Vec::new();

    let staged = status.staged_count();
    let unstaged = status.unstaged_count();
    let conflicts = status.conflict_count();

    if staged > 0 {
        parts.push(format!("{staged} staged"));
    }

    if unstaged > 0 {
        parts.push(format!("{unstaged} unstaged"));
    }

    if conflicts > 0 {
        parts.push(format!("{conflicts} conflicts"));
    }

    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_window_can_close() {
        assert_eq!(close_decision(false), CloseDecision::CloseNow,);
    }

    #[test]
    fn busy_window_defers_close() {
        assert_eq!(close_decision(true), CloseDecision::Defer,);
    }

    #[test]
    fn successful_worker_without_close_request() {
        assert_eq!(
            completion_decision(false, true),
            CompletionDecision::KeepOpen,
        );
    }

    #[test]
    fn failed_worker_without_close_request() {
        assert_eq!(
            completion_decision(false, false),
            CompletionDecision::KeepOpen,
        );
    }

    #[test]
    fn successful_worker_completes_pending_close() {
        assert_eq!(
            completion_decision(true, true),
            CompletionDecision::CloseWindow,
        );
    }

    #[test]
    fn failed_worker_cancels_pending_close() {
        assert_eq!(
            completion_decision(true, false),
            CompletionDecision::CancelPendingClose,
        );
    }

    #[test]
    fn clean_repository_status_summary() {
        let status = RepositoryStatus::default();

        assert_eq!(status_summary(&status), "Working tree clean",);
    }
}
