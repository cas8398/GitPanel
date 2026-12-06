mod app;
mod cli;
mod config;
mod ui;

use gitpanel::{error, git, watcher};

const APP_ID: &str = "io.github.cas8398.GitPanel";

fn main() -> gtk::glib::ExitCode {
    app::run(APP_ID)
}
