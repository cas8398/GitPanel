use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::glib::variant::ToVariant;
use gtk::prelude::*;
use gtk::{Application, ApplicationWindow, CssProvider, Window, gdk, gio, glib};

use crate::cli::{self, Command, Request};
use crate::config::Config;
use crate::error::{AppError, Result};
use crate::git::repository::Repository;
use crate::ui::preferences::PreferencesUpdate;
use crate::ui::{chooser, preferences, window};

const STYLESHEET: &str = include_str!("../resources/style.css");

type WindowRegistry = Rc<RefCell<HashMap<PathBuf, glib::WeakRef<ApplicationWindow>>>>;

type ChooserRegistry = Rc<RefCell<Option<glib::WeakRef<ApplicationWindow>>>>;

type PreferencesRegistry = Rc<RefCell<Option<glib::WeakRef<Window>>>>;

type SharedConfig = Rc<RefCell<ConfigurationState>>;

#[derive(Default)]
struct ConfigurationState {
    config: Config,
    writable: bool,
}

impl ConfigurationState {
    /// Loads persistent application preferences.
    fn load() -> Self {
        match Config::load() {
            Ok(config) => Self {
                config,
                writable: true,
            },

            Err(error) => {
                eprintln!("gitpanel: Unable to load configuration: {error}");

                eprintln!("gitpanel: Using temporary default preferences.");

                Self {
                    config: Config::default(),
                    writable: false,
                }
            }
        }
    }

    /// Saves the current application configuration.
    fn save(&self) {
        if !self.writable {
            return;
        }

        if let Err(error) = self.config.save() {
            eprintln!("gitpanel: Unable to save configuration: {error}");
        }
    }

    /// Applies preferences transactionally.
    ///
    /// Shared state is replaced only after
    /// persistent storage succeeds.
    fn apply_preferences(&mut self, update: PreferencesUpdate) -> Result<()> {
        if !self.writable {
            return Err(AppError::Application(
                "Configuration is read-only because \
                 the original configuration could not \
                 be loaded."
                    .into(),
            ));
        }

        let mut updated = self.config.clone();

        update.apply_to(&mut updated);

        updated.save()?;

        self.config = updated;

        Ok(())
    }
}

/// Starts the GitPanel application.
pub fn run(app_id: &str) -> glib::ExitCode {
    let arguments: Vec<OsString> = env::args_os().collect();

    let implicit_path = arguments.len() == 1;

    let request = match cli::parse_request(arguments) {
        Ok(request) => request,

        Err(error) => {
            eprintln!("gitpanel: {error}");
            eprintln!("Run 'gitpanel --help' for usage.");

            return glib::ExitCode::FAILURE;
        }
    };

    // Process command-line requests before
    // initializing GTK.
    let repository = match request {
        Request::Standard(Command::Help) => {
            print!("{}", cli::help());

            return glib::ExitCode::SUCCESS;
        }

        Request::Standard(Command::Version) => {
            println!("{}", cli::version());

            return glib::ExitCode::SUCCESS;
        }

        Request::Standard(Command::Open { path }) => match Repository::discover(path) {
            Ok(repository) => Some(repository),

            Err(AppError::NotRepository(_)) if implicit_path => None,

            Err(error) => {
                eprintln!("gitpanel: {error}");

                return glib::ExitCode::FAILURE;
            }
        },

        Request::Last => match resolve_last_repository() {
            Ok(repository) => repository,

            Err(error) => {
                eprintln!("gitpanel: {error}");

                eprintln!("gitpanel: Opening repository chooser.");

                None
            }
        },

        Request::Recent => {
            return match print_recent_repositories() {
                Ok(()) => glib::ExitCode::SUCCESS,

                Err(error) => {
                    eprintln!("gitpanel: {error}");

                    glib::ExitCode::FAILURE
                }
            };
        }
    };

    let app = Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    let windows: WindowRegistry = Rc::new(RefCell::new(HashMap::new()));

    let chooser_registry: ChooserRegistry = Rc::new(RefCell::new(None));

    let preferences_registry: PreferencesRegistry = Rc::new(RefCell::new(None));

    let configuration: SharedConfig = Rc::new(RefCell::new(ConfigurationState::default()));

    // Initialize application resources.
    {
        let configuration = Rc::clone(&configuration);

        app.connect_startup(move |_| {
            load_stylesheet();

            *configuration.borrow_mut() = ConfigurationState::load();
        });
    }

    // Handle local and remote repository requests.
    {
        let windows = Rc::clone(&windows);

        let configuration = Rc::clone(&configuration);

        app.connect_open(move |app, files, _hint| {
            for file in files {
                let Some(path) = file.path() else {
                    eprintln!("gitpanel: Expected a local directory.");

                    continue;
                };

                match Repository::discover(path) {
                    Ok(repository) => {
                        open_repository(app, &windows, &configuration, repository);
                    }

                    Err(error) => {
                        eprintln!("gitpanel: {error}");
                    }
                }
            }
        });
    }

    // Activation without a path opens
    // the repository chooser.
    {
        let windows = Rc::clone(&windows);

        let chooser_registry = Rc::clone(&chooser_registry);

        let configuration = Rc::clone(&configuration);

        app.connect_activate(move |app| {
            open_chooser(app, &windows, &chooser_registry, &configuration);
        });
    }

    // Register application-level actions.
    register_actions(
        &app,
        &windows,
        &chooser_registry,
        &preferences_registry,
        &configuration,
    );

    // Persist configuration on normal shutdown.
    {
        let configuration = Rc::clone(&configuration);

        app.connect_shutdown(move |_| {
            configuration.borrow().save();
        });
    }

    // Forward the resolved repository root to GIO.
    let mut args = vec![OsString::from("gitpanel")];

    if let Some(repository) = repository {
        args.push(repository.root().as_os_str().to_os_string());
    }

    app.run_with_args_os(&args)
}

/// Registers global application actions.
fn register_actions(
    app: &Application,
    windows: &WindowRegistry,
    chooser_registry: &ChooserRegistry,
    preferences_registry: &PreferencesRegistry,
    configuration: &SharedConfig,
) {
    // Open Repository.
    let open_action = gio::SimpleAction::new("open-repository", None);

    {
        let weak_app = app.downgrade();

        let windows = Rc::clone(windows);

        let chooser_registry = Rc::clone(chooser_registry);

        let configuration = Rc::clone(configuration);

        open_action.connect_activate(move |_, _| {
            let Some(app) = weak_app.upgrade() else {
                return;
            };

            open_chooser(&app, &windows, &chooser_registry, &configuration);
        });
    }

    app.add_action(&open_action);

    app.set_accels_for_action("app.open-repository", &["<Control>o"]);

    // Preferences.
    let preferences_action = gio::SimpleAction::new("preferences", None);

    {
        let weak_app = app.downgrade();

        let windows = Rc::clone(windows);

        let preferences_registry = Rc::clone(preferences_registry);

        let configuration = Rc::clone(configuration);

        preferences_action.connect_activate(move |_, _| {
            let Some(app) = weak_app.upgrade() else {
                return;
            };

            open_preferences(&app, &windows, &preferences_registry, &configuration);
        });
    }

    app.add_action(&preferences_action);

    app.set_accels_for_action("app.preferences", &["<Control>comma"]);
}

/// Opens or focuses the preferences window.
fn open_preferences(
    app: &Application,
    windows: &WindowRegistry,
    registry: &PreferencesRegistry,
    configuration: &SharedConfig,
) {
    let existing = {
        let registry = registry.borrow();

        registry
            .as_ref()
            .and_then(|window| window.upgrade())
            .filter(|window| window.is_visible())
    };

    if let Some(window) = existing {
        window.present();

        return;
    }

    // Find a suitable parent application window.
    let parent = app
        .active_window()
        .and_then(|window| window.downcast::<ApplicationWindow>().ok())
        .or_else(|| {
            app.windows()
                .into_iter()
                .filter(|window| window.is_visible())
                .find_map(|window| window.downcast::<ApplicationWindow>().ok())
        });

    let Some(parent) = parent else {
        return;
    };

    let snapshot = { configuration.borrow().config.clone() };

    let shared_configuration = Rc::clone(configuration);

    let window_registry = Rc::clone(windows);

    let preferences_window = preferences::show(&parent, &snapshot, move |update| {
        apply_and_synchronize_preferences(&shared_configuration, &window_registry, update)
    });

    *registry.borrow_mut() = Some(preferences_window.downgrade());

    {
        let registry = Rc::clone(registry);

        preferences_window.connect_close_request(move |_| {
            registry.borrow_mut().take();

            glib::Propagation::Proceed
        });
    }
}

/// Persists preferences and synchronizes all
/// currently open repository windows.
fn apply_and_synchronize_preferences(
    configuration: &SharedConfig,
    windows: &WindowRegistry,
    update: PreferencesUpdate,
) -> Result<()> {
    let updated = {
        let mut state = configuration.borrow_mut();

        // Abort synchronization if saving fails.
        state.apply_preferences(update)?;

        state.config.clone()
    };

    // No RefCell borrow is held while GTK
    // window-level callbacks are being executed.
    synchronize_repository_windows(windows, &updated);

    Ok(())
}

/// Broadcasts runtime preferences to every
/// currently registered repository window.
fn synchronize_repository_windows(windows: &WindowRegistry, config: &Config) {
    let active_windows: Vec<ApplicationWindow> = {
        let mut registry = windows.borrow_mut();

        registry.retain(|_, window| window.upgrade().is_some());

        registry
            .values()
            .filter_map(|window| window.upgrade())
            .collect()
    };

    for window in active_windows {
        synchronize_window_preferences(&window, config);
    }
}

/// Updates the runtime preferences action
/// registered by the repository window.
///
/// Variant signature: (bb)
///
/// First boolean: automatic refresh.
/// Second boolean: default raw diff.
fn synchronize_window_preferences(window: &ApplicationWindow, config: &Config) {
    let preferences = (config.auto_refresh, config.raw_diff).to_variant();

    if let Some(action) = window.lookup_action("runtime-preferences") {
        action.change_state(&preferences);
    }
}

/// Opens or focuses the repository chooser.
fn open_chooser(
    app: &Application,
    windows: &WindowRegistry,
    chooser_registry: &ChooserRegistry,
    configuration: &SharedConfig,
) {
    let existing = {
        let registry = chooser_registry.borrow();

        registry
            .as_ref()
            .and_then(|window| window.upgrade())
            .filter(|window| window.is_visible())
    };

    if let Some(window) = existing {
        window.present();

        return;
    }

    let recent = {
        let state = configuration.borrow();

        state.config.recent_repositories().to_vec()
    };

    let weak_app = app.downgrade();

    let window_registry = Rc::clone(windows);

    let shared_configuration = Rc::clone(configuration);

    let chooser_window = chooser::show(app, &recent, move |repository| {
        let Some(app) = weak_app.upgrade() else {
            return;
        };

        open_repository(&app, &window_registry, &shared_configuration, repository);
    });

    *chooser_registry.borrow_mut() = Some(chooser_window.downgrade());

    {
        let chooser_registry = Rc::clone(chooser_registry);

        chooser_window.connect_close_request(move |_| {
            chooser_registry.borrow_mut().take();

            glib::Propagation::Proceed
        });
    }
}

/// Resolves the most recently opened repository.
fn resolve_last_repository() -> Result<Option<Repository>> {
    let config = Config::load()?;

    let Some(path) = config.last_repository() else {
        return Ok(None);
    };

    match path.try_exists() {
        Ok(true) => Repository::discover(path).map(Some),

        Ok(false) => Err(AppError::Application(format!(
            "Last repository no longer exists: {:?}",
            path,
        ))),

        Err(error) => Err(AppError::Io(error)),
    }
}

/// Prints recently opened repositories
/// without initializing GTK.
fn print_recent_repositories() -> Result<()> {
    let config = Config::load()?;

    let repositories = config.recent_repositories();

    if repositories.is_empty() {
        println!("No recently opened repositories.");

        return Ok(());
    }

    println!("Recently opened repositories:");
    println!();

    for (index, path) in repositories.iter().enumerate() {
        let suffix = match path.try_exists() {
            Ok(true) if path.is_dir() => "",
            Ok(true) => " [not a directory]",
            Ok(false) => " [missing]",
            Err(_) => " [inaccessible]",
        };

        println!("{:>2}. {:?}{}", index + 1, path, suffix,);
    }

    println!();

    println!("Use 'gitpanel --last' to open the most recent repository.");

    Ok(())
}

/// Loads the embedded GTK stylesheet.
fn load_stylesheet() {
    let Some(display) = gdk::Display::default() else {
        eprintln!("gitpanel: Unable to load application stylesheet.");

        return;
    };

    let provider = CssProvider::new();

    provider.connect_parsing_error(|_, section, error| {
        let location = section.start_location();

        eprintln!(
            "gitpanel: CSS error at line {}: {}",
            location.lines() + 1,
            error,
        );
    });

    provider.load_from_data(STYLESHEET);

    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// Opens a repository or focuses
/// its existing window.
fn open_repository(
    app: &Application,
    windows: &WindowRegistry,
    configuration: &SharedConfig,
    repository: Repository,
) {
    let root = repository.root().to_path_buf();

    let existing_window = {
        let mut registry = windows.borrow_mut();

        registry.retain(|_, window| window.upgrade().is_some());

        registry.get(&root).and_then(|window| window.upgrade())
    };

    // Obtain the latest shared preferences.
    let snapshot = { configuration.borrow().config.clone() };

    if let Some(window) = existing_window {
        synchronize_window_preferences(&window, &snapshot);

        record_repository(configuration, &root);

        window.present();

        return;
    }

    // Repository windows no longer load
    // configuration independently from disk.
    let window = window::build_with_preferences(app, repository, &snapshot);

    connect_window_preferences(&window, configuration);

    windows
        .borrow_mut()
        .insert(root.clone(), window.downgrade());

    // Remove closed repository windows
    // from the application registry.
    {
        let windows = Rc::clone(windows);
        let root = root.clone();

        window.connect_close_request(move |_| {
            windows.borrow_mut().remove(&root);

            glib::Propagation::Proceed
        });
    }

    record_repository(configuration, &root);

    window.present();
}

/// Persists normal repository window dimensions.
fn connect_window_preferences(window: &ApplicationWindow, configuration: &SharedConfig) {
    let configuration = Rc::clone(configuration);

    window.connect_close_request(move |window| {
        if !window.is_maximized() && !window.is_fullscreen() {
            let width = window.width();
            let height = window.height();

            if width > 0 && height > 0 {
                let mut state = configuration.borrow_mut();

                state.config.set_window_size(width, height);

                state.save();
            }
        }

        glib::Propagation::Proceed
    });
}

/// Updates recent repository history.
fn record_repository(configuration: &SharedConfig, root: &Path) {
    let mut state = configuration.borrow_mut();

    if let Err(error) = state.config.record_repository(root) {
        eprintln!("gitpanel: Unable to record repository: {error}");

        return;
    }

    state.save();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_read_only_preferences_update() {
        let mut state = ConfigurationState {
            config: Config::default(),
            writable: false,
        };

        let original = state.config.clone();

        let result = state.apply_preferences(PreferencesUpdate {
            auto_refresh: false,
            raw_diff: true,
            clear_recent: true,
        });

        assert!(result.is_err());
        assert_eq!(state.config, original);
    }

    #[test]
    fn runtime_preferences_variant_roundtrip() {
        let preferences = (false, true).to_variant();

        assert_eq!(preferences.get::<(bool, bool)>(), Some((false, true)),);
    }
}
